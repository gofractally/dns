# Connect a domain to replicas

A registrar tells the parent zone which nameservers handle a domain. Each approved replica must serve the same owner and zone. Saving a zone in Home changes the chain's records only. The registrar and the node operator each make a separate decision.

1. **Prepare the zone.** Copy the existing records, including mail and ownership verification. Compare them before switching. If a record or feature is unsupported, keep the existing DNS provider. [Review DNSSEC before a move](https://docs.aws.amazon.com/Route53/latest/DeveloperGuide/migrate-dns-domain-in-use.html). This service is unsigned. A parent DS for an old key can cause validation failures. Stop and coordinate a transition with your registrar or continue using a signed service.
2. **Choose nameservers.** The current editor requires two distinct hostnames. Prefer independent replicas on different networks. Each operator must independently verify domain control, approve the same `zone=account` mapping and supply a reachable public IP. For example, prove control with a fresh operator-provided TXT challenge in the existing authoritative zone. Do not automatically authorize the first person to configure a matching zone on chain.
3. **Publish addresses.** For `ns1.example.com` serving `example.com`, add its public A and/or AAAA records at `ns1` in the zone. At the registrar register that child host with the same addresses. Repeat for every in-domain nameserver. Registrars may label this *glue records*, *register hosts* or *personal nameservers*. For names under an external provider's domain, have its operator confirm their public A and AAAA records. See [registrar instructions](https://docs.aws.amazon.com/Route53/latest/DeveloperGuide/domain-name-servers-glue-records.html) and [RFC 9471](https://www.rfc-editor.org/rfc/rfc9471.html#section-3.1).
4. **Test before switching.** From an independent network, check authoritative NS and SOA answers directly from every intended IP on UDP and TCP port 53. Compare serials with the saved zone, addresses with the intended glue, and critical records with the former provider. Confirm the node has caught up. An internal test cannot establish public reachability through a firewall or NAT.
5. **Delegate.** Open the saved zone's **Connect at your registrar** panel. Choose custom nameservers at the registrar and enter the two displayed hostnames. Creating child hosts alone does not delegate the domain. Recheck the parent referrals and keep the old provider available while the prior TTLs expire.

### Operator check

Use Python 3.9+ and BIND `dig` from a network that can reach the approved public endpoints. Replace the variables with the intended public addresses. `PARENT_IP` belongs to a server authoritative for the immediate parent zone, such as the registry's authority for a domain registered directly under a TLD.

```sh
python3 tools/delegation.py example.com --parent "$PARENT_IP" \
  --replica "ns1.example.com=$FIRST_IP" --replica "ns2.example.com=$SECOND_IP"
```

Repeat `--parent` for independent parent checks and `--replica` for every advertised IPv4 or IPv6 address. For a nameserver outside this domain, also provide `--authority "ns.provider.net=$PROVIDER_DNS_IP"` where the last IP is authoritative for the nameserver's own A and AAAA records.

The command makes nonrecursive requests only to the explicit public IPs, always on port 53. It compares the parent referral, in-domain glue, DS status, A and AAAA records, the child's NS set and its authoritative SOA over both transports. Exit status 0 means the selected observations agree, 1 identifies mismatches, and 2 indicates an incomplete check or invalid input. A match does not establish ownership, global propagation, full record equality or the freshness of a group of equally stale replicas. The command never edits a registrar, chain or host policy.
