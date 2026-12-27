"""Exercise both Wasm components on an isolated Rust producer and loopback only."""
import contextlib
import json
import os
from pathlib import Path
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
ZONE = "example.test"


def check(ok, message):
    if not ok:
        raise AssertionError(message)


@contextlib.contextmanager
def process(command, ready, log, cwd, env):
    with open(cwd/log, "ab") as output:
        child = subprocess.Popen(command, cwd=cwd, env=env, stdout=output, stderr=output)
        try:
            for _ in range(300):
                if child.poll() is not None:
                    raise RuntimeError((cwd/log).read_text()[-1200:])
                if ready():
                    break
                time.sleep(0.1)
            else:
                raise RuntimeError("Service startup timed out")
            yield
        finally:
            if child.poll() is None:
                child.terminate()
                try:
                    child.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait()


def exercise(tmp, app, prefix, sdk):
    bin_dir = prefix/"bin"
    cli = bin_dir/"psibase"
    sock = tmp/"sock"
    db = tmp/"node"
    db.mkdir()
    (db/"config").write_text("p2p = off\nmount = $PSIBASE_DATADIR/packages\nhttp-timeout = 12\n")
    env = dict(HOME=str(tmp), PATH=os.environ["PATH"], TMPDIR=str(tmp))
    node = [bin_dir/"psinode-rs", db, "-l", sock, "-p", "prod", "--host", "lab.test",
            "--database-template", "XDnsHost", "--insecure-test-mode"]

    def run(*args, data=None, fail=None):
        proc = subprocess.run(args, input=data, cwd=tmp, env=env, capture_output=True,
                              text=True, timeout=180)
        if fail:
            check(proc.returncode and fail in proc.stderr, proc.stderr[-500:] or "Expected " + fail)
        else:
            check(not proc.returncode, proc.stderr[-750:])
        return proc.stdout

    def chain(action, *args, **kw):
        return run(cli, action, "-a", "http://lab.test/", "--proxy", "unix:" + str(sock), *args, **kw)

    def push(sender, method, body, key=None, fail=None):
        payload = [dict(sender=sender, service="dns", method=method, data=body)]
        chain("push", "-s", tmp/((key or sender)+".key"), "-", data=json.dumps(payload), fail=fail)

    def edit(serial, label, values, owner="alice", sender="alice", ttl=60, **kw):
        push(sender, "set", dict(owner=owner, zone=ZONE, expected=serial, label=label,
                                 ttl=ttl, values=values), **kw)

    with socket.socket() as stream:
        stream.bind(("127.0.0.1", 0))
        port = stream.getsockname()[1]
    adapter = ["node", ROOT/"tools/listen.mts", sock, "lab.test", str(port), ZONE+"=alice"]

    def ready():
        return (tmp/"adapter.log").exists() and "UDP and TCP" in (tmp/"adapter.log").read_text()

    def ask(label, kind, *extra, status="NOERROR", absolute=False):
        qname = label if absolute else ".".join(filter(bool, [label, ZONE]))
        text = run("dig", "@127.0.0.1", "-p", str(port), "+tries=1", "+time=3",
                   "+norecurse", qname + ".", kind, *extra)
        check("status: " + status + "," in text, text)
        if status != "REFUSED":
            check("flags: qr aa" in text and " ra;" not in text, text)
        return " ".join(text.split())

    def contains(label, kind, value, *extra):
        answer = ask(label, kind, *extra)
        check(value in answer, answer)
        return answer

    check((prefix/"share/psibase/packages/XDnsHost.psi").is_file(), "Missing opt-in package")
    with process(node, sock.is_socket, "node.log", tmp, env):
        chain("boot", "-p", "prod", "--package-source", prefix/"share/psibase/packages",
              "Minimal", "AuthSig", "VerifyR1")
        schema = json.loads((app/"schema/dns.json").read_text())["schema"]
        (tmp/"dns.json").write_text(json.dumps(schema))
        chain("deploy", "-c", "-i", "dns", app/"server/dns.wasm", tmp/"dns.json")
        query_schema = json.loads((app/"schema/dns-rpc.json").read_text())["schema"]
        (tmp/"query.json").write_text(json.dumps(query_schema))
        chain("deploy", "-c", "-i", "dns+1", app/"server/dns+1.wasm", tmp/"query.json")
        chain("push", "-", data=json.dumps([dict(sender="dns", service="http",
             method="registerServer", data={"server":"dns+1"})]))
        print(run("node", ROOT/"tests/plugin.mts", sdk, app).strip(), flush=True)
        for user in ["alice", "bob"]:
            run(cli, "key", "generate", "-o", tmp/(user+".key"))
            chain("create", user, "-k", tmp/(user+".key"))
        print("Booted private producer with XDns and deployed @dns", flush=True)
        for user in ["alice", "bob"]:
            push(user, "configure", dict(owner=user, zone=ZONE, expected=0, ttl=300,
                 primary="ns1.example.test", secondary="ns2.example.test",
                 mailbox="hostmaster.example.test"))
        edit(1, "www", [{"A": 3221225986}], owner="bob", sender="bob")
        edit(1, "www", [{"A": 3221225985}, {"Txt": "hello"}])
        print(run("node", ROOT/"tests/snapshot.mts", sdk, sock).strip(), flush=True)
        edit(2, "www", [], sender="bob", fail="Only the zone owner can edit")
        edit(1, "www", [], fail="Stale zone serial")
        edit(2, "www", [], ttl=0, fail="TTL outside")
        edit(2, "www", [{"A": 1}, {"Cname": ZONE}], fail="Invalid record set")
        edit(2, "", [{"Cname": "foo.example.test"}], fail="Invalid record set")
        edit(2, "Bad!", [{"A": 1}], fail="Invalid record set")
        edit(2, "www", [{"A": 1}, {"A": 1}], fail="Invalid record set")
        print("Owner authorization, serial, TTL, label and alias checks passed", flush=True)
        with process(adapter, ready, "adapter.log", tmp, env):
            contains("wWw", "A", "60 IN A 192.0.2.1")
            contains("www", "TXT", '"hello"', "+tcp")
            contains("", "NS", "ns2.example.test.")
            contains("", "SOA", "hostmaster.example.test. 2 ")
            contains("www", "AAAA", "ANSWER: 0, AUTHORITY: 1")
            ask("missing", "A", status="NXDOMAIN")
            ask("notexample.test", "A", absolute=True, status="REFUSED")
            ask("", "ANY", status="REFUSED")
            print("dig verified UDP, TCP, EDNS, NS, SOA, NODATA, NXDOMAIN, REFUSED", flush=True)
            edit(2, "_sip._tcp", [{"Srv": [1, 2, 5060, "www.example.test"]}])
            edit(3, "", [{"Mx": [10, "www.example.test"]}, {"Aaaa": [8193,3512,0,0,0,0,0,1]},
                         {"Caa": [0, "issue", "ca.example.test"]}])
            edit(4, "alias", [{"Cname": "www.example.test"}])
            contains("_tcp", "A", "ANSWER: 0, AUTHORITY: 1")
            contains("_sip._tcp", "SRV", "1 2 5060 www.example.test.")
            contains("", "MX", "10 www.example.test.")
            contains("", "AAAA", "2001:db8::1")
            contains("", "TYPE257", "ANSWER: 1")
            contains("alias", "A", "CNAME www.example.test.")
            edit(5, "big", [{"Txt": c*255} for c in "abcd"])
            contains("big", "TXT", "flags: qr aa tc", "+noedns", "+ignore")
            contains("big", "TXT", "ANSWER: 4", "+tcp", "+noedns")
            edit(6, "www", [{"A": 3221225987}])
            contains("www", "A", "192.0.2.3")
            check_tcp(port)
            edit(7, "www", [])
            ask("www", "A", status="NXDOMAIN")
            contains("", "SOA", "hostmaster.example.test. 8 ")
            print("All record types, truncation, framing, live updates and deletion passed", flush=True)
    print("Test producer and listener stopped. No public DNS changes.")


def check_tcp(port):
    def read(n):
        data = b""
        while len(data) < n:
            part = conn.recv(n - len(data))
            check(part, "unexpected EOF")
            data += part
        return data
    def frame(data):
        return struct.pack(">H", len(data)) + data
    header = struct.pack(">6H", 42, 0, 1, 0, 0, 0)
    footer = struct.pack(">HH", 1, 1)
    good = header + b"\x03www\x07example\x04test\x00" + footer
    malformed = header + b"\xc0\x0c" + footer
    with socket.create_connection(("127.0.0.1", port), timeout=3) as conn:
        data = frame(malformed) + frame(good) + frame(good + b"extra")
        conn.sendall(data[:1])
        conn.sendall(data[1:])
        for expected in (1, 0, 1):
            answer = read(struct.unpack(">H", read(2))[0])
            check(answer[3] == expected and answer[:2] == header[:2], answer)


if __name__ == "__main__":
    if len(sys.argv) != 4 or not shutil.which("dig"):
        sys.exit("usage: python3 tests/integration.py PSIDE_BUILD STAGED_PREFIX SDK (requires dig)")
    with tempfile.TemporaryDirectory(prefix="dns-", dir="/tmp") as folder:
        exercise(Path(folder), *(Path(f).resolve() for f in sys.argv[1:]))
