"""Exercise both packaging commands with a real, verified app and x-dns build."""
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
import zipfile

TOOLS = Path(__file__).resolve().parents[1]/"tools"


def sha(data):
    return hashlib.sha256(data).hexdigest()


class Bundle(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.app = shutil.copytree(APP, self.root/"app")
        self.host = shutil.copytree(HOST, self.root/"service")

    def command(self, name, *args, fail=False):
        result = subprocess.run([sys.executable, "-B", TOOLS/name, *args], cwd=self.root,
                                capture_output=True, text=True)
        self.assertEqual(result.returncode == 0, not fail, result.stderr or result.stdout)
        if fail:
            self.assertFalse(args[-1].exists(), result.stderr)

    def build(self, output="dns.zip", fail=False):
        dest = self.root/output
        self.command("bundle.py", self.app, self.host, dest, fail=fail)
        return dest

    def test_repeatable_complete_release(self):
        first = self.build()
        os.utime(self.app/"psibase.json", (1, 1))
        os.utime(self.host/"x-dns.wasm", (1, 1))
        self.assertEqual(first.read_bytes(), self.build("again.zip").read_bytes())
        with zipfile.ZipFile(first) as z:
            files = {p.relative_to(self.app).as_posix(): p.read_bytes()
                     for p in self.app.rglob("*") if p.is_file()}
            host = {"host/XDns.psi", "host/XDnsHost.psi", "host/index.json"}
            self.assertCountEqual(z.namelist(), {"app/"+p for p in files} | host | {"manifest.json"})
            for name, data in files.items():
                self.assertEqual(z.read("app/"+name), data, name)
            manifest = json.loads(z.read("manifest.json"))
            self.assertEqual(manifest["app"]["account"], "dns")
            rows = sorted([[name, sha(data)] for name, data in files.items()],
                          key=lambda row: row[0].encode("utf-16-be"))
            self.assertEqual(manifest["app"]["bundle"],
                             sha(json.dumps(rows, separators=(",", ":"), ensure_ascii=False).encode()))
            local = manifest["host"]
            self.assertTrue(local["optional"] and local["native"]["required"])
            self.assertFalse(local["enabledByDefault"] or local["native"]["included"])
            self.assertEqual(local["adminPath"], "/native/admin/apps/x-dns")
            self.assertEqual(local["sha256"], {p: sha(z.read(p)) for p in host})
            dns, template = json.loads(z.read("host/index.json"))
            self.assertEqual([d["name"] for d in template["depends"]], ["XDefault", "XDns"])
            self.assertEqual(dns["services"], ["x-dns"])
            for entry in [dns, template]:
                self.assertEqual(entry["scope"], "local")
                self.assertEqual(entry["sha256"], sha(z.read("host/"+entry["file"])))
            with zipfile.ZipFile(io.BytesIO(z.read("host/XDns.psi"))) as pkg:
                self.assertCountEqual(pkg.namelist(),
                                      ["meta.json", "service/x-dns.json", "service/x-dns.wasm"])
                self.assertNotIn("server", json.loads(pkg.read("service/x-dns.json")))
                self.assertEqual(pkg.read("service/x-dns.wasm"), (self.host/"x-dns.wasm").read_bytes())

    def test_staging_uses_exact_packages_and_rejects_changes(self):
        stock = self.root/"stock"
        (stock/"bin").mkdir(parents=True)
        cli = stock/"bin/psibase"
        cli.write_bytes(b"fixture")
        packages = Path("share/psibase/packages")
        (stock/packages).mkdir(parents=True)
        (stock/packages/"index.json").write_text('[{"name":"XDefault"}]')
        release = self.root/"extracted"
        with zipfile.ZipFile(self.build()) as z:
            z.extractall(release)
        host = release/"host"
        for name, source in [("raw", self.host), ("packed", host)]:
            dest = self.root/name
            self.command("stage.py", stock, cli, source, dest)
            for pkg in ("XDns.psi", "XDnsHost.psi"):
                self.assertEqual((dest/packages/pkg).read_bytes(), (host/pkg).read_bytes())
            self.assertEqual(json.loads((dest/packages/"index.json").read_bytes()),
                             [{"name": "XDefault"}, *json.loads((host/"index.json").read_bytes())])
        with zipfile.ZipFile(host/"XDns.psi", "a") as z:
            z.writestr("data/x-admin/script.js", "unexpected")
        self.command("stage.py", stock, cli, host, self.root/"modified", fail=True)

    def test_reject_wrong_source_account_or_missing_query(self):
        manifest = self.app / "source/app.toml"
        original = manifest.read_text(encoding="utf-8")
        for key, other in [('account = "dns"', 'account = "other"'), ('[query]', '[other]')]:
            with self.subTest(key=key):
                self.assertIn(key, original)
                manifest.write_text(original.replace(key, other), encoding="utf-8")
                self.build(fail=True)

    def test_reject_mismatched_input(self):
        config = self.host/"x-dns.json"
        original = config.read_bytes()
        wasm = self.host/"x-dns.wasm"
        binary = wasm.read_bytes()
        for change in [{"server": "x-dns"}, {"flags": []}]:
            wrong = json.dumps({**json.loads(original), **change}).encode()
            config.write_bytes(wrong)
            wasm.write_bytes(binary[:-len(original)] + wrong)
            self.build(fail=True)
        config.write_bytes(original)
        self.build(fail=True)  # detached schema differs from the embedded one
        wasm.write_bytes(binary[:8] + bytes(1 << 20) + binary[8:])
        self.build(fail=True)  # a raw single-block CID would be incorrect
        wasm.write_bytes(binary)
        (self.app/"source/escape").symlink_to(config)
        self.build(fail=True)
        (self.app/"source/escape").unlink()
        (self.app/"psibase.json").write_text('{"account":"other"}')
        self.build(fail=True)


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit("usage: tests/bundle.py APP_DIR HOST_DIR")
    APP, HOST = map(Path, sys.argv[1:])
    unittest.main(argv=sys.argv[:1])
