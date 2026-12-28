"""Exercise the optional DNS administration page on a private, unbooted node."""
from html.parser import HTMLParser
from http.client import HTTPConnection
import os
from pathlib import Path
import socket
import struct
import sys
import tempfile
from urllib.parse import urlencode

from integration import check, process

ADMIN = "x-admin.lab.localhost"
ORIGIN = "http://" + ADMIN
PAGE = "/native/admin/apps/x-dns"
ENTRIES = "example.test=alice\nteam.example.test=bob"


class Form(HTMLParser):
    def __init__(self, body):
        super().__init__()
        self.revision = self.enabled = self.entries = None
        self.reading = False
        self.feed(body)
        self.close()

    def handle_starttag(self, tag, attrs):
        fields = dict(attrs)
        name = fields.get("name")
        if tag == "input" and name == "revision":
            self.revision = int(fields["value"])
        if tag == "input" and name == "enabled":
            self.enabled = "checked" in fields
        if tag == "textarea" and name == "entries":
            self.entries = ""
            self.reading = True

    def handle_endtag(self, tag):
        if tag == "textarea":
            self.reading = False

    def handle_data(self, data):
        if self.reading:
            self.entries += data

    def state(self):
        check(None not in (self.revision, self.enabled, self.entries), "Incomplete DNS form")
        return self.revision, self.enabled, self.entries.strip().replace("\r\n", "\n")


def refused(addr, tcp):
    # A configured host policy cannot make an unconfigured chain zone authoritative.
    query = struct.pack(">6H", 42, 0, 1, 0, 0, 0) + b"\x07example\x04test\x00\x00\x06\x00\x01"
    with socket.socket(type=socket.SOCK_STREAM if tcp else socket.SOCK_DGRAM) as client:
        client.settimeout(5)
        client.connect(addr)
        if tcp:
            client.sendall(struct.pack(">H", len(query)) + query)
            with client.makefile("rb") as stream:
                length, = struct.unpack(">H", stream.read(2))
                reply = stream.read(length)
                check(len(reply) == length, "Truncated DNS over TCP")
        else:
            client.sendall(query)
            reply = client.recv(4096)
    check(len(reply) >= 12 and reply[:2] == query[:2] and reply[2] & 128 and reply[3] & 15 == 5,
          f"Expected REFUSED over {'TCP' if tcp else 'UDP'}, got {reply!r}")


def released(addr):
    with socket.socket() as tcp, socket.socket(type=socket.SOCK_DGRAM) as udp:
        tcp.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        tcp.bind(addr)
        tcp.listen()
        udp.bind(addr)


def controls(sock):
    def request(data=None, *, host=ADMIN, origin=ORIGIN, remote=False, reject=False, browser=False):
        headers = {"Connection": "close"}
        # Match the pin's test_admin_login.py. The local socket itself is an admin.
        if remote:
            headers["X-Forwarded-For"] = "203.0.113.9"
        if browser:
            headers["Sec-Fetch-Mode"] = "navigate"
            headers["Sec-Fetch-Site"] = "same-origin"
        if data is not None:
            headers["Content-Type"] = "application/x-www-form-urlencoded"
            if origin:
                headers["Origin"] = origin
        client = HTTPConnection(host, timeout=8)
        with socket.socket(socket.AF_UNIX) as transport:
            transport.settimeout(8)
            transport.connect(str(sock))
            client.sock = transport
            client.request("GET" if data is None else "POST", PAGE, data, headers)
            with client.getresponse() as reply:
                body = reply.read().decode()
                if browser:
                    check(reply.status == 303 and reply.headers.get("Location") == PAGE,
                          "A browser save must redirect to a fresh GET")
                    return
                if reject:
                    check(300 <= reply.status < 600, f"Unexpected acceptance {reply.status}")
                    if remote or host != ADMIN:
                        check(Form(body).revision is None, "DNS form exposed to a non-admin")
                    return
                check(reply.status == 200 and reply.headers.get_content_type() == "text/html",
                      f"Expected DNS form, got {reply.status} {body[:300]}")
                check(reply.headers.get("Referrer-Policy") == "same-origin", "Form must retain Origin")
                check(reply.headers.get("Cache-Control") == "no-store", "Do not cache admin data")
                return Form(body).state()

    def save(revision, enabled=True, entries=ENTRIES, **kwargs):
        fields = dict(revision=revision, entries=entries.replace("\n", "\r\n"))
        if enabled:
            fields["enabled"] = "on"
        return request(urlencode(fields), **kwargs)

    return request, save


def exercise(tmp, prefix):
    db = tmp/"node"
    db.mkdir()
    (db/"config").write_text("p2p = off\nmount = $PSIBASE_DATADIR/packages\nhttp-timeout = 12s\n"
                             "[logger.stderr]\ntype = console\nfilter = Severity >= info\nformat = {Message}\n")
    sock = tmp/"sock"
    with socket.socket() as tcp:
        tcp.bind(("127.0.0.1", 0))
        addr = tcp.getsockname()
    env = dict(HOME=str(tmp), PATH=os.environ["PATH"], TMPDIR=str(tmp),
               PSINODE_DNS_ADMIN=f"{addr[0]}:{addr[1]}")
    node = [prefix/"bin/psinode-rs", db, "-l", sock, "-p", "prod", "--host", "lab.localhost",
            "--database-template", "XDnsHost", "--insecure-test-mode"]

    def start():
        sock.unlink(missing_ok=True)
        return process(node, sock.is_socket, "node.log", tmp, env)

    request, save = controls(sock)

    with start():
        initial = request()
        check(not initial[1], "DNS must start disabled")
        released(addr)
        request(host="x-peers.lab.localhost", reject=True)
        request(remote=True, reject=True)
        for options in [dict(remote=True), dict(origin=None), dict(origin="http://dns.lab.localhost")]:
            save(initial[0], reject=True, **options)
            check(request() == initial, "Rejected request changed DNS settings")
        released(addr)
        print("DNS off by default. Only x-admin may serve the form and accept same-origin saves.")

        # A UDP conflict also exercises rollback of a TCP socket opened first.
        with socket.socket(type=socket.SOCK_DGRAM) as occupied:
            occupied.bind(addr)
            save(initial[0], reject=True)
            check(request() == initial, "Failed bind changed DNS settings")
        released(addr)
        save(initial[0], browser=True)
        current = request()
        check(current[0] > initial[0] and current[1:] == (True, ENTRIES), current)
        check(request() == current, "Saved settings differ from the form")
        for tcp in (False, True):
            refused(addr, tcp)
        for entries in ["bad..test=alice", "example.test=alice\nexample.test=bob", "example.test"]:
            save(current[0], entries=entries, reject=True)
            check(request() == current, "Invalid entry changed DNS settings")
        save(initial[0], enabled=False, reject=True)
        check(request() == current, "Stale edit changed DNS settings")
        for tcp in (False, True):
            refused(addr, tcp)
        print("Failed bind, invalid and stale saves preserved state. UDP and TCP returned REFUSED.")

    with start():
        check(request() == current, "Enabled settings lost across restart")
        for tcp in (False, True):
            refused(addr, tcp)
        off = save(current[0], enabled=False)
        check(off[0] > current[0] and not off[1] and request() == off, off)
        released(addr)
    with start():
        check(request() == off, "Disabled settings lost across restart")
        released(addr)
    print("Enabled and disabled settings survived restart. Both sockets released on disable.")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: python3 -B tests/admin.py STAGED_PREFIX")
    with tempfile.TemporaryDirectory(prefix="dns-admin-", dir="/tmp") as folder:
        exercise(Path(folder), Path(sys.argv[1]).resolve())
