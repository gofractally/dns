mod wire;

#[psibase::service(name = "x-dns")]
pub mod service {
    use crate::wire;
    use dns::tables::*;
    use psibase::*;

    fn on_chain<R: TableRecord, T: Table<R>>() -> T {
        T::from_handle(KvHandle::open_direct(
            DbId::Service,
            &psio::to_key(&(account!("dns"), T::TABLE_INDEX)),
            KvMode::Read,
        ))
    }

    fn reply(status: u16, body: Vec<u8>) -> Option<HttpReply> {
        Some(HttpReply {
            status,
            contentType: "application/dns-message".into(),
            headers: vec![HttpHeader::new("Cache-Control", "no-store")],
            body,
        })
    }

    #[action]
    #[allow(non_snake_case)]
    fn serveSys(request: HttpRequest, socket: Option<i32>) -> Option<HttpReply> {
        let _ = socket;
        if get_sender() != account!("x-http") {
            abort_message("Expected x-http")
        }
        let path = request.path();
        if path.len() > 190 || !path.starts_with("/v1/") {
            return None;
        }
        if request.method != "POST"
            || request.contentType != "application/dns-message"
            || request.body.len() > 4096
        {
            return reply(400, vec![]);
        }
        let mut parts = path[4..].split('/');
        let tcp = match parts.next()? {
            "udp" => false,
            "tcp" => true,
            _ => return None,
        };
        let user = parts.next()?;
        let owner = user.parse::<AccountName>().ok()?.number();
        let zone = parts.next()?;
        if parts.next().is_some() || !dns_core::valid_name(zone, false) {
            return None;
        }
        let Some(query) = wire::Query::read(&request.body) else {
            return reply(200, wire::error(&request.body, 1));
        };
        if !query.permitted(zone) {
            return reply(200, wire::error(&request.body, 5));
        }
        let Some(config) = on_chain::<_, ZoneTable>()
            .get_index_pk()
            .get(&(owner, zone.to_string()))
        else {
            return reply(200, wire::error(&request.body, 5));
        };
        let names = on_chain::<_, NamesTable>();
        let label = query.relative(zone);
        let name = dns_core::reverse(label);
        let row = names
            .get_index_pk()
            .get(&(owner, zone.to_string(), name.clone()));
        let descendant = if row.is_none() && !name.is_empty() {
            let prefix = name + ".";
            names
                .get_index_pk()
                .range((owner, zone.to_string(), prefix.clone())..)
                .next()
                .is_some_and(|candidate| {
                    candidate.owner == owner
                        && candidate.zone == zone
                        && candidate.reversed.starts_with(&prefix)
                })
        } else {
            false
        };
        reply(200, query.answer(&config, row.as_ref(), descendant, tcp))
    }
}
