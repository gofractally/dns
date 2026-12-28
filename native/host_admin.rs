//! Trusted node-side renderer. Installed components provide labels and typed
//! settings callbacks only. No application HTML or script runs as x-admin.
use crate::{
    message::{Request, Response},
    node::Executor,
};
use std::{
    collections::BTreeMap,
    sync::{
        mpsc::{sync_channel, SyncSender},
        Arc, Mutex,
    },
};

#[derive(Clone, Copy)]
pub struct View {
    pub title: &'static str,
    pub summary: &'static str,
    pub endpoint_label: &'static str,
    pub entries_label: &'static str,
    pub example: &'static str,
    pub help: &'static str,
}

pub struct Change {
    pub enabled: bool,
    pub revision: u64,
    pub entries: String,
}
pub struct State {
    pub enabled: bool,
    pub revision: u64,
    pub entries: String,
    pub endpoint: String,
}
pub type Callback = Box<dyn Fn(Option<Change>) -> Result<State, String> + Send + Sync>;
struct Task {
    input: Option<Change>,
    executor: Arc<dyn Executor>,
    id: u64,
}
struct Component {
    view: View,
    tx: SyncSender<Task>,
}
static COMPONENTS: Mutex<BTreeMap<&'static str, Component>> = Mutex::new(BTreeMap::new());

pub fn register(name: &'static str, view: View, callback: Callback) -> Result<(), String> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err("Invalid host component".into());
    }
    let mut components = COMPONENTS.lock().map_err(|_| "Host registry unavailable")?;
    if components.contains_key(name) {
        return Err("Duplicate host component".into());
    }
    let (tx, rx) = sync_channel::<Task>(8);
    // Never wait for socket binding or config persistence on the chain thread.
    std::thread::Builder::new()
        .name(format!("settings-{name}"))
        .spawn(move || {
            while let Ok(Task {
                input,
                executor,
                id,
            }) = rx.recv()
            {
                let saved = input.is_some();
                let answer = callback(input).map(|state| page(name, view, state, saved));
                executor.post(Box::new(move |node| node.finish_deferred(id, answer)));
            }
        })
        .map_err(|e| e.to_string())?;
    components.insert(name, Component { view, tx });
    Ok(())
}
fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn page(name: &str, view: View, state: State, saved: bool) -> Vec<u8> {
    let (status, checked, color) = if state.enabled {
        ("Enabled", "checked", "on")
    } else {
        ("Disabled", "", "off")
    };
    let feedback = if saved { "Settings saved. " } else { "" };
    let mut out = String::from(include_str!("admin.html"));
    use std::fmt::Write;
    write!(out, r#"<main><nav><a href="/native/admin/apps/">Host components</a> / {name}</nav>
<h1>{title}</h1><p>{summary}</p>
<section><header><div><small>{endpoint_label}</small><code>{endpoint}</code></div>
<strong class="{color}">{status}</strong></header>
<form method="post" action="/native/admin/apps/{name}" autocomplete="off">
<input type="hidden" name="revision" value="{revision}">
<label class="toggle"><input type="checkbox" name="enabled" {checked}> Enable on this node</label>
<label for="entries">{label}</label><p id="help">{help}</p>
<textarea name="entries" id="entries" rows="6" aria-describedby="help" spellcheck="false"
 autocorrect="off" autocapitalize="off" placeholder="{example}">{entries}</textarea>
<footer><span role="status">{feedback}Revision {revision}</span><button type="submit">Save settings</button></footer>
</form></section><p>Settings stay on this node. Each replica needs its own approval.</p></main></body></html>"#,
      title=escape(view.title), summary=escape(view.summary), endpoint_label=escape(view.endpoint_label),
      endpoint=escape(&state.endpoint), revision=state.revision,label=escape(view.entries_label),
      help=escape(view.help),example=escape(view.example), entries=escape(&state.entries)).unwrap();
    out.into_bytes()
}
fn index() -> Result<Vec<u8>, String> {
    let mut out = String::from(include_str!("admin.html"));
    out.push_str(
        r#"<main><nav><a href="/">Node administration</a></nav><h1>Host components</h1>
<p>Manage the services this operator has made available on this node.</p>"#,
    );
    let components = COMPONENTS.lock().map_err(|_| "Host registry unavailable")?;
    if components.is_empty() {
        out.push_str("<section>No components configured.</section>");
    }
    for (name, component) in components.iter() {
        out.push_str(&format!(
            r#"<section><a href="/native/admin/apps/{name}">{}</a><p>{}</p></section>"#,
            escape(component.view.title),
            escape(component.view.summary)
        ));
    }
    out.push_str("</main></body></html>");
    Ok(out.into_bytes())
}

// Only a native, same-origin HTML form is accepted at this boundary.
fn form(body: &[u8]) -> Option<Change> {
    if body.len() > 65536 {
        return None;
    }
    let mut entries = None;
    let mut revision = None;
    let mut enabled = false;
    for pair in std::str::from_utf8(body).ok()?.split('&') {
        let (key, raw) = pair.split_once('=')?;
        match key {
            "revision" if revision.is_none() && raw.bytes().all(|b| b.is_ascii_digit()) => {
                revision = Some(raw.parse().ok()?)
            }
            "enabled" if !enabled && raw == "on" => enabled = true,
            "entries" if entries.is_none() => {
                let mut bytes = Vec::new();
                let mut it = raw.bytes();
                while let Some(b) = it.next() {
                    let val = match b {
                        b'+' => b' ',
                        b'%' => {
                            let hi = (it.next()? as char).to_digit(16)?;
                            let lo = (it.next()? as char).to_digit(16)?;
                            (hi * 16 + lo) as u8
                        }
                        other => other,
                    };
                    if val.is_ascii_control() && !matches!(val, b'\r' | b'\n') {
                        return None;
                    }
                    bytes.push(val);
                }
                entries = Some(String::from_utf8(bytes).ok()?.replace("\r\n", "\n"));
            }
            _ => return None,
        }
    }
    Some(Change {
        enabled,
        revision: revision?,
        entries: entries?,
    })
}

pub(crate) fn validate(
    req: &Request,
    host: &str,
    secure: bool,
    path: &[u8],
) -> Result<Option<Change>, (u16, &'static str)> {
    if !host.starts_with("x-admin.") || !req.target.starts_with(b"/native/admin/apps/") {
        return Err((404, "Unknown admin page"));
    }
    if req.method == "GET" {
        return Ok(None);
    }
    if req.method != "POST" || path.is_empty() {
        return Err((405, "Unsupported method"));
    }
    let scheme = if secure { "https" } else { "http" };
    if req
        .headers
        .0
        .iter()
        .filter(|h| h.name.eq_ignore_ascii_case("origin"))
        .count()
        != 1
        || req.headers.text("origin") != format!("{scheme}://{host}")
        || !matches!(req.headers.text("sec-fetch-site"), "" | "same-origin")
    {
        return Err((403, "Save from this node's admin page"));
    }
    if req.headers.text("content-type") != "application/x-www-form-urlencoded" {
        return Err((415, "Expected an admin form"));
    }
    form(&req.body)
        .map(Some)
        .ok_or((400, "Invalid settings form"))
}
pub(crate) fn submit(
    name: &[u8],
    input: Option<Change>,
    executor: Arc<dyn Executor>,
    id: u64,
) -> Result<(), String> {
    let name = std::str::from_utf8(name).map_err(|_| "Invalid component")?;
    let tx = COMPONENTS
        .lock()
        .map_err(|_| "Host registry unavailable")?
        .get(name)
        .ok_or("Component unavailable on this node")?
        .tx
        .clone();
    tx.try_send(Task {
        input,
        executor,
        id,
    })
    .map_err(|_| "Host settings busy. Reload and try again.".into())
}
pub(crate) fn answer(
    builder: &crate::handle_request::HttpReplyBuilder,
    result: Result<Vec<u8>, String>,
) -> Response {
    let mut response = match result {
        Ok(body) => builder.ok(body, "text/html; charset=utf-8"),
        Err(message) => {
            let body = format!(
                r#"{}<main><h1>Check your settings</h1><p>{}</p><a href="/native/admin/apps/">Review host settings</a></main></body></html>"#,
                include_str!("admin.html"),
                escape(&message)
            );
            let mut error = builder.ok(body.into_bytes(), "text/html; charset=utf-8");
            error.status = 400;
            error
        }
    };
    response.headers.set("Cache-Control", "no-store");
    response.headers.set("Referrer-Policy", "same-origin");
    response.headers.set("X-Frame-Options", "DENY");
    response.headers.set("Content-Security-Policy","default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'");
    response
}
pub(crate) fn list(builder: &crate::handle_request::HttpReplyBuilder) -> Response {
    answer(builder, index())
}
