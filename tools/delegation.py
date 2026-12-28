"""Compare a managed zone with its parent delegation and approved public replicas."""
import argparse
from collections import defaultdict
from ipaddress import ip_address
import os
import re
import subprocess
import sys


def name(value):
    host = value.removesuffix(".").lower()
    if not (1 < len(host) <= 253 and "." in host and all(
        re.fullmatch(r"[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?", label)
        for label in host.split(".")
    )):
        raise ValueError("Use a fully qualified ASCII domain name")
    return host


def public(value):
    ip = ip_address(value)
    if (not ip.is_global or ip.is_multicast or ip.is_reserved or "%" in value
            or (ip.version == 6 and ip.is_site_local)):
        raise ValueError("Use an explicit public unicast IP address")
    return str(ip)


def mapping(value):
    host, address = value.split("=", 1)
    return name(host), public(address)


def in_zone(host, zone):
    return host == zone or host.endswith("." + zone)


def records(text, host, kind, parent):
    status = re.search(r"status: (\w+),", text)
    flags = re.search(r"^;; flags: ([^;]*);", text, re.M)
    if not status or not flags:
        raise ValueError("unreadable DNS response")
    bits = flags[1].split()
    if "qr" not in bits or "tc" in bits:
        raise ValueError("incomplete DNS response")
    if status[1] not in ("NOERROR", "NXDOMAIN"):
        raise ValueError(status[1])
    section = None
    rows = defaultdict(set)
    for line in text.splitlines():
        if line.startswith(";; ") and line.endswith(" SECTION:"):
            section = line.split()[1]
        if section and line and not line.startswith(";"):
            row = line.lower().split()
            if len(row) >= 5 and row[2] == "in":
                rows[section, row[0].removesuffix("."), row[3].upper()].add(tuple(row[4:]))
    soa = any(s == "AUTHORITY" and t == "SOA" and in_zone(host, owner)
              and (not parent or owner != host) for s, owner, t in rows)
    if parent and kind == "NS":
        referral = rows["AUTHORITY", host, "NS"]
        if "aa" in bits and soa:
            return set(), {}
        if "aa" in bits or not referral or status[1] != "NOERROR":
            raise ValueError("expected a referral from the parent zone")
        servers = {name(r[0]) for r in referral}
        glue = {ns: {str(ip_address(r[0])) for t in ("A", "AAAA")
                     for r in rows["ADDITIONAL", ns, t]} for ns in servers}
        return servers, glue
    if "aa" not in bits:
        raise ValueError("no authoritative answer")
    answers = rows["ANSWER", host, kind]
    if not answers:
        if not soa or rows["ANSWER", host, "CNAME"]:
            raise ValueError("missing authoritative data or alias in place of an address")
        return set()
    if status[1] != "NOERROR":
        raise ValueError("inconsistent negative answer")
    if kind == "NS":
        return {name(r[0]) for r in answers}
    if kind in ("A", "AAAA"):
        return {str(ip_address(r[0])) for r in answers}
    return answers


def ask(server, host, kind, tcp=True, parent=False):
    args = ["dig", "@" + server, "-q", host + ".", "-t", kind, "+norecurse",
            "+tries=1", "+time=2", "+ignore", "+tcp" if tcp else "+notcp",
            "+nocmd", "+noquestion", "+nostats", "+noidnout"]
    try:
        result = subprocess.run(args, timeout=5, capture_output=True, text=True, check=True,
                                env={"LC_ALL": "C", "HOME": os.devnull,
                                     "PATH": os.environ.get("PATH", os.defpath)})
        return records(result.stdout, host, kind, parent)
    except FileNotFoundError:
        print("Install the BIND dig utility to check delegation.", file=sys.stderr)
        raise SystemExit(2)
    except (OSError, subprocess.SubprocessError, ValueError) as exc:
        detail = str(exc) if isinstance(exc, ValueError) else "query failed or timed out"
        protocol = "TCP" if tcp else "UDP"
        raise ValueError(f"{server} {protocol} {kind} for {host} — {detail}") from exc


def compare(zone, parents, replicas, authorities):
    changes, unknown = [], []
    servers = set(replicas)
    addresses = set().union(*replicas.values())
    soa = set()

    def expect(where, actual, wanted, action):
        if actual != wanted:
            missing = ", ".join(sorted(wanted - actual))
            extra = ", ".join(sorted(actual - wanted))
            diff = " and ".join(part for part in (missing and "missing " + missing,
                                                  extra and "unexpected " + extra) if part)
            changes.append(f"{where} — {diff}. {action}")

    for parent in sorted(parents):
        try:
            names, glue = ask(parent, zone, "NS", parent=True)
            expect(f"Parent {parent}", names, servers, "Check the registrar’s nameserver list.")
            for ns in sorted(servers & names):
                if in_zone(ns, zone):
                    expect(f"Parent glue for {ns} at {parent}", glue[ns], replicas[ns],
                           "Register or update this child host at the registrar.")
            if ask(parent, zone, "DS", parent=True):
                changes.append(f"Parent {parent} publishes DS. This service cannot sign the zone. "
                               "Pause the move and plan a DNSSEC transition with your provider.")
        except ValueError as exc:
            unknown.append(str(exc))

    for address in sorted(addresses):
        for tcp in (False, True):
            try:
                answer = ask(address, zone, "SOA", tcp=tcp)
                if len(answer) != 1 or len(next(iter(answer))) != 7:
                    raise ValueError(f"No single SOA for {zone} at {address}")
                row = next(iter(answer))
                serial = int(row[2])
                soa.add(row)
                print(address, "TCP" if tcp else "UDP", "authoritative SOA serial", serial)
                if name(row[0]) not in servers:
                    changes.append(f"Unexpected primary name server at {address}. Check zone settings.")
            except ValueError as exc:
                unknown.append(str(exc))
        try:
            expect(f"Zone NS at {address}", ask(address, zone, "NS"), servers,
                   "Check the zone’s name servers in DNS.")
        except ValueError as exc:
            unknown.append(str(exc))
    if len({row[2] for row in soa}) > 1:
        changes.append("SOA serials differ. Compare the replicas’ chain state and retry.")
    elif len(soa) > 1:
        changes.append("The same serial has conflicting SOA records. Check the replica settings.")

    for ns, expected in sorted(replicas.items()):
        inside = in_zone(ns, zone)
        sources = addresses if inside else authorities.get(ns, set())
        if not sources:
            unknown.append(f"Supply --authority {ns}=IP for this external host’s DNS provider.")
        for source in sorted(sources):
            try:
                actual = ask(source, ns, "A") | ask(source, ns, "AAAA")
                expect(f"{ns} addresses at {source}", actual, expected,
                       "Update A and AAAA records in the nameserver’s own zone.")
            except ValueError as exc:
                unknown.append(str(exc))
    for issue in changes:
        print("Mismatch —", issue)
    for issue in unknown:
        print("Unverified —", issue)
    if not changes and not unknown:
        print("The selected parent delegation, replica addresses and authoritative replies agree.")
    if len(addresses) < 2:
        print("One IP was checked. Use independent hosts for redundancy.")
    print("This observation cannot establish ownership or worldwide propagation.")
    return 2 if unknown else 1 if changes else 0


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, epilog=(
        "List the entire expected nameserver set. Repeat options for additional hosts and IPs. "
        "Only supplied public IPs receive nonrecursive queries on port 53. "
        "Exit 0 for agreement, 1 for a mismatch or 2 for an incomplete check or input error."))
    parser.add_argument("zone", type=name)
    parser.add_argument("--parent", metavar="IP", type=public, action="append", required=True,
                        help="authoritative server of the parent zone")
    parser.add_argument("--replica", metavar="NAME=IP", type=mapping, action="append", required=True,
                        help="expected nameserver hostname and public address")
    parser.add_argument("--authority", metavar="NAME=IP", type=mapping, action="append", default=[],
                        help="external nameserver hostname and IP authoritative for its address")
    args = parser.parse_args(argv)
    replicas, authorities = defaultdict(set), defaultdict(set)
    for ns, address in args.replica:
        replicas[ns].add(address)
    for ns, address in args.authority:
        if ns not in replicas or in_zone(ns, args.zone):
            parser.error("--authority applies only to a named external replica")
        authorities[ns].add(address)
    print("Expected nameservers for", args.zone)
    for ns, addrs in sorted(replicas.items()):
        print(" ", ns, "→", ", ".join(sorted(addrs)))
    return compare(args.zone, set(args.parent), replicas, authorities)


if __name__ == "__main__":
    sys.exit(main())
