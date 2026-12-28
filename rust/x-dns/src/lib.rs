mod wire;

#[psibase::service(name = "x-dns")]
pub mod service {
    use crate::wire;
    use dns::tables::*;
    use dns_core::Name;
    use psibase::*;
    use psio::pssz::BoundedList;

    fn on_chain<R: TableRecord, T: Table<R>>() -> T {
        T::from_handle(KvHandle::open_direct(
            DbId::Service,
            &psio::to_key(&(account!("dns"), T::TABLE_INDEX)),
            KvMode::Read,
        ))
    }

    #[action]
    fn answer(
        owner: AccountNumber,
        zone: Name,
        tcp: bool,
        packet: BoundedList<u8, 4096>,
    ) -> Vec<u8> {
        if get_sender() != AccountNumber::default() {
            abort_message("Only the node can dispatch a DNS request")
        }
        let zone = zone.0.as_str();
        let packet = packet.0.as_slice();
        let Some(query) = wire::Query::read(packet) else {
            return wire::error(packet, 1);
        };
        if !dns_core::valid_name(zone, false) || !query.permitted(zone) {
            return wire::error(packet, 5);
        }
        let Some(config) = on_chain::<_, ZoneTable>()
            .get_index_pk()
            .get(&(owner, zone.to_string()))
        else {
            return wire::error(packet, 5);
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
        query.answer(&config, row.as_ref(), descendant, tcp)
    }
}
