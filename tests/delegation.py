"""Run DNS delegation checks against recorded-format responses, with no network."""
import contextlib
import io
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from tools import delegation as dns


ZONE = "example.test"
NS1, NS2 = "ns1." + ZONE, "ns2." + ZONE
PARENT, FIRST, SECOND = "192.0.2.53", "192.0.2.1", "192.0.2.2"
NAMES = {NS1: {FIRST}, NS2: {SECOND}}
CHILD = f"{ZONE}. 300 IN SOA {NS1}. mail.{ZONE}. 14 3600 600 604800 300"
PARENT_SOA = "test. 300 IN SOA a.test. mail.test. 8 3600 600 604800 300"


def response(answers="", authority="", additional="", flags="qr aa", status="NOERROR"):
    return f""";; ->>HEADER<<- opcode: QUERY, status: {status}, id: 512
;; flags: {flags}; QUERY: 1, ANSWER: 0, AUTHORITY: 1, ADDITIONAL: 1
;; ANSWER SECTION:
{answers}
;; AUTHORITY SECTION:
{authority}
;; ADDITIONAL SECTION:
{additional}
"""


class Delegation(unittest.TestCase):
    def run_case(self, replace=None, replicas=NAMES, external=None, parents=(PARENT,)):
        replace = replace or {}
        servers = "\n".join(f"{ZONE}. 300 IN NS {ns}." for ns in replicas)
        glue = "\n".join(f"{ns}. 300 IN {'AAAA' if ':' in a else 'A'} {a}"
                         for ns, ips in replicas.items() for a in ips if dns.in_zone(ns, ZONE))
        known = set(parents).union(*replicas.values(), *(external or {}).values())

        def simulate(cmd, **options):
            ip, host, kind, tcp = cmd[1][1:], cmd[3][:-1], cmd[5], "+tcp" in cmd
            self.assertIn(ip, known)
            self.assertIn(host, {ZONE, *replicas})
            self.assertIn("+norecurse", cmd)
            self.assertIn("+ignore", cmd)
            self.assertFalse(options.get("shell"))
            if ip in parents:
                text = (response(authority=servers, additional=glue, flags="qr") if kind == "NS"
                        else response(authority=PARENT_SOA))
            elif kind == "SOA":
                text = response(CHILD)
            elif kind == "NS":
                text = response(servers)
            else:
                values = [f"{host}. 60 IN {kind} {a}" for a in replicas[host]
                          if (":" in a) == (kind == "AAAA")]
                text = response("\n".join(values)) if values else response(authority=CHILD)
            text = replace.get((ip, host, kind, tcp), text)
            if text is None:
                raise subprocess.TimeoutExpired(cmd, 5)
            return subprocess.CompletedProcess(cmd, 0, text, "")

        out = io.StringIO()
        with patch.object(subprocess, "run", side_effect=simulate), contextlib.redirect_stdout(out):
            code = dns.compare(ZONE, parents, replicas, external or {})
        return code, out.getvalue()

    def test_agreement_and_ipv6(self):
        case = {NS1: {FIRST, "2001:db8::1"}, NS2: {SECOND}}
        code, out = self.run_case(replicas=case)
        self.assertEqual(code, 0)
        self.assertEqual(out.count("UDP authoritative"), 3)
        self.assertEqual(out.count("TCP authoritative"), 3)

    def test_incomplete_parent_and_wrong_glue(self):
        text = response(authority=f"{ZONE}. 300 IN NS NS1.EXAMPLE.TEST.",
                        additional=f"{NS1}. 300 IN A 192.0.2.8", flags="qr")
        code, out = self.run_case({(PARENT, ZONE, "NS", True): text})
        self.assertEqual(code, 1)
        self.assertIn("missing " + NS2, out)
        self.assertIn("unexpected 192.0.2.8", out)

    def test_separate_parent_reports(self):
        other = "192.0.2.54"
        text = response(authority=PARENT_SOA, status="NXDOMAIN")
        code, out = self.run_case({(other, ZONE, "NS", True): text}, parents=[PARENT, other])
        self.assertEqual(code, 1)
        self.assertIn(other, out)

    def test_cached_answer_not_parent_referral(self):
        text = response(f"{ZONE}. 300 IN NS {NS1}.", flags="qr ra")
        self.assertEqual(self.run_case({(PARENT, ZONE, "NS", True): text})[0], 2)

    def test_ds_requires_transition_and_unverified_absence_fails(self):
        ds = response(f"{ZONE}. 300 IN DS 1 13 2 1234")
        code, out = self.run_case({(PARENT, ZONE, "DS", True): ds})
        self.assertEqual(code, 1)
        self.assertIn("DNSSEC", out)
        for text in (response(), response(authority=CHILD), response(status="REFUSED")):
            self.assertEqual(self.run_case({(PARENT, ZONE, "DS", True): text})[0], 2)

    def test_stale_replicas_and_zone_addresses(self):
        code, out = self.run_case({
            (FIRST, ZONE, "SOA", False): response(CHILD.replace(" 14 ", " 15 ")),
            (SECOND, NS1, "A", True): response(f"{NS1}. 60 IN A 192.0.2.99"),
            (FIRST, ZONE, "NS", True): response(f"{ZONE}. 60 IN NS {NS2}."),
        })
        self.assertEqual(code, 1)
        self.assertIn("serials differ", out)
        self.assertIn("addresses at " + SECOND, out)
        self.assertIn("Zone NS at " + FIRST, out)

    def test_conflicting_soa_at_same_serial(self):
        changed = CHILD.replace("mail.", "service.")
        code, out = self.run_case({(FIRST, ZONE, "SOA", True): response(changed)})
        self.assertEqual(code, 1)
        self.assertIn("conflicting SOA", out)

    def test_missing_parent_glue(self):
        text = response(authority=f"{ZONE}. 60 IN NS {NS1}.\n{ZONE}. 60 IN NS {NS2}.",
                        additional=f"{NS1}. 60 IN A {FIRST}", flags="qr")
        code, out = self.run_case({(PARENT, ZONE, "NS", True): text})
        self.assertEqual(code, 1)
        self.assertIn("missing " + SECOND, out)

    def test_truncation_missing_tcp_and_non_authoritative_soa(self):
        for text in (None, response(CHILD, flags="qr"), response(CHILD, flags="qr aa tc")):
            self.assertEqual(self.run_case({(FIRST, ZONE, "SOA", True): text})[0], 2)

    def test_external_nameserver_and_optional_authority(self):
        outside = "ns.provider.test"
        replicas = {NS1: {FIRST}, outside: {SECOND}}
        self.assertEqual(self.run_case(replicas=replicas)[0], 2)
        provider = "192.0.2.81"
        data = {(provider, outside, "AAAA", True): response(authority=PARENT_SOA)}
        self.assertEqual(self.run_case(data, replicas, {outside: {provider}})[0], 0)

    def test_invalid_public_targets_rejected_before_dig(self):
        for address in ("127.0.0.1", "::1", "224.0.0.1", "dns.test", "10.0.0.1", "ff02::1",
                        "fec0::1", "2001:db8::1", "192.0.2.55", "+trace"):
            with self.assertRaises(ValueError):
                dns.public(address)
        for host in ("bad..test", "-host.test", "x.test;echo", "x.test @server"):
            with self.assertRaises(ValueError):
                dns.name(host)


if __name__ == "__main__":
    unittest.main()
