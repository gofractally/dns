#[psibase::service_tables]
pub mod tables {
    use dns_core::{Name, Values};
    use psibase::AccountNumber;

    #[table(name = "ZoneTable", index = 0)]
    #[derive(
        Debug,
        Clone,
        PartialEq,
        Eq,
        psio::PsszPack,
        psio::PsszUnpack,
        psio::PsszView,
        psio::ToPsszSchema,
        psio::JsonText,
        psio::Serde,
    )]
    pub struct Zone {
        pub owner: AccountNumber,
        pub zone: String,
        pub primary: Name,
        pub secondary: Name,
        pub mailbox: Name,
        pub ttl: u32,
        pub serial: u32,
    }
    impl Zone {
        #[primary_key]
        fn pk(&self) -> (AccountNumber, String) {
            (self.owner, self.zone.clone())
        }
    }

    #[table(name = "NamesTable", index = 1)]
    #[derive(
        Debug,
        Clone,
        PartialEq,
        Eq,
        psio::PsszPack,
        psio::PsszUnpack,
        psio::PsszView,
        psio::ToPsszSchema,
        psio::JsonText,
        psio::Serde,
    )]
    pub struct Names {
        pub owner: AccountNumber,
        pub zone: String,
        pub reversed: String,
        pub ttl: u32,
        pub values: Values,
    }
    impl Names {
        #[primary_key]
        fn pk(&self) -> (AccountNumber, String, String) {
            (self.owner, self.zone.clone(), self.reversed.clone())
        }
    }
}

#[psibase::service(name = "dns", tables = "tables", ui_events = "dns_core::DnsUi")]
pub mod service {
    use crate::tables::*;
    use dns_core::{reverse, valid_name, validate, DnsUi, Name, Values};
    use psibase::*;

    fn check(condition: bool, message: &str) {
        if !condition {
            abort_message(message)
        }
    }

    fn current(owner: AccountNumber, zone: &str, expected: u32, ttl: u32) -> Option<Zone> {
        check(get_sender() == owner, "Only the zone owner can edit");
        check(valid_name(zone, false), "Invalid zone");
        check((30..=86400).contains(&ttl), "TTL outside 30 to 86400");
        let row = ZoneTable::new()
            .get_index_pk()
            .get(&(owner, zone.to_string()));
        check(
            row.as_ref().map(|z| z.serial).unwrap_or(0) == expected && expected < u32::MAX,
            "Stale zone serial",
        );
        row
    }
    #[action]
    fn configure(
        owner: AccountNumber,
        zone: Name,
        expected: u32,
        primary: Name,
        secondary: Name,
        mailbox: Name,
        ttl: u32,
    ) {
        current(owner, &zone.0, expected, ttl);
        check(
            primary != secondary
                && [&primary, &secondary, &mailbox]
                    .iter()
                    .all(|n| valid_name(&n.0, false)),
            "Invalid NS or SOA",
        );
        let serial = expected + 1;
        ZoneTable::new()
            .put(&Zone {
                owner,
                zone: zone.0.clone(),
                primary: primary.clone(),
                secondary: secondary.clone(),
                mailbox: mailbox.clone(),
                ttl,
                serial,
            })
            .unwrap();
        DnsUi::Configure {
            owner,
            zone,
            serial,
            primary,
            secondary,
            mailbox,
            ttl,
        }
        .emit_public();
    }
    #[action]
    fn set(owner: AccountNumber, zone: Name, expected: u32, label: Name, ttl: u32, values: Values) {
        let mut row = current(owner, &zone.0, expected, ttl)
            .unwrap_or_else(|| abort_message("Zone not configured"));
        check(validate(&label.0, &values.0), "Invalid record set");
        let names = NamesTable::new();
        if values.0.is_empty() {
            let previous = names
                .get_index_pk()
                .get(&(owner, zone.0.clone(), reverse(&label.0)))
                .unwrap_or_else(|| abort_message("No records here"));
            names.remove(&previous);
        } else {
            names
                .put(&Names {
                    owner,
                    zone: zone.0.clone(),
                    reversed: reverse(&label.0),
                    ttl,
                    values: values.clone(),
                })
                .unwrap();
        }
        row.serial += 1;
        ZoneTable::new().put(&row).unwrap();
        DnsUi::Change {
            owner,
            zone,
            serial: row.serial,
            label,
            ttl,
            values,
        }
        .emit_public();
    }
}
