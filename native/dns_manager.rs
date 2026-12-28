//! An operator fixes the endpoint at launch. x-admin can only change the zones or switch it on or off.
use super::*;
use psinode_http::host_admin::{self, Change, State, View};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc as reply;

const MAX_ROUTES: usize = 128;
const MAX_BYTES: usize = 32 * 1024;
const CORRUPT: &str = "Invalid saved DNS settings";
const BUSY: &str = "DNS controls are unavailable or busy. Refresh and try again.";
const SAVE_ERROR: &str = "Unable to store the DNS settings. Check the node's data directory.";
const BIND_ERROR: &str = "Unable to bind UDP and TCP. Check the endpoint and port permissions.";

#[derive(Clone, psio::PsszPack, psio::PsszUnpack)]
struct Route {
    zone: BoundedString<120>,
    owner: BoundedString<18>,
}

#[derive(Clone, psio::PsszPack, psio::PsszUnpack)]
struct Settings {
    endpoint: BoundedString<96>,
    revision: u64,
    enabled: bool,
    routes: BoundedList<Route, MAX_ROUTES>,
}

impl Settings {
    fn empty(address: SocketAddr) -> Self {
        Self {
            endpoint: BoundedString(address.to_string()),
            revision: 0,
            enabled: false,
            routes: BoundedList::new(),
        }
    }

    fn status(&self) -> State {
        State {
            endpoint: self.endpoint.0.clone(),
            revision: self.revision,
            enabled: self.enabled,
            entries: self
                .routes
                .0
                .iter()
                .map(|r| format!("{}={}", r.zone.0, r.owner.0))
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }

    fn zones(&self) -> Result<Zones, String> {
        if self.enabled && self.routes.is_empty() {
            return Err("Add at least one zone before enabling DNS.".into());
        }
        let mut zones = Zones::new();
        for item in &self.routes.0 {
            add_route(&mut zones, item.zone.as_str(), item.owner.as_str())?;
        }
        Ok(zones)
    }

    fn update(&self, change: Change) -> Result<(Self, Zones), String> {
        if change.revision != self.revision {
            return Err("DNS settings changed. Refresh before saving.".into());
        }
        if change.entries.len() > MAX_BYTES {
            return Err("DNS settings are too large.".into());
        }
        let mut routes = Vec::new();
        for entry in change
            .entries
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
        {
            if routes.len() == MAX_ROUTES {
                return Err(format!("Enter no more than {MAX_ROUTES} zones."));
            }
            let (zone, owner) = entry.split_once('=').ok_or(INVALID_ROUTE)?;
            routes.push(Route {
                zone: BoundedString(zone.trim().to_owned()),
                owner: BoundedString(owner.trim().to_owned()),
            });
        }
        let settings = Self {
            endpoint: self.endpoint.clone(),
            revision: self
                .revision
                .checked_add(1)
                .ok_or("DNS revision limit reached.")?,
            enabled: change.enabled,
            routes: BoundedList(routes),
        };
        let zones = settings.zones()?;
        Ok((settings, zones))
    }

    fn load(path: &Path, address: SocketAddr) -> Result<Self, String> {
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::empty(address)),
            Ok(info) if info.is_file() && info.len() <= MAX_BYTES as u64 => {}
            _ => return Err(CORRUPT.into()),
        }
        let mut bytes = Vec::new();
        fs::File::open(path)
            .map_err(|_| CORRUPT)?
            .take((MAX_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|_| CORRUPT)?;
        if bytes.len() > MAX_BYTES {
            return Err(CORRUPT.into());
        }
        let mut settings: Self = psio::from_pssz(&bytes).map_err(|_| CORRUPT)?;
        if settings.revision == 0 || settings.endpoint.as_str().parse::<SocketAddr>().is_err() {
            return Err(CORRUPT.into());
        }
        settings.zones().map_err(|_| CORRUPT)?;
        // A persisted approval for loopback must never turn a different listener on.
        if settings.endpoint.as_str() != address.to_string() {
            settings.endpoint = BoundedString(address.to_string());
            settings.enabled = false;
        }
        Ok(settings)
    }

    fn store(&self, path: &Path) -> io::Result<()> {
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let temp = path.with_extension(format!("{}.{}.pending", std::process::id(), self.revision));
        let mut file = options.open(&temp)?;
        let result = (|| {
            file.write_all(&psio::to_pssz(self))?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        } else if let Some(dir) = path.parent() {
            #[cfg(unix)]
            if fs::File::open(dir).and_then(|f| f.sync_all()).is_err() {
                log::warn!(target:"psinode", "x-dns settings replaced but directory sync failed");
            }
        }
        result
    }
}

struct Request {
    change: Option<Change>,
    respond: reply::SyncSender<Result<State, String>>,
}

struct Manager {
    address: SocketAddr,
    path: PathBuf,
    commands: mpsc::Receiver<Request>,
}

pub(super) fn register(
    subsystems: &mut Vec<Box<dyn Subsystem>>,
    address: SocketAddr,
    root: &Path,
) -> Result<(), String> {
    let (send, commands) = mpsc::channel(2);
    let view = View {
        title: "Authoritative DNS",
        summary: "Answer DNS queries for approved zones on this node.",
        endpoint_label: "UDP and TCP",
        entries_label: "Approved zones",
        example: "example.com=alice\nteam.example.com=bob",
        help: "Enter one zone=account per line. The most specific zone wins. Verify control before adding a zone.",
    };
    host_admin::register(
        "x-dns",
        view,
        Box::new(move |change| {
            let (respond, result) = reply::sync_channel(1);
            send.try_send(Request { change, respond })
                .map_err(|_| BUSY)?;
            result
                .recv_timeout(Duration::from_secs(5))
                .map_err(|_| BUSY)?
        }),
    )?;
    subsystems.push(Box::new(Manager {
        address,
        path: root.join("x-dns.pssz"),
        commands,
    }));
    Ok(())
}

struct Live {
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

impl Live {
    fn listen(handler: &Handler, sockets: (TcpListener, Arc<UdpSocket>)) -> Self {
        let (stop, shutdown) = oneshot::channel();
        let task = tokio::spawn(handler.clone().serve(sockets.0, sockets.1, shutdown));
        Self { stop, task }
    }

    async fn close(self) {
        let _ = self.stop.send(());
        let _ = self.task.await;
    }
}

struct Controls {
    settings: Settings,
    handler: Handler,
    zones: watch::Sender<Arc<Zones>>,
    live: Option<Live>,
}

impl Controls {
    fn open(
        settings: Settings,
        address: SocketAddr,
        requests: mpsc::Sender<Work>,
    ) -> Result<Self, String> {
        let (zones, rx) = watch::channel(Arc::new(settings.zones()?));
        let handler = Handler {
            zones: rx,
            requests,
        };
        let live = if settings.enabled {
            Some(Live::listen(
                &handler,
                bind(address).map_err(|_| BIND_ERROR)?,
            ))
        } else {
            None
        };
        Ok(Self {
            settings,
            handler,
            zones,
            live,
        })
    }

    async fn change(
        &mut self,
        change: Change,
        address: SocketAddr,
        path: &Path,
    ) -> Result<(), String> {
        let (next, zones) = self.settings.update(change)?;
        // Reserve both sockets before touching the old policy. A failed save drops the reservation.
        let pending = if next.enabled && self.live.is_none() {
            Some(bind(address).map_err(|_| BIND_ERROR)?)
        } else {
            None
        };
        let save_path = path.to_owned();
        let saved = next.clone();
        tokio::task::spawn_blocking(move || saved.store(&save_path))
            .await
            .map_err(|_| SAVE_ERROR)?
            .map_err(|_| SAVE_ERROR)?;
        self.zones.send_replace(Arc::new(zones));
        if let Some(sockets) = pending {
            self.live = Some(Live::listen(&self.handler, sockets));
        } else if !next.enabled {
            if let Some(live) = self.live.take() {
                live.close().await;
            }
        }
        self.settings = next;
        Ok(())
    }
}

impl Manager {
    async fn manage(mut self, mut controls: Controls, mut stop: oneshot::Receiver<()>) {
        loop {
            let request = tokio::select! {
                biased;
                _ = &mut stop => break,
                Some(request) = self.commands.recv() => request,
            };
            let result = match request.change {
                None => Ok(()),
                Some(change) => controls.change(change, self.address, &self.path).await,
            };
            let _ = request
                .respond
                .send(result.map(|()| controls.settings.status()));
        }
        self.commands.close();
        if let Some(live) = controls.live.take() {
            live.close().await;
        }
    }
}

impl Subsystem for Manager {
    fn name(&self) -> &'static str {
        "x-dns"
    }

    fn start(self: Box<Self>, node: NodeHandle) -> Result<Box<dyn Running>, String> {
        let settings = Settings::load(&self.path, self.address)?;
        let (requests, rx) = mpsc::channel(IN_FLIGHT);
        let controls = Controls::open(settings, self.address, requests)?;
        Ok(run_with_worker(node, rx, move |stop| {
            self.manage(controls, stop)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(revision: u64, enabled: bool, entries: &str) -> Change {
        Change {
            enabled,
            revision,
            entries: entries.to_owned(),
        }
    }

    #[test]
    fn route_limits_and_canonical_entries() {
        let initial = Settings::empty("127.0.0.1:8053".parse().unwrap());
        assert!(!initial.enabled);
        assert!(initial.update(change(0, false, "")).is_ok());
        for bad in [
            "",
            "x.test=alice\nx.test=bob",
            "x.test=alice+1",
            "x.test=alice--test",
            "x..test=alice",
            "x.test=alice,y.test=bob",
            "bad.test=alice=foo",
        ] {
            assert!(initial.update(change(0, true, bad)).is_err(), "{bad}");
        }
        let (saved, zones) = initial
            .update(change(
                0,
                true,
                "  example.test = alice  \r\n\n team.example.test=bob\n",
            ))
            .unwrap();
        assert_eq!(
            saved.status().entries,
            "example.test=alice\nteam.example.test=bob"
        );
        assert_eq!(zones.len(), 2);
        assert_eq!(saved.revision, 1);
        assert!(saved.update(change(0, false, "")).is_err());
        let mut entries = (0..128)
            .map(|n| format!("{n}.test=alice"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(initial.update(change(0, true, &entries)).is_ok());
        entries.push_str("\ntoo-many.test=alice");
        assert!(initial.update(change(0, false, &entries)).is_err());
    }

    #[test]
    fn restart_only_restores_approval_for_same_endpoint() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x-dns.pssz");
        let addr = "127.0.0.1:1053".parse().unwrap();
        let initial = Settings::load(&path, addr).unwrap();
        assert_eq!(initial.revision, 0);
        let (saved, _) = initial
            .update(change(0, true, "example.test=alice"))
            .unwrap();
        saved.store(&path).unwrap();
        let restored = Settings::load(&path, addr).unwrap();
        assert!(restored.enabled);
        let moved = Settings::load(&path, "127.0.0.1:1054".parse().unwrap()).unwrap();
        assert!(!moved.enabled);
        assert_eq!(moved.status().entries, restored.status().entries);
        let (disabled, _) = restored.update(change(1, false, "")).unwrap();
        disabled.store(&path).unwrap();
        assert!(!Settings::load(&path, addr).unwrap().enabled);
        fs::write(&path, b"invalid").unwrap();
        assert!(Settings::load(&path, addr).is_err());
    }

    #[tokio::test]
    async fn failed_bind_or_save_keeps_live_and_saved_revision() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x-dns.pssz");
        let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = taken.local_addr().unwrap();
        let initial = Settings::empty(addr);
        let (send, _rx) = mpsc::channel(1);
        let mut controls = Controls::open(initial, addr, send).unwrap();
        let enable = || change(0, true, "example.test=alice");
        assert_eq!(
            controls.change(enable(), addr, &path).await.unwrap_err(),
            BIND_ERROR
        );
        assert!(!path.exists());
        drop(taken);
        controls.change(enable(), addr, &path).await.unwrap();
        assert_eq!(controls.settings.revision, 1);
        let failed_path = dir.path().join("missing").join("settings");
        assert_eq!(
            controls
                .change(change(1, false, ""), addr, &failed_path)
                .await
                .unwrap_err(),
            SAVE_ERROR
        );
        assert!(controls.settings.enabled);
        assert_eq!(Settings::load(&path, addr).unwrap().revision, 1);
        assert!(controls
            .change(change(0, false, ""), addr, &path)
            .await
            .is_err());
        controls
            .change(change(1, false, ""), addr, &path)
            .await
            .unwrap();
        assert!(bind(addr).is_ok());
    }

    #[tokio::test]
    async fn held_connection_observes_edits_and_disable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x-dns.pssz");
        let addr = TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap()
            .local_addr()
            .unwrap();
        let (send, mut requests) = mpsc::channel(1);
        let mut controls = Controls::open(Settings::empty(addr), addr, send).unwrap();
        let question = b"\x01\x02\x01\0\0\x01\0\0\0\0\0\0\x07example\x04test\0\0\x01\0\x01";
        timeout(Duration::from_secs(5), async {
            controls
                .change(change(0, true, "example.test=alice"), addr, &path)
                .await
                .unwrap();
            let mut stream = TcpStream::connect(addr).await.unwrap();
            let mut buf = [0u8; MAX];
            for (revision, owner) in [(1, "alice"), (2, "bob")] {
                stream.write_u16(question.len() as u16).await.unwrap();
                stream.write_all(question).await.unwrap();
                let work = requests.recv().await.unwrap();
                let (who, _, _, _): (
                    AccountNumber,
                    BoundedString<120>,
                    bool,
                    BoundedList<u8, MAX>,
                ) = psio::from_pssz(&work.args).unwrap();
                assert_eq!(who, AccountNumber::from_exact(owner).unwrap());
                let next = if revision == 1 {
                    "example.test=bob"
                } else {
                    "other.test=bob"
                };
                controls
                    .change(change(revision, true, next), addr, &path)
                    .await
                    .unwrap();
                let mut answer = question.to_vec();
                answer[2] |= 128;
                work.reply.send(answer).unwrap();
                let len = stream.read_u16().await.unwrap() as usize;
                stream.read_exact(&mut buf[..len]).await.unwrap();
                assert_eq!(buf[3], 2, "never return an answer from the previous policy");
            }
            stream.write_u16(question.len() as u16).await.unwrap();
            stream.write_all(question).await.unwrap();
            let len = stream.read_u16().await.unwrap() as usize;
            stream.read_exact(&mut buf[..len]).await.unwrap();
            assert_eq!(buf[3], 5, "the removed zone must now be refused");
            controls
                .change(change(3, false, ""), addr, &path)
                .await
                .unwrap();
            assert_eq!(stream.read(&mut buf).await.unwrap(), 0);
            assert!(TcpStream::connect(addr).await.is_err());
            assert!(UdpSocket::bind(addr).await.is_ok());
        })
        .await
        .unwrap();
    }
}
