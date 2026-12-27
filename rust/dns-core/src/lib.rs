use psibase::AccountNumber;
use psio::pssz::{BoundedList, BoundedString};

pub type Name = BoundedString<120>;
pub type Values = BoundedList<Record, 4>;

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
pub enum Record {
    A(u32),
    Aaaa([u16; 8]),
    Cname(Name),
    Mx((u16, Name)),
    Txt(BoundedString<255>),
    Srv((u16, u16, u16, Name)),
    Caa((u8, BoundedString<15>, BoundedString<192>)),
}

pub fn valid_name(value: &str, owner: bool) -> bool {
    value.len() <= 120
        && value.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.bytes().all(|c| {
                    c.is_ascii_lowercase()
                        || c.is_ascii_digit()
                        || c == b'-'
                        || (owner && c == b'_')
                })
        })
}
pub fn reverse(label: &str) -> String {
    if label.is_empty() {
        return String::new();
    }
    label.split('.').rev().collect::<Vec<_>>().join(".")
}
pub fn validate(label: &str, values: &[Record]) -> bool {
    if !label.is_empty() && !valid_name(label, true) {
        return false;
    }
    if values.len() > 4 {
        return false;
    }
    for (index, record) in values.iter().enumerate() {
        if values[..index].contains(record) {
            return false;
        }
        let ok = match record {
            Record::A(_) | Record::Aaaa(_) => true,
            Record::Cname(target) => {
                !label.is_empty() && values.len() == 1 && valid_name(&target.0, false)
            }
            Record::Mx((_, name)) | Record::Srv((_, _, _, name)) => valid_name(&name.0, false),
            Record::Txt(text) => text.0.len() <= 255,
            Record::Caa((_, tag, value)) => {
                !tag.0.is_empty()
                    && tag.0.bytes().all(|c| c.is_ascii_alphanumeric())
                    && value.0.len() <= 192
            }
        };
        if !ok {
            return false;
        }
    }
    true
}

#[psibase::ui_events]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DnsUi {
    #[bit(0)]
    Configure {
        owner: AccountNumber,
        zone: Name,
        serial: u32,
        primary: Name,
        secondary: Name,
        mailbox: Name,
        ttl: u32,
    },
    #[bit(1)]
    Change {
        owner: AccountNumber,
        zone: Name,
        serial: u32,
        label: Name,
        ttl: u32,
        values: Values,
    },
}
