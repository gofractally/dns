# DNS for Psibase

Edit public records in Home and answer authoritative DNS queries from a Rust Psibase node. The app and the operator's listener are independently installed. Deploying the app never opens a port.

| Component | Responsibility |
| --- | --- |
| [`@dns`](rust/dns/src/lib.rs) | The signed owner edits a zone in replicated tables. Different owners may prepare the same domain. |
| [`@dns+1`](rust/query/src/lib.rs), [client plugin](rust/client/src/lib.rs) and [editor](ui/console.ts) | Home loads a named record with prepared PQL, submits typed edits and shows the registrar instructions for the saved zone. |
| [Native subsystem](native/dns.rs) | The Rust `psinode-rs` process owns UDP and TCP on the same address and port. It selects the operator-approved account using the longest whole-label zone suffix. |
| [`@x-dns`](rust/x-dns/src/lib.rs) | Operator-installed Wasm reads the selected owner's zone and records from the node's current chain state, then returns a DNS packet. |

The native worker calls only local `x-dns.answer(owner, zone, tcp, packet)` with binary PSSZ. It has a bounded work queue, I/O deadlines and its own Wasm cache. The responder opens read-only handles on two `dns` tables. A missing name can require one further indexed seek for descendants to distinguish an empty nonterminal from NXDOMAIN. There is no zone scan, polling, HTTP forwarding or separate DNS process. Node.js is used by development tools only.

**This is an authoritative DNS example.** Use a disposable node and loopback for testing. Public operation needs independent replicas, a policy for accepting domains and serving stale or reversible chain state, traffic controls and monitoring. The zone is unsigned. Review the privileged local Wasm before installing it.

## Build and test

This repository targets [Psibase `becb3265`](https://github.com/gofractally/psibase/tree/becb3265e6d1c9854b3ae8d80a005c6088356b3d) and the [PsiSDK v0.2.0-preview release](https://github.com/gofractally/psisdk/releases/tag/v0.2.0-preview). Use its `psidk` for your OS and the `units` profile pinned by [pside.lock](pside.lock). Check the release checksums. From this checkout, with the extracted `psidk` on your path, run

```sh
set -eu
out=$(mktemp -d)
psidk install --sdk units --dest "$out/sdk"
"$out/sdk/psidk" build . --profile release --clean --out "$out/app"
"$out/sdk/psidk" verify "$out/app" --profile release
"$out/sdk/psidk" test . --browser chromium
python3 -B tests/delegation.py
```

The app build includes the service, PQL query, client plugin and site. The browser tests can also run in the PsiDE Tests panel. The delegation fixtures use no network.

### Build the DNS-enabled node

You need Git, Rust with Cargo, Python 3.9+, Node.js with TypeScript stripping (tested with 25.9), BIND `dig` and the matching stock Psibase CLI and packages. See [stock build inputs](native/README.md). Set `PSIBASE_SRC` to the checkout of the pin with its pinned `external/psio` checkout, and `PSIBASE_PREFIX` to the stock prefix. Keep the same `out` directory as above.

```sh
curl -fLsS https://github.com/gofractally/psisdk/releases/download/v0.2.0-preview/units.json -o "$out/units.json"
python3 tools/units.py "$out/sdk" "$out/units.json" "$out/units"
export CLPSI_PSIDE_SDK="$out/units"
node tools/x-dns.mts "$out/service"
python3 native/build.py "$PSIBASE_SRC" "$out/native"
python3 tools/stage.py "$PSIBASE_PREFIX" "$out/native/bin/psinode-rs" "$out/service" "$out/host"
python3 -B tests/integration.py "$out/app" "$out/host" "$out/units"
```

`tools/units.py` checks the release manifest digest and all compiler inputs before use. The host build uses the same locked libraries as the app. `native/build.py` checks both Git revisions, adds the subsystem to a temporary checkout, runs its Rust tests and builds the executable. It accepts `--release` for optimized native code and `--offline` when Cargo inputs are cached. Staging creates a new prefix with the stock package set plus `XDns` and `XDnsHost`. The stock checkout and the installed prefix stay unchanged.

The integration test creates a private Rust producer, a Unix socket, temporary signing keys and a loopback high port. It boots the stock consensus packages, signs the Files upload and deployment, then registers the generated service schema with Packages for the text input of `psibase push`. It checks typed client actions, live binary PQL, owner and stale-write rejection, record changes and deletion, overlapping zones, DNS errors, TCP framing, truncation and shutdown. It uses `lsof` to check the producer's sockets and `curl` to check the site when available.

## Operator settings

Select `--database-template XDnsHost` when creating a **new** node with the staged executable. This template includes `XDefault`. Supply both environment variables to the Rust process when it starts. The following settings keep DNS local.

```sh
export PSINODE_DNS_LISTEN=127.0.0.1:15353
export PSINODE_DNS_ZONES=example.test=alice,team.example.test=bob
```

With both variables absent the subsystem stays off. A partial configuration, duplicate zone, invalid binding or port conflict fails startup. Use a single explicit unicast address and port. In insecure test mode the listener must stay on loopback. Stop the node to close both sockets. After the zone is configured you can query it with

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
