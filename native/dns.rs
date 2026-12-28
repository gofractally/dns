//! Native sockets for the operator-installed x-dns service.
#[path = "dns_manager.rs"]
mod manager;

use psibase::{AccountName, AccountNumber, Action, CodeRow, DbId, MethodNumber, SignedTransaction};
use psinode::run::{NodeHandle, Running, Subsystem};
use psinode_native::{
    block_context::BlockContext, db_mode::DbMode, execution_context::IS_LOCAL,
    system_context::SystemContext, transaction_context::TransactionContext, vm_engine::WasmCache,
    watchdog::WatchdogManager,
};
use psio::pssz::{BoundedList, BoundedString};
use std::{
    collections::BTreeMap, future::Future, io, net::SocketAddr, pin::Pin, rc::Rc, sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream, UdpSocket},
    sync::{mpsc, oneshot, watch, Semaphore},
    task::{JoinHandle, JoinSet},
    time::timeout,
};

const MAX: usize = 4096;
const IN_FLIGHT: usize = 48;
const IO_LIMIT: Duration = Duration::from_secs(10);
const QUERY_LIMIT: Duration = Duration::from_millis(2500);
type Zones = BTreeMap<String, AccountNumber>;

struct Dns {
    address: SocketAddr,
    zones: Zones,
}

impl Dns {
    fn parse(address: &str, spec: &str, test_mode: bool) -> Result<Self, String> {
        let address = Self::address(address, test_mode)?;
        let mut zones = Zones::new();
        for entry in spec.split(',') {
            let (zone, account) = entry.split_once('=').ok_or(INVALID_ROUTE)?;
            add_route(&mut zones, zone, account)?;
        }
        Ok(Self { address, zones })
    }

    fn address(address: &str, test_mode: bool) -> Result<SocketAddr, String> {
        let invalid = "DNS requires an explicit unicast IP address and port";
        let address: SocketAddr = address.parse().map_err(|_| invalid)?;
        let ip = address.ip().to_canonical();
        if address.port() == 0
            || ip.is_unspecified()
            || ip.is_multicast()
            || matches!(ip, std::net::IpAddr::V4(ip) if ip.is_broadcast())
        {
            return Err(invalid.into());
        }
        if test_mode && !address.ip().is_loopback() {
            return Err("--insecure-test-mode requires a loopback DNS listener".into());
        }
        Ok(address)
    }
}

const INVALID_ROUTE: &str = "Use distinct zone=account entries with a valid domain and account";

fn add_route(zones: &mut Zones, zone: &str, account: &str) -> Result<(), String> {
    let invalid = INVALID_ROUTE;
    if zone.len() > 120
        || !zone.split('.').all(|part| {
            (1..=63).contains(&part.len())
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(host_byte)
        })
        || !account
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_lowercase)
        || account.len() > 18
        || !account.bytes().all(host_byte)
    {
        return Err(invalid.into());
    }
    let owner: AccountName = account.parse().map_err(|_| invalid)?;
    if owner.primary_name() != account || zones.insert(zone.to_owned(), owner.number()).is_some() {
        return Err(invalid.into());
    }
    Ok(())
}

fn host_byte(c: u8) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'
}

pub fn register(
    subsystems: &mut Vec<Box<dyn Subsystem>>,
    packages: bool,
    test_mode: bool,
    root: &std::path::Path,
) -> Result<(), String> {
    let listen = std::env::var_os("PSINODE_DNS_LISTEN");
    let zones = std::env::var_os("PSINODE_DNS_ZONES");
    if let Some(admin) = std::env::var_os("PSINODE_DNS_ADMIN") {
        if listen.is_some() || zones.is_some() {
            return Err(
                "Use either PSINODE_DNS_ADMIN or PSINODE_DNS_LISTEN with PSINODE_DNS_ZONES".into(),
            );
        }
        if !packages {
            return Err("DNS needs node-local packages including x-dns".into());
        }
        let address = Dns::address(
            admin.to_str().ok_or("DNS settings must be UTF-8")?,
            test_mode,
        )?;
        return manager::register(subsystems, address, root);
    }
    match (listen.as_deref(), zones.as_deref()) {
        (None, None) => Ok(()),
        (Some(addr), Some(spec)) if packages => {
            let invalid = "DNS settings must be UTF-8";
            let dns = Dns::parse(
                addr.to_str().ok_or(invalid)?,
                spec.to_str().ok_or(invalid)?,
                test_mode,
            )?;
            subsystems.push(Box::new(dns));
            Ok(())
        }
        (Some(_), Some(_)) => Err("DNS needs node-local packages including x-dns".into()),
        _ => Err("Set both PSINODE_DNS_LISTEN and PSINODE_DNS_ZONES to enable DNS".into()),
    }
}

fn route(packet: &[u8], zones: &Zones) -> Result<(AccountNumber, String), u8> {
    if packet.get(4..6) != Some(&[0, 1]) {
        return Err(1);
    }
    let mut pos = 12;
    let mut name = String::new();
    loop {
        let n = *packet.get(pos).ok_or(1)? as usize;
        pos += 1;
        if n == 0 {
            break;
        }
        if n > 63 || pos + n - 12 >= 255 {
            return Err(1);
        }
        let part = packet.get(pos..pos + n).ok_or(1)?;
        if !name.is_empty() {
            name.push('.');
        }
        for &b in part {
            if !b.is_ascii_alphanumeric() && !matches!(b, b'-' | b'_') {
                return Err(1);
            }
            name.push(b.to_ascii_lowercase() as char);
        }
        pos += n;
    }
    if packet.len() < pos + 4 {
        return Err(1);
    }
    let mut suffix = name.as_str();
    loop {
        if let Some(&owner) = zones.get(suffix) {
            return Ok((owner, suffix.to_owned()));
        }
        suffix = suffix.split_once('.').ok_or(5)?.1;
    }
}

struct Work {
    args: Vec<u8>,
    reply: oneshot::Sender<Vec<u8>>,
}

fn dispatch(system: &Rc<SystemContext>, args: Vec<u8>) -> Result<Vec<u8>, String> {
    let db = &system.shared_database;
    let service = psibase::account!("x-dns");
    let writer = db.create_writer();
    let bc = BlockContext::new(system, db.get_head(), writer.clone(), true)
        .map_err(|e| e.to_string())?;
    bc.start(None, AccountNumber::default(), 0, 0)
        .map_err(|e| e.to_string())?;
    let mode = DbMode {
        sockets: false,
        ..DbMode::rpc()
    };
    let tc = TransactionContext::new(&bc, Rc::new(SignedTransaction::default()), mode);
    tc.set_watchdog(Duration::from_secs(1));
    let _session = bc.db.start_write(writer).map_err(|e| e.to_string())?;
    // RPC also searches consensus code. Only an operator-installed local service may handle DNS.
    let code = bc
        .db
        .kv_get::<CodeRow, _>(DbId::NativeSubjective, &psibase::code_key(service))
        .map_err(|e| e.to_string())?;
    if !code.is_some_and(|row| row.codeHash != [0; 32]) {
        return Err("x-dns is not installed locally".into());
    }
    let action = Action {
        sender: AccountNumber::default(),
        service,
        method: MethodNumber::from_name("answer"),
        rawData: args,
    };
    tc.exec_non_trx_action(0, action)
        .map_err(|e| e.to_string())?;
    // Recheck the resolved instance in case the operator removed the service during dispatch.
    let resolved = tc
        .get_execution_context(service)
        .map_err(|e| e.to_string())?;
    if resolved.code.flags & IS_LOCAL == 0 {
        return Err("refusing a non-local x-dns response".into());
    }
    let trace = tc.take_trace();
    let result = trace
        .action_traces
        .first()
        .ok_or("x-dns returned no trace")?;
    if result.raw_retval.len() > MAX + 8 {
        return Err("excessive x-dns result".into());
    }
    psio::from_pssz(&result.raw_retval).map_err(|e| e.to_string())
}

fn worker(node: NodeHandle, mut requests: mpsc::Receiver<Work>) -> Result<(), String> {
    let shared = node
        .blocking_call(|node| node.chain.system_context().shared_database.share())
        .ok_or("node is stopping")?;
    let db = shared.attach().map_err(|e| e.to_string())?;
    let cache = WasmCache::new(8, None).map_err(|e| e.to_string())?;
    // No external effects, file handles or secret access from a DNS request.
    db.set_run_guard(Some(Rc::new(|| false)));
    let system = Rc::new(SystemContext::new(db, cache));
    system.files.take();
    system.vault.take();
    *system.watchdog_manager.borrow_mut() = Some(Arc::new(WatchdogManager::new()));
    let mut failed = false;
    while let Some(work) = requests.blocking_recv() {
        if work.reply.is_closed() || system.vault_gate.closed() {
            continue;
        }
        system.shared_database.begin_run();
        match dispatch(&system, work.args) {
            Ok(packet) => {
                failed = false;
                let _ = work.reply.send(packet);
            }
            Err(error) => {
                if !failed {
                    log::warn!(target: "psinode", "x-dns: {error}");
                }
                failed = true;
            }
        }
        system.shared_database.release_published();
    }
    Ok(())
}

#[derive(Clone)]
struct Handler {
    zones: watch::Receiver<Arc<Zones>>,
    requests: mpsc::Sender<Work>,
}

impl Handler {
    async fn answer(&self, packet: Vec<u8>, tcp: bool) -> Option<Vec<u8>> {
        if !(12..=MAX).contains(&packet.len()) || packet[2] & 128 != 0 {
            return None;
        }
        let id = [packet[0], packet[1]];
        let flags = 128 | (packet[2] & 1);
        let failure = |code| Some(vec![id[0], id[1], flags, code, 0, 0, 0, 0, 0, 0, 0, 0]);
        let zones = self.zones.borrow().clone();
        let (owner, zone) = match route(&packet, &zones) {
            Ok(route) => route,
            Err(code) => return failure(code),
        };
        let args = psio::to_pssz(&(
            owner,
            BoundedString::<120>(zone),
            tcp,
            BoundedList::<u8, MAX>(packet),
        ));
        let (reply, rx) = oneshot::channel();
        if self.requests.try_send(Work { args, reply }).is_err() {
            return failure(2);
        }
        match timeout(QUERY_LIMIT, rx).await {
            Ok(Ok(result))
                if (12..=if tcp { MAX } else { 1232 }).contains(&result.len())
                    && result[2] & 128 != 0
                    && result[..2] == id
                    && Arc::ptr_eq(&zones, &self.zones.borrow()) =>
            {
                Some(result)
            }
            _ => failure(2),
        }
    }

    async fn connection(self, mut stream: TcpStream) -> io::Result<()> {
        loop {
            let packet = timeout(IO_LIMIT, async {
                let n = stream.read_u16().await? as usize;
                if !(12..=MAX).contains(&n) {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                let mut packet = vec![0; n];
                stream.read_exact(&mut packet).await?;
                Ok::<_, io::Error>(packet)
            })
            .await??;
            let Some(answer) = self.answer(packet, true).await else {
                return Ok(());
            };
            timeout(IO_LIMIT, async {
                stream.write_u16(answer.len() as u16).await?;
                stream.write_all(&answer).await
            })
            .await??;
        }
    }

    async fn serve(self, tcp: TcpListener, udp: Arc<UdpSocket>, mut stop: oneshot::Receiver<()>) {
        let udp_slots = Arc::new(Semaphore::new(IN_FLIGHT));
        let tcp_slots = Arc::new(Semaphore::new(32));
        let mut tasks = JoinSet::new();
        let mut buf = [0; MAX + 1];
        loop {
            while tasks.try_join_next().is_some() {}
            tokio::select! {
                _ = &mut stop => { tasks.shutdown().await; break; }
                _ = tasks.join_next(), if !tasks.is_empty() => {}
                result = udp.recv_from(&mut buf) => {
                    let Ok((n, peer)) = result else { continue; };
                    let Ok(permit) = udp_slots.clone().try_acquire_owned() else { continue; };
                    let handler = self.clone();
                    let udp = udp.clone();
                    let packet = buf[..n].to_vec();
                    tasks.spawn(async move {
                        let _permit = permit;
                        if let Some(answer) = handler.answer(packet, false).await {
                            let _ = timeout(QUERY_LIMIT, udp.send_to(&answer, peer)).await;
                        }
                    });
                }
                result = tcp.accept() => {
                    let Ok((stream, _)) = result else {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        continue;
                    };
                    let Ok(permit) = tcp_slots.clone().try_acquire_owned() else { continue; };
                    let handler = self.clone();
                    tasks.spawn(async move {
                        let _permit = permit;
                        let _ = handler.connection(stream).await;
                    });
                }
            }
        }
    }
}

fn bind(addr: SocketAddr) -> io::Result<(TcpListener, Arc<UdpSocket>)> {
    let tcp = std::net::TcpListener::bind(addr)?;
    tcp.set_nonblocking(true)?;
    let udp = std::net::UdpSocket::bind(tcp.local_addr()?)?;
    udp.set_nonblocking(true)?;
    Ok((
        TcpListener::from_std(tcp)?,
        Arc::new(UdpSocket::from_std(udp)?),
    ))
}

impl Subsystem for Dns {
    fn name(&self) -> &'static str {
        "x-dns"
    }

    fn start(self: Box<Self>, node: NodeHandle) -> Result<Box<dyn Running>, String> {
        let (tcp, udp) =
            bind(self.address).map_err(|e| format!("x-dns bind {}: {e}", self.address))?;
        log::info!(target: "psinode", "x-dns UDP and TCP on {}", self.address);
        let zones = watch::channel(Arc::new(self.zones)).1;
        let (requests, rx) = mpsc::channel(IN_FLIGHT);
        Ok(run_with_worker(node, rx, move |stop| {
            Handler { zones, requests }.serve(tcp, udp, stop)
        }))
    }
}

fn run_with_worker<F: Future<Output = ()> + Send + 'static>(
    node: NodeHandle,
    rx: mpsc::Receiver<Work>,
    serve: impl FnOnce(oneshot::Receiver<()>) -> F,
) -> Box<dyn Running> {
    let worker = tokio::task::spawn_blocking(move || {
        if let Err(error) = worker(node, rx) {
            log::error!(target: "psinode", "x-dns worker stopped: {error}");
        }
    });
    let (stop, shutdown) = oneshot::channel();
    let listener = tokio::spawn(serve(shutdown));
    Box::new(Active {
        listener,
        worker,
        stop: Some(stop),
    })
}

struct Active {
    listener: JoinHandle<()>,
    worker: JoinHandle<()>,
    stop: Option<oneshot::Sender<()>>,
}

impl Drop for Active {
    fn drop(&mut self) {
        self.listener.abort();
    }
}

impl Running for Active {
    fn stop(mut self: Box<Self>) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        Box::pin(async move {
            let _ = (&mut self.listener).await;
            let _ = (&mut self.worker).await;
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SPEC: &str = "example.test=alice,team.example.test=bob";
    const ADDR: &str = "127.0.0.1:8053";

    fn question(name: &str) -> Vec<u8> {
        let mut raw = vec![1, 2, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        for label in name.split('.') {
            raw.push(label.len() as u8);
            raw.extend_from_slice(label.as_bytes());
        }
        raw.extend_from_slice(&[0, 0, 1, 0, 1]);
        raw
    }

    fn fixture() -> (Handler, mpsc::Receiver<Work>) {
        let zones = watch::channel(Arc::new(Dns::parse(ADDR, SPEC, true).unwrap().zones)).1;
        let (requests, rx) = mpsc::channel(1);
        (Handler { zones, requests }, rx)
    }

    #[test]
    fn explicit_host_and_distinct_zones_required() {
        for bad in [
            "",
            "a",
            "a=",
            "=alice",
            "-a=alice",
            "a-=alice",
            "a.b.=alice",
            "a..b=alice",
            "a=Alice",
            "a=alice+1",
            "a=alice,",
            "a=alice,a=bob",
            "a=alice=bob",
            "a=7",
            "a=abcdefghijklmnopqrs",
            "Example.test=alice",
            "*.test=alice",
            &format!("{}.test=alice", "a".repeat(64)),
            &format!("{}.{}=alice", "a".repeat(61), "a".repeat(60)),
        ] {
            assert!(Dns::parse(ADDR, bad, true).is_err(), "{bad}");
        }
        for bad in [
            "localhost:53",
            "127.0.0.1:0",
            "0.0.0.0:53",
            "[::]:53",
            "224.0.0.1:53",
            "255.255.255.255:53",
        ] {
            assert!(Dns::parse(bad, SPEC, false).is_err(), "{bad}");
        }
        assert!(Dns::parse("[::1]:53", "xn--bcher-kva.test=alice", true).is_ok());
    }

    #[test]
    fn insecure_node_requires_loopback() {
        for addr in ["192.0.2.1:53", "[2001:db8::1]:53"] {
            assert!(Dns::parse(addr, SPEC, true).is_err());
            assert!(Dns::parse(addr, SPEC, false).is_ok());
        }
        assert!(Dns::parse("[::ffff:0.0.0.0]:53", SPEC, false).is_err());
    }

    #[test]
    fn longest_suffix_at_label_boundaries() {
        let zones = Dns::parse(ADDR, SPEC, true).unwrap().zones;
        assert_eq!(
            route(&question("TeAm.EXAMPLE.TEST"), &zones).unwrap(),
            (psibase::account!("bob"), "team.example.test".into())
        );
        assert_eq!(
            route(&question("_srv.team.EXAMPLE.test"), &zones)
                .unwrap()
                .0,
            psibase::account!("bob")
        );
        assert_eq!(
            route(&question("ateam.example.test"), &zones).unwrap().0,
            psibase::account!("alice")
        );
        assert_eq!(route(&question("notexample.test"), &zones), Err(5));
        let mut invalid = question("example.test");
        for n in 0..invalid.len() {
            assert_eq!(route(&invalid[..n], &zones), Err(1));
        }
        invalid[12] = 0xc0;
        assert_eq!(route(&invalid, &zones), Err(1));
        assert_eq!(
            route(&question(&format!("{}.test", "a".repeat(64))), &zones),
            Err(1)
        );
    }

    #[tokio::test]
    async fn bad_requests_never_reach_worker() {
        let (handler, mut rx) = fixture();
        let mut raw = question("example.test");
        raw[2] |= 128;
        assert!(handler.answer(raw.clone(), false).await.is_none());
        raw[2] = 1;
        raw[5] = 2;
        let error = handler.answer(raw, false).await.unwrap();
        assert_eq!(error, [1, 2, 129, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            handler
                .answer(question("elsewhere.test"), true)
                .await
                .unwrap()[3],
            5
        );
        assert!(handler.answer(vec![0; MAX + 1], false).await.is_none());
        assert!(handler.answer(vec![0; 11], true).await.is_none());
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn failed_or_invalid_wasm_answers_fail_closed() {
        let (handler, mut rx) = fixture();
        let q = question("example.test");
        for mut answer in [vec![], q.clone(), vec![2; 12], vec![1; 1233]] {
            if answer.len() > 100 {
                answer[..3].copy_from_slice(&[1, 2, 128]);
            }
            let (result, ()) = tokio::join!(handler.answer(q.clone(), false), async {
                assert!(rx.recv().await.unwrap().reply.send(answer).is_ok());
            });
            assert_eq!(result.unwrap()[3], 2);
        }
        drop(rx);
        assert_eq!(handler.answer(q, true).await.unwrap()[3], 2);
    }

    #[tokio::test]
    async fn udp_bind_failure_releases_tcp() {
        let taken = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = taken.local_addr().unwrap();
        assert!(bind(addr).is_err());
        let _released = std::net::TcpListener::bind(addr).unwrap();
    }

    #[tokio::test]
    async fn datagrams_and_pipelined_tcp_use_same_typed_action() {
        let (handler, mut rx) = fixture();
        let (tcp, udp) = bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let addr = tcp.local_addr().unwrap();
        assert_eq!(addr, udp.local_addr().unwrap());
        let (stop, shutdown) = oneshot::channel();
        let server = tokio::spawn(handler.serve(tcp, udp, shutdown));
        let question = question("team.example.test");
        let mut reply = question.clone();
        reply[2] |= 128;
        let respond = async {
            for expected_tcp in [false, true, true] {
                let work = rx.recv().await.unwrap();
                let (who, zone, tcp, packet): (
                    AccountNumber,
                    BoundedString<120>,
                    bool,
                    BoundedList<u8, MAX>,
                ) = psio::from_pssz(&work.args).unwrap();
                assert_eq!(who, psibase::account!("bob"));
                assert_eq!(zone.0, "team.example.test");
                assert_eq!(tcp, expected_tcp);
                assert_eq!(packet.0, question);
                work.reply.send(reply.clone()).unwrap();
            }
        };
        let client = async {
            let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            udp.send_to(&question, addr).await.unwrap();
            let mut buf = [0u8; MAX];
            let (n, from) = udp.recv_from(&mut buf).await.unwrap();
            assert_eq!(from, addr);
            assert_eq!(&buf[..n], reply);
            let mut tcp = TcpStream::connect(addr).await.unwrap();
            for _ in 0..2 {
                tcp.write_u16(question.len() as u16).await.unwrap();
                tcp.write_all(&question[..2]).await.unwrap();
                tcp.write_all(&question[2..]).await.unwrap();
            }
            for _ in 0..2 {
                let n = tcp.read_u16().await.unwrap() as usize;
                tcp.read_exact(&mut buf[..n]).await.unwrap();
                assert_eq!(&buf[..n], reply);
            }
            tcp.write_u16(4097).await.unwrap();
            assert_eq!(tcp.read(&mut buf).await.unwrap(), 0);
        };
        timeout(QUERY_LIMIT, async { tokio::join!(respond, client) })
            .await
            .unwrap();
        stop.send(()).unwrap();
        timeout(QUERY_LIMIT, server).await.unwrap().unwrap();
        assert!(rx.recv().await.is_none());
    }
}
