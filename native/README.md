# Node build inputs

Use the [Psibase checkout pinned for this app](https://github.com/gofractally/psibase/tree/becb3265e6d1c9854b3ae8d80a005c6088356b3d). The [build script](build.py) checks the node and PSIO commits and works in a temporary local clone. The temporary clone gains the [DNS subsystem](dns.rs), its [settings manager](dns_manager.rs) and a [host settings renderer](host_admin.rs) in the Rust HTTP crate. The pinned entry points and existing x-admin authorization gate are checked before inserting the [admin route](route.rs.inc). No consensus changes or new socket imports into Wasm are required.

### Source checkout

Choose new directories outside the DNS repository. If you already have the matching stock CLI and packages, set `PSIBASE_PREFIX` to their installation prefix and skip the package build.

```sh
export PSIBASE_SRC="$out/psibase-src"
git clone --no-checkout https://github.com/gofractally/psibase.git "$PSIBASE_SRC"
git -C "$PSIBASE_SRC" checkout --detach becb3265e6d1c9854b3ae8d80a005c6088356b3d
git -C "$PSIBASE_SRC" submodule update --init --recursive
git clone --no-checkout https://github.com/gofractally/psio.git "$PSIBASE_SRC/external/psio"
git -C "$PSIBASE_SRC/external/psio" checkout --detach c9504032f069cdb49c6d6b7f6cf6a7add4a0413d
```

The expected PSIO revision is `c9504032f069cdb49c6d6b7f6cf6a7add4a0413d`. The integration test used matching prebuilt stock CLI and packages and a locally compiled Rust node.

### Stock package build

If rebuilding the prefix, follow the [pin's build prerequisites](https://github.com/gofractally/psibase/blob/becb3265e6d1c9854b3ae8d80a005c6088356b3d/.github/scripts/build.sh). Its toolchain uses Rust 1.100.0, WASI SDK 29, Binaryen 133 and Clang 20. Configure `WASI_SDK_PREFIX` for your WASI SDK on macOS. Building the stock web UIs requires Node 22 and Yarn 4.18. Use a separate Node environment with native TypeScript support for the DNS developer tools.

```sh
export PSIBASE_PREFIX="$out/stock"
export RUSTUP_TOOLCHAIN=1.100.0
rustup target add wasm32-wasip1 wasm32-unknown-unknown
cmake -S "$PSIBASE_SRC" -B "$out/stock-build" -DCMAKE_BUILD_TYPE=Release -DBUILD_DEBUG_WASM=OFF
cmake --build "$out/stock-build" --target package-index --parallel 4
mkdir -p "$PSIBASE_PREFIX/bin" "$PSIBASE_PREFIX/share"
cp "$out/stock-build/rust/release/psibase" "$PSIBASE_PREFIX/bin/"
cp -R "$out/stock-build/share/psibase" "$PSIBASE_PREFIX/share/"
```

Return to the [DNS-enabled node build](../README.md#build-the-dns-enabled-node) to add the local service and node binary to a new staging prefix.

### Admin boundary

The native node registers a trusted settings callback with text labels. The renderer escapes those labels and accepts only an enabled flag, a revision and a bounded list of entries. The operator selects the endpoint independently. The renderer is intentionally limited to these controls. It is a first example of a reusable host interface. It does not load arbitrary package HTML, scripts or a chain UI into the admin origin.

The host component list is under `/native/admin/apps/` on x-admin. Use the dashboard link after login. The route sits behind the existing per-request admin authorization and checks the origin on form changes. A bounded worker handles the callback outside the chain thread. The public editor never receives an admin cookie, token or copy of the local host policy.
