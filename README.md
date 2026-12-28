# DNS for Psibase

Edit public records in Home and answer authoritative DNS queries from a Rust Psibase node. One [release archive](#one-download-two-install-decisions) contains the app and its optional host service. Deploying the app never opens a port. On a prepared host, sign in to **x-admin → Host components → Authoritative DNS** to enable DNS and approve zones.

| Component | Responsibility |
| --- | --- |
| [`@dns`](rust/dns/src/lib.rs) | The signed owner edits a zone in replicated tables. Different owners may prepare the same domain. |
| [`@dns+1`](rust/query/src/lib.rs), [client plugin](rust/client/src/lib.rs) and [editor](ui/console.ts) | Home loads a named record with prepared PQL, submits typed edits and shows the registrar instructions for the saved zone. |
| [Native subsystem](native/dns.rs) | The Rust `psinode-rs` process owns UDP and TCP on the same address and port. It selects the operator-approved account using the longest whole-label zone suffix. |
| [`@x-dns`](rust/x-dns/src/lib.rs) | Operator-installed Wasm reads the selected owner's zone and records from the node's current chain state, then returns a DNS packet. |

The native worker calls only local `x-dns.answer(owner, zone, tcp, packet)` with binary PSSZ. It has a bounded work queue, I/O deadlines and its own Wasm cache. The responder opens read-only handles on two `dns` tables. A missing name can require one further indexed seek for descendants to distinguish an empty nonterminal from NXDOMAIN. There is no zone scan, polling, HTTP forwarding or separate DNS process. Node.js is used by development tools only.

**This is an authoritative DNS example.** Use a disposable node and loopback for testing. Public operation needs independent replicas, a policy for accepting domains and serving stale or reversible chain state, traffic controls and monitoring. The zone is unsigned. Review the privileged local Wasm before installing it.

## Build and test

This checkout targets [Psibase `becb3265`](https://github.com/gofractally/psibase/tree/becb3265e6d1c9854b3ae8d80a005c6088356b3d). Use the [PsiSDK](https://github.com/gofractally/psisdk) build that provides the **units** profile and Files handle in [pside.lock](pside.lock). The command `psidk install --sdk units --dest /path/to/PsiSDK` installs a kit. For an offline installation, add `--offline /path/to/matching-packs`. An installation with a different lock cannot reproduce these artifacts.

From the project root, point `PSIDK_HOME` at the matching installed kit. Keep this shell open so later steps can use its output directory.

```sh
set -eu
export PSIDK_HOME=/absolute/path/to/PsiSDK
out=$(mktemp -d)
"$PSIDK_HOME/psidk" deps check .
"$PSIDK_HOME/psidk" build . --release --clean --out "$out/app"
"$PSIDK_HOME/psidk" verify "$out/app" --profile release --report json > "$out/verification.json"
python3 -B tests/delegation.py
```

Open this folder in PsiDE and choose **Tests** → **Run all**, or run `"$PSIDK_HOME/psidk" test . --browser chromium`. Both use [tests/suite.json](tests/suite.json). The CLI uses a temporary local test site. The browser checks and recorded delegation fixtures require no live chain or registrar. The release contains the DNS service, query service, client plugin and site.

### Build and verify the optional host package

The host package needs Python 3.11+ (or Python 3.9–3.10 with `tomli`) and Node.js with TypeScript stripping. The following commands use only local inputs and leave network listeners off.

```sh
python3 -B tools/units.py "$PSIDK_HOME" "$out/units"
export CLPSI_PSIDE_SDK="$out/units"
node --experimental-strip-types tools/x-dns.mts "$out/service"
node --experimental-strip-types tests/plugin.mts "$PSIDK_HOME/ide" "$out/app"
python3 -B tests/bundle.py "$out/app" "$out/service"
python3 -B tools/bundle.py "$out/app" "$out/service" "$out/DNS.zip"
```

`tools/units.py` checks the installed inventory digest, the SDK in `pside.lock` and every compiler input. When upgrading the SDK, review the installed inventory and update `MANIFEST` in the script alongside the lock. The host compiler reads `rust/x-dns/Cargo.toml` as a separate service target. Only the host package declares its privileged flag.

### Build and test a DNS-enabled node

The following integration tests **start a disposable node and bind local ports**. This requires Git, Rust with Cargo, BIND `dig` and the matching stock Psibase CLI and packages. See [stock build inputs](native/README.md). Set `PSIBASE_SRC` to the pinned Psibase checkout with its corresponding `external/psio` checkout, and `PSIBASE_PREFIX` to the stock prefix.

```sh
unzip -q "$out/DNS.zip" -d "$out/release"
python3 native/build.py "$PSIBASE_SRC" "$out/native"
python3 tools/stage.py --admin-link "$PSIBASE_PREFIX" "$out/native/bin/psinode-rs" "$out/release/host" "$out/host"
python3 -B tests/admin.py "$out/host"
python3 -B tests/integration.py --admin "$out/release/app" "$out/host" "$out/units"
```

`native/build.py` checks both Git revisions, adds the subsystem to a temporary checkout, runs its Rust tests and builds the executable. It accepts `--release` for optimized native code and `--offline` when Cargo inputs are cached. Staging creates a new prefix with `XDns` and `XDnsHost`. The optional `--admin-link` builds a local variant of the staged XAdmin package with a fixed **Host components** link, new package version, digest and Files CID. It preserves the original admin service Wasm and login policy. No component scripts are injected. The stock checkout and the installed prefix stay unchanged.

The integration test creates a private Rust producer, a Unix socket, temporary signing keys and a loopback high port. It boots the stock consensus packages, signs the Files upload and deployment, then registers the generated service schema with Packages for the text input of `psibase push`. It checks typed client actions, live binary PQL, owner and stale-write rejection, record changes and deletion, overlapping zones, DNS errors, TCP framing, truncation and shutdown. It uses `lsof` to check the producer's sockets and `curl` to check the site when available.

## One download, two install decisions

The example archive format, `app-with-host-v1`, is implemented here. A stock psidk install understands the extracted `app/` directory. There is no requirement for an SDK-wide package format change.

* `app/` contains the unmodified psidk application bundle. Verify it with `psidk verify /path/to/app --profile release` and deploy this directory alone to the chain.
* `host/` contains local packages `XDns.psi` and `XDnsHost.psi` plus their index. The operator stages them separately. The source for the needed Rust node extension is in `app/source/native/`. Stock binaries do not listen for DNS. No platform-specific executable is in this archive.
* `manifest.json` identifies the app, SDK, local service, required pin, endpoint setting, admin path and artifact digests. Compare the archive digest with a trusted source. These are integrity checks. Installing a privileged local service still requires the operator to trust its code. The listed capabilities describe the intended use. They are not an enforced permission sandbox.

### Managed listener

Use the staged node on a new database with `--database-template XDnsHost`. For example, pass this environment setting to the Rust process and leave the two fixed settings below unset.

```sh
export PSINODE_DNS_ADMIN=127.0.0.1:15353
```

The operator chooses the only permitted address and port. The listener starts **off** on the first run. On the node's HTTPS `x-admin` page, sign in, follow **Host components → Authoritative DNS**, enter one `zone=account` per line, check **Enable on this node** and save. Enter up to 128 zones. Follow the link from the dashboard because this pin requires a same-origin page for privileged requests. This mode is independent of the public DNS editor and of other hosts.

Changes apply immediately. An occupied port or a failed settings write preserves the previous state. Stale forms are rejected. A disabled service closes both sockets and existing TCP sessions. The node stores the settings as typed PSSZ in `x-dns.pssz` in its own data directory. Changing the launch address requires fresh approval. To remove the control entirely, restart without the DNS environment settings. Restoring the same previously approved endpoint reuses its saved settings.

### Fixed listener

For a deployment managed by environment settings, omit `PSINODE_DNS_ADMIN`. Use the same `XDnsHost` template, which includes `XDefault`. Supply both environment variables to the Rust process when it starts. The following settings keep DNS local.

```sh
export PSINODE_DNS_LISTEN=127.0.0.1:15353
export PSINODE_DNS_ZONES=example.test=alice,team.example.test=bob
```

With all three variables absent the subsystem stays off. Run the same integration test without `--admin` to exercise the fixed listener. A partial configuration, duplicate zone, invalid binding or port conflict fails startup. Use a single explicit unicast address and port. In insecure test mode the listener must stay on loopback. Stop the node to close both sockets. After the zone is configured you can query it with

```sh
dig +norecurse @127.0.0.1 -p 15353 www.example.test A
dig +norecurse +tcp @127.0.0.1 -p 15353 example.test SOA
```

Here Bob's `team.example.test` takes precedence over Alice's `example.test`. An unconfigured child cannot fall through to the parent. The authority refuses names outside the map. A missing local service produces SERVFAIL. **Verify domain control independently before approving a mapping.** Anyone can prepare records in their own account.

## Editing and delegation

In Home, enter the domain and load the records. Leave the relative name empty for the apex. Fill in both nameservers and an SOA mailbox such as `hostmaster.example.test` under **Zone settings**. Use lowercase ASCII names without trailing dots. All records are public.

Open **Connect at your registrar** for the saved names and serial. The [delegation guide](DELEGATION.md) explains host registration, delegation checks and what the operator can verify.

| Interface | Behavior |
| --- | --- |
| `configure(owner, zone, expected, primary, secondary, mailbox, ttl)` | At serial 0 creates the zone. Later changes use its current serial. Generates apex NS and SOA. |
| `set(owner, zone, expected, label, ttl, values)` | Replaces all records at one relative name. An empty list deletes the row. Both actions require the owner, increment the serial once and emit public events. |
| `snapshot(owner, zone, label)` | Returns the selected records and zone metadata, or null for a new zone. Regenerate the projection after schema changes with `node tools/prepare.mts /path/to/pql-schema.bin` using the app's binary `/pql-schema` response. |

A, AAAA, CNAME, MX, TXT, SRV and CAA are supported. Up to four values share one TTL at a name. TTLs range from 30 to 86,400 seconds. Zone and relative name each allow 120 bytes, labels 63 bytes and TXT 255 UTF-8 bytes. Duplicate records and mixed CNAMEs are rejected. CNAME replies contain the alias only.

The [wire implementation](rust/x-dns/src/wire.rs) accepts one IN question up to 4,096 bytes and refuses ANY. UDP responses are capped at 512 bytes by default or 1,232 with EDNS. It supports [negative replies with SOA](https://www.rfc-editor.org/rfc/rfc2308.html) and [length-prefixed TCP](https://www.rfc-editor.org/rfc/rfc7766.html). There is no recursion, DNSSEC signing, wildcard synthesis, child-zone referral, zone transfer or automatic registrar modification.
