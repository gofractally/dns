# DNS for PsiDE

An account controls public DNS records in the network’s replicated state. A node operator can choose which zones to serve. This repository contains both sides of a local demonstration. No Internet nameserver, delegation or resolver changes are required.

## Who runs what

| Component | Authority and sockets |
| --- | --- |
| `@dns` | Consensus service. Only the signed owner can configure or change records in their namespace. The replicated tables are the source of truth. |
| `@dns+1` | Read-only PQL query and static site. The Home console reads one relative name at a time and submits typed edits via the DNS client plugin. |
| `@x-dns` | Optional local Wasm service. Runs inside the **psinode-rs process**. Receives a DNS wire question from `x-http` and reads `@dns` through read-only database handles. No socket imports, zone files, polling, or writes. |
| `tools/listen.mts` | Separate **Node.js process**. Binds UDP and TCP on the same high port on **127.0.0.1 only**. Checks the operator’s map, frames TCP and forwards binary DNS packets to the Rust node over a private Unix socket. |

In the lab, only the Rust process listens on the Unix socket. The listener process owns both IP sockets. Deploying the app enables neither the host package nor the listener. The standard `XDefault` package is unchanged. An operator explicitly selects `XDnsHost`, which depends on `XDefault` and `XDns`. The package is privileged to read service tables directly. Review and pin its source before installing on a node.

Alice and Bob can each prepare `example.test`. The operator selects exactly one, for example `example.test=alice`. The listener uses the longest matching whole-label suffix and refuses unlisted names. A DNS packet can never supply a service account or HTTP path. The internal HTTP adapter can read any **public** owner namespace and must stay behind the private socket. Serve only delegations whose control the operator has independently verified. An on-chain zone record alone proves no ownership of a public domain.

## Reproduce on a disposable node

Use a matching 0.29.0 development toolchain with `clpsi`, the locked PsiDE SDK, Node.js with TypeScript stripping (tested with 25.9), Python 3, and `dig`. Set `CLPSI_PSIDE_SDK` to the absolute SDK directory containing `host.mjs` and `network/`. Set `PSIBASE_PREFIX` to a stock Rust node installation containing `bin/{psibase,psinode-rs}` and `share/psibase/packages`. On a packaged Mac build the prefix is the app’s `Contents/Resources` directory.

```sh
set -eu
out=$(mktemp -d)
clpsi pside build . --profile release --out "$out/app"
clpsi pside verify "$out/app" --profile release
clpsi pside test . --browser chromium
clpsi pside test . --browser webkit
node tools/x-dns.mts "$out/service"
python3 tools/stage.py "$PSIBASE_PREFIX" "$out/service" "$out/host"
python3 tests/integration.py "$out/app" "$out/host" "$CLPSI_PSIDE_SDK"
```

Stock PsiDE builds the network app. The additional build command uses the matching SDK’s compiler and schema tools for the host-only Wasm. It keeps the privileged local service outside the network deployment manifest. The staging command creates a separate node installation and refuses to overwrite an existing one. Only these build tools serialize package and schema metadata to JSON. Record storage, client arguments, actions and PQL payloads use typed PSSZ. The DNS adapter sends native binary DNS messages.

The integration suite boots a fresh, insecure **test-only** producer behind a private Unix socket with peer networking disabled. It deploys the service and query, creates temporary signing keys for Alice and Bob, checks cross-account rejection, checks the generated client Wasm against the service schema, and compares prepared binary PQL with real DNS replies. It tests EDNS, UDP truncation, TCP frames, negative answers, live edits and deletion. It stops both processes and removes the private database and temporary keys on exit. The browser cases exercise the console against a test backend. They do not automate Home’s signing prompt. Neither suite modifies a running node or tests propagation across multiple physical nodes.

For manual observation while a test node and the listener are running, use these commands with the selected port. A long-lived lab can start the listener separately after starting a private Rust node with `--database-template XDnsHost` and deploying the network app.

```sh
node tools/listen.mts /absolute/private/socket lab.test 15353 example.test=alice
# From another terminal
dig +norecurse @127.0.0.1 -p 15353 www.example.test A
dig +norecurse +tcp @127.0.0.1 -p 15353 example.test SOA
```

Stop the listener to close both DNS sockets. The demo intentionally cannot bind to port 53 or a public interface.

## Editing and protocol

In Home, enter a domain and a relative name. Leave the name blank for the apex. Load the zone, fill in its two name servers and SOA mailbox, then save the records at the selected name. Use lower-case names without a trailing dot. Enter the SOA mailbox as a DNS name such as `hostmaster.example.test`. All records are public. Never store secrets here.

* `configure(owner, zone, expected, primary, secondary, mailbox, ttl)` creates a zone at expected serial 0 or revises its authority at the current serial. It generates the apex NS and SOA answers.
* `set(owner, zone, expected, label, ttl, values)` replaces all records at one relative name. Empty values delete the row. The sender must equal the owner. Each successful action advances the zone serial once, so a stale editor cannot overwrite newer changes. Duplicate entries and mixed CNAMEs are rejected. The client plugin takes the owner from its Home session.
* `snapshot(owner, zone, label)` returns the requested named records and zone metadata, or null for a new zone. The query uses a prepared projection. Regenerate `ui/snapshot.ts` after changing the schema with `node tools/prepare.mts /path/to/pql-schema.bin`, using the binary response from the app’s `/pql-schema`.
* Records support A, AAAA, CNAME, MX, TXT, SRV and CAA. Up to four values share a TTL at one name. Allowed TTLs are 30 through 86,400 seconds. Zone and relative name each allow 120 bytes, labels up to 63 bytes, and TXT up to 255 UTF-8 bytes. The service records public change events, including the serial.
* The responder reads the current state visible to this node. A DNS query needs one zone lookup and one name lookup. A missing name can require one additional indexed seek for descendants to distinguish an empty nonterminal from NXDOMAIN. No zone scan is needed. A resolver may retain old answers until their TTL expires.

## Scope

This is a small authoritative demo, without recursion, DNSSEC, wildcard synthesis, child-zone referrals, alias chasing, zone transfers or a public deployment path. It accepts one IN question, refuses ANY, and caps accepted questions at 4096 bytes. UDP replies are limited to 512 bytes by default or at most 1232 with EDNS. CNAME answers return the alias only. An operational Internet deployment also needs a verified delegation workflow, redundant authorities, abuse controls, monitoring for stale node state, and a policy for public exposure and finality.

The wire implementation follows the question and resource record layouts in [RFC 1035](https://www.rfc-editor.org/rfc/rfc1035.html), uses SOA for negative answers per [RFC 2308](https://www.rfc-editor.org/rfc/rfc2308.html), supports length-prefixed TCP queries as described in [RFC 7766](https://www.rfc-editor.org/rfc/rfc7766.html), and checks the single question restriction in [RFC 9619](https://www.rfc-editor.org/rfc/rfc9619.html).
