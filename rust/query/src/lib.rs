#[psibase::service(name = "dns+1", query = "Query")]
#[allow(non_snake_case)]
pub mod service {
    use dns::tables::*;
    use dns_core::{reverse, valid_name, Record};
    use psibase::*;

    #[derive(psio::GraphqlObject)]
    struct Entry {
        kind: String,
        value: String,
    }
    impl From<Record> for Entry {
        fn from(record: Record) -> Entry {
            let (kind, value) = match record {
                Record::A(ip) => ("A", std::net::Ipv4Addr::from(ip).to_string()),
                Record::Aaaa(ip) => ("AAAA", std::net::Ipv6Addr::from(ip).to_string()),
                Record::Txt(text) => ("TXT", text.0),
                Record::Cname(name) => ("CNAME", name.0),
                Record::Mx((p, name)) => ("MX", format!("{} {}", p, name.0)),
                Record::Srv((p, w, port, name)) => {
                    ("SRV", format!("{} {} {} {}", p, w, port, name.0))
                }
                Record::Caa((flags, tag, value)) => {
                    ("CAA", format!("{} {} {}", flags, tag.0, value.0))
                }
            };
            Self {
                kind: kind.to_owned(),
                value,
            }
        }
    }
    #[derive(psio::GraphqlObject)]
    struct Snapshot {
        serial: u32,
        primary: String,
        secondary: String,
        mailbox: String,
        ttl: u32,
        recordTtl: u32,
        records: Vec<Entry>,
    }
    pub struct Query;
    #[psio::graphql_object]
    impl Query {
        /// Return one zone header and only the records at the requested relative label.
        fn snapshot(&self, owner: AccountNumber, zone: String, label: String) -> Option<Snapshot> {
            if !valid_name(&zone, false) || !label.is_empty() && !valid_name(&label, true) {
                return None;
            }
            let config = ZoneTable::with_service(dns::SERVICE)
                .get_index_pk()
                .get(&(owner, zone.clone()))?;
            let data = NamesTable::with_service(dns::SERVICE).get_index_pk().get(&(
                owner,
                zone,
                reverse(&label),
            ));
            Some(Snapshot {
                serial: config.serial,
                primary: config.primary.0,
                secondary: config.secondary.0,
                mailbox: config.mailbox.0,
                ttl: config.ttl,
                recordTtl: data.as_ref().map(|n| n.ttl).unwrap_or(config.ttl),
                records: data
                    .map(|n| n.values.0.into_iter().map(Into::into).collect())
                    .unwrap_or_default(),
            })
        }
    }
    #[action]
    #[allow(unused_variables)]
    fn serveSys(
        request: HttpRequest,
        socket: Option<i32>,
        user: Option<AccountNumber>,
    ) -> Option<HttpReply> {
        if get_sender() != psibase::services::http_server::SERVICE {
            abort_message("Only HTTP")
        }
        serve_pql(&request, &Query).or_else(|| serve_site(&request, "site"))
    }
}
