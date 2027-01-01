use dns_core::{Name, Record, Values};
use psibase::{AccountName, AccountNumber};
use psibase_client_plugin::{self as pcp, envelope, host, method, Error, MethodNumber, Result};
use psio::pssz::{BoundedList, BoundedString};
use psio::to_pssz;
mod api {
    use psibase_client_plugin::interface;
    interface! {
        pub trait Api = "dns" {
            fn login(user:String,service:String,chain:String);
            fn lookup(query:Vec<u8>) -> Vec<u8>;
            fn configure(zone:String, expected:u32, primary:String,secondary:String,mailbox:String,ttl:u32) -> String;
            fn set(zone:String,expected:u32,label:String,ttl:u32,kinds:Vec<String>,values:Vec<String>) -> String;
        }
    }
}
fn own() -> Result<AccountNumber> {
    if host::origin() != host::service() || !envelope::is_view(&host::sender()) {
        return Err(Error::new("Only the DNS view can edit records"));
    }
    Ok(host::user()
        .parse::<AccountName>()
        .map_err(|_| Error::new("Sign in through Home first"))?
        .number())
}
async fn transact(method: MethodNumber, data: Vec<u8>) -> Result<String> {
    let mut tx = host::transaction();
    tx.add(method, data);
    Ok(tx
        .submit()
        .await?
        .id
        .map(psio::to_hex_lower)
        .unwrap_or_default())
}
fn invalid() -> Error {
    Error::new("Check this record’s type and value")
}
fn field<T: std::str::FromStr>(value: &str) -> Result<T> {
    value.parse().map_err(|_| invalid())
}
fn name(value: String) -> Result<Name> {
    if value.len() > 120 {
        return Err(invalid());
    }
    Ok(BoundedString(value))
}
fn entry(kind: String, value: String) -> Result<Record> {
    if value.len() > 255 {
        return Err(invalid());
    }
    let parts = value.split_ascii_whitespace().collect::<Vec<_>>();
    match kind.as_str() {
        "A" => Ok(Record::A(field::<std::net::Ipv4Addr>(&value)?.into())),
        "AAAA" => Ok(Record::Aaaa(
            field::<std::net::Ipv6Addr>(&value)?.segments(),
        )),
        "TXT" => Ok(Record::Txt(BoundedString(value))),
        "CNAME" => Ok(Record::Cname(name(value)?)),
        "MX" if parts.len() == 2 => Ok(Record::Mx((field(parts[0])?, name(parts[1].to_owned())?))),
        "SRV" if parts.len() == 4 => Ok(Record::Srv((
            field(parts[0])?,
            field(parts[1])?,
            field(parts[2])?,
            name(parts[3].to_owned())?,
        ))),
        "CAA" => {
            let mut fields = value.splitn(3, ' ');
            let flags = field(fields.next().ok_or_else(invalid)?)?;
            let tag = fields.next().ok_or_else(invalid)?;
            let rest = fields.next().ok_or_else(invalid)?;
            if tag.len() > 15 || rest.len() > 192 {
                return Err(invalid());
            }
            Ok(Record::Caa((
                flags,
                BoundedString(tag.into()),
                BoundedString(rest.into()),
            )))
        }
        _ => Err(invalid()),
    }
}
struct Client;
impl api::ApiHandler for Client {
    async fn login(&self, _user: String, _service: String, _chain: String) -> Result<()> {
        if host::sender() != envelope::HOST {
            return Err(Error::new("Only Home can change accounts"));
        }
        Ok(())
    }
    async fn lookup(&self, query: Vec<u8>) -> Result<Vec<u8>> {
        own()?;
        if query.len() > 4096 {
            return Err(Error::new("Query too large"));
        }
        host::query_as(host::PQL, query).await
    }
    async fn configure(
        &self,
        zone: String,
        expected: u32,
        primary: String,
        secondary: String,
        mailbox: String,
        ttl: u32,
    ) -> Result<String> {
        let owner = own()?;
        transact(
            method!("configure"),
            to_pssz(&(
                owner,
                name(zone)?,
                expected,
                name(primary)?,
                name(secondary)?,
                name(mailbox)?,
                ttl,
            )),
        )
        .await
    }
    async fn set(
        &self,
        zone: String,
        expected: u32,
        label: String,
        ttl: u32,
        kinds: Vec<String>,
        values: Vec<String>,
    ) -> Result<String> {
        let owner = own()?;
        if values.len() != kinds.len() || values.len() > 4 {
            return Err(invalid());
        }
        let records: Values = BoundedList(
            kinds
                .into_iter()
                .zip(values)
                .map(|(k, v)| entry(k, v))
                .collect::<Result<Vec<_>>>()?,
        );
        transact(
            method!("set"),
            to_pssz(&(owner, name(zone)?, expected, name(label)?, ttl, records)),
        )
        .await
    }
}
pcp::export! {
    contract: 6, interfaces:[api::api::Tag],tables:[],
    dispatch: |m: pcp::Incoming| async move {api::api_dispatch(&Client,&m.method,&m.body).await},
}
