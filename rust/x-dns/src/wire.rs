use dns::tables::{Names, Zone};
use dns_core::Record;

fn push(out: &mut Vec<u8>, n: u16) {
    out.extend_from_slice(&n.to_be_bytes())
}
fn name(out: &mut Vec<u8>, domain: &str) {
    for part in domain.split('.') {
        out.push(part.len() as u8);
        out.extend_from_slice(part.as_bytes())
    }
    out.push(0);
}
fn word(buf: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        buf.get(offset..offset + 2)?.try_into().ok()?,
    ))
}
pub fn error(raw: &[u8], code: u8) -> Vec<u8> {
    let mut out = vec![0u8; 12];
    if raw.len() >= 2 {
        out[..2].copy_from_slice(&raw[..2])
    }
    out[2] = 0x80 | (raw.get(2).copied().unwrap_or(0) & 1);
    out[3] = code;
    out
}

pub struct Query<'a> {
    question: &'a [u8],
    domain: String,
    qtype: u16,
    class: u16,
    edns: Option<usize>,
}

impl<'a> Query<'a> {
    pub fn read(raw: &'a [u8]) -> Option<Self> {
        if raw.len() < 17
            || word(raw, 2)? & 0xf840 != 0
            || word(raw, 4)? != 1
            || word(raw, 6)? != 0
            || word(raw, 8)? != 0
            || word(raw, 10)? > 1
        {
            return None;
        }
        let mut domain = String::new();
        let mut at = 12;
        loop {
            let n = *raw.get(at)? as usize;
            at += 1;
            if n == 0 {
                break;
            }
            if n > 63 || at + n - 12 >= 255 {
                return None;
            }
            let part = raw.get(at..at + n)?;
            if !part
                .iter()
                .all(|c| c.is_ascii_alphanumeric() || matches!(*c, b'_' | b'-'))
            {
                return None;
            }
            if !domain.is_empty() {
                domain.push('.')
            }
            domain.push_str(std::str::from_utf8(part).ok()?);
            at += n;
        }
        domain.make_ascii_lowercase();
        let qtype = word(raw, at)?;
        let class = word(raw, at + 2)?;
        at += 4;
        let question = &raw[..at];
        let edns = if word(raw, 10)? == 1 {
            if *raw.get(at)? != 0 || word(raw, at + 1)? != 41 || *raw.get(at + 6)? != 0 {
                return None;
            }
            let size = (word(raw, at + 3)? as usize).clamp(512, 1232);
            let end = at + 11 + word(raw, at + 9)? as usize;
            at += 11;
            while at < end {
                at += 4 + word(raw, at + 2)? as usize
            }
            if at != end {
                return None;
            }
            Some(size)
        } else {
            None
        };
        if at != raw.len() {
            return None;
        }
        Some(Self {
            question,
            domain,
            qtype,
            class,
            edns,
        })
    }

    pub fn permitted(&self, zone: &str) -> bool {
        self.class == 1
            && !matches!(self.qtype, 0 | 41 | 249..=255)
            && (self.domain == zone
                || self
                    .domain
                    .strip_suffix(zone)
                    .is_some_and(|prefix| prefix.ends_with('.')))
    }
    pub fn relative(&self, zone: &str) -> &str {
        self.domain
            .strip_suffix(zone)
            .unwrap_or("")
            .trim_end_matches('.')
    }

    pub fn answer(
        &self,
        zone: &Zone,
        data: Option<&Names>,
        descendant: bool,
        tcp: bool,
    ) -> Vec<u8> {
        let mut out = self.question.to_vec();
        out[2] = 0x84 | (out[2] & 1);
        out[3] = 0;
        let apex = self.domain == zone.zone;
        let mut answers = 0u16;
        if apex && self.qtype == 2 {
            for server in [&zone.primary, &zone.secondary] {
                rr(&mut out, 2, zone.ttl, None, |b| name(b, &server.0));
                answers += 1;
            }
        } else if apex && self.qtype == 6 {
            soa(&mut out, zone, false);
            answers = 1;
        } else if let Some(names) = data {
            for value in &names.values.0 {
                let kind = match value {
                    Record::A(_) => 1,
                    Record::Aaaa(_) => 28,
                    Record::Mx(_) => 15,
                    Record::Txt(_) => 16,
                    Record::Cname(_) => 5,
                    Record::Srv(_) => 33,
                    Record::Caa(_) => 257,
                };
                if kind != self.qtype && kind != 5 {
                    continue;
                }
                rr(&mut out, kind, names.ttl, None, |b| match value {
                    Record::A(ip) => b.extend_from_slice(&ip.to_be_bytes()),
                    Record::Aaaa(ip) => {
                        for v in ip {
                            push(b, *v)
                        }
                    }
                    Record::Cname(target) => name(b, &target.0),
                    Record::Mx((pref, target)) => {
                        push(b, *pref);
                        name(b, &target.0)
                    }
                    Record::Txt(text) => {
                        b.push(text.0.len() as u8);
                        b.extend_from_slice(text.0.as_bytes())
                    }
                    Record::Srv((p, w, port, target)) => {
                        push(b, *p);
                        push(b, *w);
                        push(b, *port);
                        name(b, &target.0)
                    }
                    Record::Caa((flags, tag, value)) => {
                        b.push(*flags);
                        b.push(tag.0.len() as u8);
                        b.extend_from_slice(tag.0.as_bytes());
                        b.extend_from_slice(value.0.as_bytes())
                    }
                });
                answers += 1;
            }
        }
        out[6..8].copy_from_slice(&answers.to_be_bytes());
        if answers == 0 {
            if !apex && data.is_none() && !descendant {
                out[3] = 3
            }
            out[9] = 1;
            soa(&mut out, zone, true);
        }
        if !tcp && out.len() + if self.edns.is_some() { 11 } else { 0 } > self.edns.unwrap_or(512) {
            out.truncate(self.question.len());
            out[2] |= 2;
            out[6..10].fill(0);
        }
        if self.edns.is_some() {
            out.extend_from_slice(&[0, 0, 41, 4, 208, 0, 0, 0, 0, 0, 0])
        }
        out
    }
}

fn rr(
    out: &mut Vec<u8>,
    kind: u16,
    ttl: u32,
    owner: Option<&str>,
    write: impl FnOnce(&mut Vec<u8>),
) {
    if let Some(domain) = owner {
        name(out, domain)
    } else {
        push(out, 0xc00c)
    }
    push(out, kind);
    push(out, 1);
    out.extend_from_slice(&ttl.to_be_bytes());
    let len = out.len();
    push(out, 0);
    write(out);
    let used = (out.len() - len - 2) as u16;
    out[len..len + 2].copy_from_slice(&used.to_be_bytes());
}

fn soa(out: &mut Vec<u8>, zone: &Zone, negative: bool) {
    let minttl = zone.ttl.min(300);
    rr(
        out,
        6,
        if negative { minttl } else { zone.ttl },
        negative.then_some(zone.zone.as_str()),
        |b| {
            name(b, &zone.primary.0);
            name(b, &zone.mailbox.0);
            for v in [zone.serial, 3600, 600, 604800, minttl] {
                b.extend_from_slice(&v.to_be_bytes())
            }
        },
    )
}
