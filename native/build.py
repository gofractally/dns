#!/usr/bin/env python3
"""Build the pinned Rust node with the x-dns subsystem in a disposable tree."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

PIN = "becb3265e6d1c9854b3ae8d80a005c6088356b3d"
PSIO = "c9504032f069cdb49c6d6b7f6cf6a7add4a0413d"


def checkout(source, dest, revision):
    head = subprocess.check_output(["git", "-C", source, "rev-parse", "HEAD"], text=True)
    if head.strip() != revision:
        raise SystemExit(f"{source}: expected {revision}, got {head.strip()}")
    subprocess.run(["git", "clone", "--quiet", "--local", "--shared", "--no-checkout",
                    source, dest], check=True)
    subprocess.run(["git", "-C", dest, "checkout", "--quiet", "--detach", revision], check=True)


def install(src):
    main = src / "main.rs"
    text = main.read_text()
    for trigger, extra in [
        ("use psinode::options::", "mod dns;\n\n"),
        ("                if settings.packages.is_none() {",
         "                dns::register(&mut subsystems, settings.packages.is_some(), options.insecure_test_mode, &startup.root)?;\n")
    ]:
        if text.count(trigger) != 1:
            raise SystemExit(f"Unexpected psinode-rs entry point at {main}")
        text = text.replace(trigger, extra + trigger)
    main.write_text(text)
    for path in ["dns.rs", "dns_manager.rs"]:
        shutil.copyfile(Path(__file__).with_name(path), src / path)
    http = src.parents[1] / "psinode-http/src"
    for path in ["host_admin.rs", "admin.html"]:
        shutil.copyfile(Path(__file__).with_name(path), http / path)

    def before(path, anchor, addition):
        contents = path.read_text()
        if contents.count(anchor) != 1:
            raise SystemExit(f"Unexpected node entry point in {path}")
        path.write_text(contents.replace(anchor, addition + anchor))

    before(http/"lib.rs", "pub mod handle_request;", "pub mod host_admin;\n")
    before(http/"lib.rs", "    node.attach_marked_outlet(Arc::new(executor.clone()));",
           "    let _ = node.config.app_executor.set(Arc::new(executor.clone()));\n")
    before(http/"lib.rs", "    node.attach_marked_outlet(executor);",
           "    let _ = node.config.app_executor.set(executor.clone());\n")
    handle = http / "handle_request.rs"
    before(handle, "    pub on_shutdown: Option<OnShutdown>,",
           "    pub app_executor: std::sync::OnceLock<Arc<dyn crate::node::Executor>>,\n")
    before(handle, "            on_shutdown: None,", "            app_executor: Default::default(),\n")
    # Require an exact match for the privileged dispatch gate, including its
    # refusal. Never install a component handler ahead of the admin check.
    gate = ('        if !self.base.said_admin() {\n'
            '            send(builder.error(401, "Not authorized"));\n'
            '            return Ok(());\n'
            '        }\n\n')
    contents = handle.read_text()
    if contents.count(gate) != 1:
        raise SystemExit("The pinned x-admin check has changed")
    route = Path(__file__).with_name("route.rs.inc").read_text()
    handle.write_text(contents.replace(gate, gate + route))


def build():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pin", type=Path, help="pinned psibase checkout including external/psio")
    parser.add_argument("work", type=Path, help="separate output and Rust build cache directory")
    parser.add_argument("--offline", action="store_true", help="require cargo dependencies cached")
    parser.add_argument("--release", action="store_true", help="build optimized psinode-rs")
    args = parser.parse_args()
    work, pin = args.work.resolve(), args.pin.resolve()
    if work == pin or pin in work.parents:
        parser.error("Choose a work directory outside the pin")
    work.mkdir(exist_ok=True, parents=True)
    target = work / "target"
    with tempfile.TemporaryDirectory(dir=work) as tmp:
        stage = Path(tmp) / "psibase"
        checkout(pin, stage, PIN)
        checkout(pin / "external/psio", stage / "external/psio", PSIO)
        node = stage / "rust/node"
        install(node / "psinode/src")
        flags = ["--locked", "--target-dir", target, "-p", "psinode", "--bin", "psinode-rs"]
        if args.offline:
            flags.append("--offline")
        if args.release:
            flags.append("--release")
        subprocess.run(["cargo", "test", *flags, "dns::"], cwd=node, check=True)
        subprocess.run(["cargo", "build", *flags], cwd=node, check=True)
        binary = target / ("release" if args.release else "debug") / "psinode-rs"
        output = work / "bin" / binary.name
        output.parent.mkdir(exist_ok=True)
        candidate = Path(tmp) / binary.name
        shutil.copy2(binary, candidate)
        os.replace(candidate, output)
        print(output)


if __name__ == "__main__":
    build()
