//! Single-stack transparent TUN router combining:
//! - Direct L3 NAT forwarding into `AwgTunnel` (zero double TCP termination, zero extra stack)
//! - Direct DNS:53 interception via `doh`/`AiSwitcher`/`upstream_dns` + `ReverseDnsCache`
//! - `xray-smoltcp 0.14.4` (Reno + IW10 + ABC + NewReno/SACK loss recovery) for `direct`/`dpi`/`ext_socks`

use crate::awg::AwgTunnel;
use crate::doh::{extract_ipv4_answers, min_ttl, parse_question, rcode, servfail};
use crate::net::{connect_tcp_protected, connect_udp_protected, ProtectFn};
use crate::netstack_helpers::{
    is_voice_handshake, sniff_host, FlowLogger, ReverseDnsCache, Traffic, TrafficCounter,
    DECOY_QUIC, DECOY_REPEATS,
};
use crate::probe::dial_socks5;
use crate::router::{Action, FlowCaps, Policy};
use smoltcp::iface::{Config as IfaceConfig, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::{tcp, udp};
use smoltcp::time::Instant as SmolInstant;
use smoltcp::wire::{
    HardwareAddress, IpAddress, IpCidr, IpEndpoint, Ipv4Address, Ipv4Packet,
    Ipv6Address, Ipv6Packet, TcpPacket, UdpPacket,
};
use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const TCP_BUF: usize = 64 * 1024;
const UDP_BUF: usize = 16 * 1024;
const UDP_META: usize = 16;

pub type AppResolverFn = Arc<dyn Fn(i32, &str, u16, &str, u16) -> String + Send + Sync>;
pub type PolicyFn = Arc<dyn Fn() -> Policy + Send + Sync>;
pub type CapsFn = Arc<dyn Fn() -> FlowCaps + Send + Sync>;
pub type AwgFn = Arc<dyn Fn() -> Option<Arc<AwgTunnel>> + Send + Sync>;
pub type DpiAddrFn = Arc<dyn Fn() -> String + Send + Sync>;
pub type ExtSocksFn = Arc<dyn Fn() -> (String, String) + Send + Sync>;
pub type DnsResolveFn = Arc<dyn Fn(&[u8], bool, bool) -> Result<Vec<u8>, String> + Send + Sync>;

pub struct NetstackConfig {
    pub tun_fd: i32,
    pub mtu: usize,
    pub upstream_dns: String,
    pub protect: Option<ProtectFn>,
    pub app_resolver: Option<AppResolverFn>,
    pub policy: PolicyFn,
    pub caps: CapsFn,
    pub awg: AwgFn,
    pub dpi_addr: DpiAddrFn,
    pub ext_socks: ExtSocksFn,
    pub resolve_dns: DnsResolveFn,
    pub logger: Arc<FlowLogger>,
    pub dns_cache: Arc<ReverseDnsCache>,
    pub traffic: Arc<Traffic>,
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
struct NatKey {
    proto: u8,
    remote_ip: IpAddr,
    remote_port: u16,
    local_port: u16,
}

struct NatEntry {
    tun_src_ip: IpAddr,
    counter: Arc<TrafficCounter>,
    last_seen: Instant,
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
struct FlowKey {
    src: IpEndpoint,
    dst: IpEndpoint,
}

struct TunWriter {
    fd: i32,
    mu: Mutex<()>,
}

impl TunWriter {
    fn write_pkt(&self, pkt: &[u8]) {
        if pkt.is_empty() || self.fd < 0 {
            return;
        }
        let _g = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            let _ = libc::write(self.fd, pkt.as_ptr() as *const libc::c_void, pkt.len());
        }
    }
}

struct MemDev {
    mtu: usize,
    rx: VecDeque<Vec<u8>>,
    tx: VecDeque<Vec<u8>>,
}

struct MemRx(Vec<u8>);
impl RxToken for MemRx {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

struct MemTx<'a>(&'a mut VecDeque<Vec<u8>>);
impl<'a> TxToken for MemTx<'a> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut buf = vec![0u8; len];
        let r = f(&mut buf);
        self.0.push_back(buf);
        r
    }
}

impl Device for MemDev {
    type RxToken<'a> = MemRx where Self: 'a;
    type TxToken<'a> = MemTx<'a> where Self: 'a;

    fn receive(&mut self, _ts: SmolInstant) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        let pkt = self.rx.pop_front()?;
        Some((MemRx(pkt), MemTx(&mut self.tx)))
    }
    fn transmit(&mut self, _ts: SmolInstant) -> Option<Self::TxToken<'_>> {
        Some(MemTx(&mut self.tx))
    }
    fn capabilities(&self) -> DeviceCapabilities {
        let mut c = DeviceCapabilities::default();
        c.medium = Medium::Ip;
        c.max_transmission_unit = self.mtu;
        c
    }
}

struct SharedRouter {
    cfg: NetstackConfig,
    tun_writer: Arc<TunWriter>,
    nat: Mutex<HashMap<NatKey, NatEntry>>,
    pending_udp: Mutex<HashMap<u16, mpsc::SyncSender<Vec<u8>>>>,
    next_ephemeral: AtomicU16,
    running: AtomicBool,
}

impl SharedRouter {
    fn resolve_app(&self, proto: i32, src_ip: IpAddr, src_port: u16, dst_ip: IpAddr, dst_port: u16) -> String {
        let Some(ref r) = self.cfg.app_resolver else {
            return String::new();
        };
        r(proto, &src_ip.to_string(), src_port, &dst_ip.to_string(), dst_port)
    }

    fn handle_awg_inbound(&self, mut pkt: Vec<u8>) {
        if !self.running.load(Ordering::Acquire) {
            return;
        }
        let Some((proto, src_ip, src_port, _dst_ip, dst_port)) = parse_l3_l4(&pkt) else {
            return;
        };
        if proto == 17 {
            let waiter = self
                .pending_udp
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&dst_port)
                .cloned();
            if let Some(tx) = waiter {
                if let Some(payload) = extract_udp_payload(&pkt) {
                    let _ = tx.try_send(payload);
                    return;
                }
            }
        }
        let key = NatKey {
            proto,
            remote_ip: src_ip,
            remote_port: src_port,
            local_port: dst_port,
        };
        let target = {
            let mut nat = self.nat.lock().unwrap_or_else(|e| e.into_inner());
            nat.get_mut(&key).map(|e| {
                e.last_seen = Instant::now();
                (e.tun_src_ip, e.counter.clone())
            })
        };
        let Some((tun_dst_ip, counter)) = target else {
            return;
        };
        if rewrite_ip_addr(&mut pkt, false, tun_dst_ip) {
            counter.add_down(pkt.len());
            self.tun_writer.write_pkt(&pkt);
        }
    }

    fn forward_to_awg(
        &self,
        awg: &AwgTunnel,
        mut pkt: Vec<u8>,
        proto: u8,
        src_ip: IpAddr,
        src_port: u16,
        dst_ip: IpAddr,
        dst_port: u16,
        app: &str,
        domain: &str,
        reason: &str,
    ) -> bool {
        let new_src = match dst_ip {
            IpAddr::V4(_) => awg.local_ipv4().map(IpAddr::V4),
            IpAddr::V6(_) => awg.local_ipv6().map(IpAddr::V6),
        };
        let Some(awg_src) = new_src else {
            return false;
        };
        let key = NatKey {
            proto,
            remote_ip: dst_ip,
            remote_port: dst_port,
            local_port: src_port,
        };
        let (is_new, counter) = {
            let mut nat = self.nat.lock().unwrap_or_else(|e| e.into_inner());
            if nat.len() > 2048 {
                let now = Instant::now();
                nat.retain(|_, v| now.duration_since(v.last_seen) < Duration::from_secs(180));
            }
            if let Some(e) = nat.get_mut(&key) {
                e.last_seen = Instant::now();
                e.tun_src_ip = src_ip;
                (false, e.counter.clone())
            } else {
                let c = self.cfg.traffic.counter(app, "awg");
                nat.insert(
                    key,
                    NatEntry {
                        tun_src_ip: src_ip,
                        counter: c.clone(),
                        last_seen: Instant::now(),
                    },
                );
                (true, c)
            }
        };
        if !rewrite_ip_addr(&mut pkt, true, awg_src) {
            return false;
        }
        if awg.send_ip(&pkt).is_ok() {
            counter.add_up(pkt.len());
            if is_new {
                let pstr = if proto == 6 { "tcp" } else { "udp" };
                self.cfg.logger.add(
                    pstr,
                    app,
                    domain,
                    &format!("{dst_ip}:{dst_port}"),
                    "awg",
                    reason,
                );
            }
            true
        } else {
            false
        }
    }

    fn handle_dns_udp(
        self: &Arc<Self>,
        src_ip: IpAddr,
        src_port: u16,
        dst_ip: IpAddr,
        dst_port: u16,
        payload: Vec<u8>,
    ) {
        if payload.len() < 12 {
            return;
        }
        let app = self.resolve_app(17, src_ip, src_port, dst_ip, dst_port);
        let me = self.clone();
        thread::spawn(move || {
            let q = parse_question(&payload).ok();
            let domain = q.as_ref().map(|x| x.name.clone()).unwrap_or_default();
            let policy = (me.cfg.policy)();
            let is_ai = policy.is_ai_domain(&domain);
            let is_sc = policy.is_supercell_domain(&domain);

            let resp = if !is_ai && !is_sc {
                if let Some(cached) = me.cfg.dns_cache.get_response(&payload) {
                    cached
                } else {
                    match (me.cfg.resolve_dns)(&payload, false, false) {
                        Ok(r) if r.len() >= 12 => {
                            let ttl = min_ttl(&r).max(15);
                            me.cfg.dns_cache.put_response(&payload, &r, Duration::from_secs(ttl as u64));
                            r
                        }
                        _ => servfail(&payload).unwrap_or_default(),
                    }
                }
            } else {
                match (me.cfg.resolve_dns)(&payload, is_ai, is_sc) {
                    Ok(r) if r.len() >= 12 => {
                        if is_ai {
                            me.cfg.dns_cache.clear_ai_failed(&domain);
                        }
                        r
                    }
                    _ => {
                        if is_ai {
                            me.cfg.dns_cache.mark_ai_failed(&domain, Duration::from_secs(60));
                        } else if is_sc {
                            me.cfg.dns_cache.mark_supercell_failed(&domain, Duration::from_secs(60));
                        }
                        (me.cfg.resolve_dns)(&payload, false, false)
                            .ok()
                            .filter(|r| r.len() >= 12)
                            .or_else(|| servfail(&payload))
                            .unwrap_or_default()
                    }
                }
            };

            if resp.len() >= 12 && rcode(&resp) == 0 && !domain.is_empty() {
                let ttl = Duration::from_secs(min_ttl(&resp).max(60) as u64);
                for ip in extract_ipv4_answers(&resp) {
                    me.cfg.dns_cache.record_ip(IpAddr::V4(ip), &domain, ttl);
                }
            }
            if !resp.is_empty() {
                let route = if is_ai { "ai-dns" } else if is_sc { "sc-dns" } else { "doh" };
                me.cfg.logger.add("dns", &app, &domain, &format!("{dst_ip}:{dst_port}"), route, "dns");
                if let Some(pkt) = build_udp_packet(dst_ip, dst_port, src_ip, src_port, &resp) {
                    me.tun_writer.write_pkt(&pkt);
                }
            }
        });
    }
}

struct TcpBridgeState {
    handle: SocketHandle,
    dst: IpEndpoint,
    app: String,
    initial_action: Action,
    initial_reason: String,
    upstream_started: bool,
    sniff_buf: Vec<u8>,
    sniff_deadline: Instant,
    to_upstream: Option<mpsc::Sender<Vec<u8>>>,
    from_upstream: Option<mpsc::Receiver<Vec<u8>>>,
    pending_tx: Vec<u8>,
    pending_off: usize,
    upstream_eof: bool,
    counter: Arc<TrafficCounter>,
}

struct UdpBridgeState {
    handle: SocketHandle,
    src: IpEndpoint,
    to_upstream: mpsc::Sender<Vec<u8>>,
    from_upstream: mpsc::Receiver<Vec<u8>>,
    counter: Arc<TrafficCounter>,
    last_seen: Instant,
}

pub struct NetstackEngine {
    shared: Arc<SharedRouter>,
    tun_fd: i32,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl NetstackEngine {
    pub fn start(cfg: NetstackConfig) -> Result<Arc<Self>, String> {
        let fd = cfg.tun_fd;
        if fd < 0 {
            return Err("invalid TUN fd".into());
        }
        let mtu = if (576..=9000).contains(&cfg.mtu) { cfg.mtu } else { 1400 };
        let shared = Arc::new(SharedRouter {
            cfg,
            tun_writer: Arc::new(TunWriter { fd, mu: Mutex::new(()) }),
            nat: Mutex::new(HashMap::new()),
            pending_udp: Mutex::new(HashMap::new()),
            next_ephemeral: AtomicU16::new(49152),
            running: AtomicBool::new(true),
        });

        let (pkt_tx, pkt_rx) = mpsc::channel::<Vec<u8>>();

        // Reader thread: TUN fd -> classify DNS:53 / AWG L3 NAT / smoltcp stack
        let sh_r = shared.clone();
        let rx_thread = thread::spawn(move || {
            let mut buf = vec![0u8; mtu + 128];
            let mut backoff = Duration::from_millis(5);
            while sh_r.running.load(Ordering::Acquire) {
                let n = unsafe {
                    libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len())
                };
                if n < 0 {
                    if !sh_r.running.load(Ordering::Acquire) {
                        break;
                    }
                    thread::sleep(backoff);
                    backoff = (backoff * 2).min(Duration::from_millis(100));
                    continue;
                }
                if n == 0 {
                    continue;
                }
                backoff = Duration::from_millis(5);
                let pkt = buf[..n as usize].to_vec();
                let Some((proto, src_ip, src_port, dst_ip, dst_port)) = parse_l3_l4(&pkt) else {
                    continue;
                };
                // 1. Intercept DNS UDP port 53 directly
                if proto == 17 && dst_port == 53 {
                    if let Some(payload) = extract_udp_payload(&pkt) {
                        sh_r.handle_dns_udp(src_ip, src_port, dst_ip, dst_port, payload);
                        continue;
                    }
                }
                // 2. Drop DoT port 853 to synthetic gateway 10.0.0.1 so Android falls back to 53
                if proto == 6 && dst_port == 853 && dst_ip == IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)) {
                    continue;
                }
                // 3. Check if this flow routes straight into AWG (fast zero-extra-stack L3 NAT)
                let app = sh_r.resolve_app(proto as i32, src_ip, src_port, dst_ip, dst_port);
                let domain = sh_r.cfg.dns_cache.lookup_ip(dst_ip);
                let mut caps = (sh_r.cfg.caps)();
                if !domain.is_empty() {
                    if sh_r.cfg.dns_cache.is_ai_failed(&domain) {
                        caps.ai_dns_failed = true;
                    }
                    if sh_r.cfg.dns_cache.is_supercell_failed(&domain) {
                        caps.supercell_dns_failed = true;
                    }
                }
                let policy = (sh_r.cfg.policy)();
                let proto_s = if proto == 6 { "tcp" } else { "udp" };
                let dec = policy.decide_flow(&domain, &dst_ip.to_string(), dst_port, proto_s, &app, caps);

                if dec.action == Action::Block {
                    sh_r.cfg.logger.add(proto_s, &app, &domain, &format!("{dst_ip}:{dst_port}"), "block", &dec.reason);
                    continue;
                }
                if dec.action == Action::Awg {
                    if let Some(awg) = (sh_r.cfg.awg)() {
                        if sh_r.forward_to_awg(&awg, pkt.clone(), proto, src_ip, src_port, dst_ip, dst_port, &app, &domain, &dec.reason) {
                            continue;
                        }
                    }
                }
                // 4. Everything else (direct, dpi, ext_socks, or awg fallback) goes into xray-smoltcp
                let _ = pkt_tx.send(pkt);
            }
        });

        // smoltcp worker thread (owns Interface & SocketSet, zero locking on packet path)
        let sh_s = shared.clone();
        let stack_thread = thread::spawn(move || {
            run_smoltcp_loop(sh_s, mtu, pkt_rx);
        });

        Ok(Arc::new(Self {
            shared,
            tun_fd: fd,
            threads: Mutex::new(vec![rx_thread, stack_thread]),
        }))
    }

    pub fn on_awg_inbound(&self, pkt: Vec<u8>) {
        self.shared.handle_awg_inbound(pkt);
    }

    pub fn udp_exchange_awg(
        &self,
        awg: &AwgTunnel,
        dst: SocketAddr,
        payload: &[u8],
        timeout: Duration,
    ) -> Result<Vec<u8>, String> {
        let local_ip = match dst.ip() {
            IpAddr::V4(_) => awg.local_ipv4().map(IpAddr::V4),
            IpAddr::V6(_) => awg.local_ipv6().map(IpAddr::V6),
        }
        .ok_or_else(|| "AWG has no matching local IP".to_string())?;

        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(1);
        let port = {
            let mut map = self.shared.pending_udp.lock().unwrap_or_else(|e| e.into_inner());
            let mut chosen = 0u16;
            for _ in 0..256 {
                let raw = self.shared.next_ephemeral.fetch_add(1, Ordering::Relaxed);
                let p = 49152 + (raw % 11847);
                if !map.contains_key(&p) {
                    map.insert(p, tx);
                    chosen = p;
                    break;
                }
            }
            if chosen == 0 {
                return Err("no ephemeral UDP port for AWG DNS".into());
            }
            chosen
        };

        struct PortGuard<'a> {
            map: &'a Mutex<HashMap<u16, mpsc::SyncSender<Vec<u8>>>>,
            port: u16,
        }
        impl Drop for PortGuard<'_> {
            fn drop(&mut self) {
                self.map.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.port);
            }
        }
        let _guard = PortGuard { map: &self.shared.pending_udp, port };

        let pkt = build_udp_packet(local_ip, port, dst.ip(), dst.port(), payload)
            .ok_or_else(|| "failed to build AWG UDP packet".to_string())?;
        awg.send_ip(&pkt)?;
        rx.recv_timeout(timeout).map_err(|_| "AWG UDP timeout".into())
    }

    pub fn logger(&self) -> &Arc<FlowLogger> {
        &self.shared.cfg.logger
    }

    pub fn dns_cache(&self) -> &Arc<ReverseDnsCache> {
        &self.shared.cfg.dns_cache
    }

    pub fn traffic_json(&self) -> String {
        self.shared.cfg.traffic.json()
    }

    pub fn stop(&self) {
        if !self.shared.running.swap(false, Ordering::AcqRel) {
            return;
        }
        unsafe {
            libc::close(self.tun_fd);
        }
        let handles: Vec<_> = self
            .threads
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
            .collect();
        for h in handles {
            let _ = h.join();
        }
    }
}

impl Drop for NetstackEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

fn make_smoltcp_tcp(dst: IpEndpoint) -> tcp::Socket<'static> {
    let mut s = tcp::Socket::new(
        tcp::SocketBuffer::new(vec![0u8; TCP_BUF]),
        tcp::SocketBuffer::new(vec![0u8; TCP_BUF]),
    );
    s.set_congestion_control(tcp::CongestionControl::Reno);
    s.set_reno_initial_window(10);
    s.set_reno_appropriate_byte_counting(true);
    s.set_loss_recovery(true);
    s.set_ack_delay(None);
    s.set_nagle_enabled(false);
    let _ = s.listen(dst);
    s
}

fn make_smoltcp_udp(dst: IpEndpoint) -> udp::Socket<'static> {
    let mut s = udp::Socket::new(
        udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; UDP_META], vec![0u8; UDP_BUF]),
        udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; UDP_META], vec![0u8; UDP_BUF]),
    );
    let _ = s.bind(dst);
    s
}

fn run_smoltcp_loop(shared: Arc<SharedRouter>, mtu: usize, pkt_rx: mpsc::Receiver<Vec<u8>>) {
    let t0 = Instant::now();
    let mut dev = MemDev { mtu, rx: VecDeque::new(), tx: VecDeque::new() };
    let mut icfg = IfaceConfig::new(HardwareAddress::Ip);
    icfg.random_seed = 0xB1FA_5570;
    let mut iface = Interface::new(icfg, &mut dev, SmolInstant::from_millis(0));
    iface.update_ip_addrs(|a| {
        let _ = a.push(IpCidr::new(IpAddress::v4(10, 0, 0, 1), 24));
        let _ = a.push(IpCidr::new(IpAddress::Ipv6(Ipv6Address::new(0xfd00, 0, 0, 0, 0, 0, 0, 1)), 64));
    });
    let _ = iface.routes_mut().add_default_ipv4_route(Ipv4Address::new(10, 0, 0, 1));
    let _ = iface.routes_mut().add_default_ipv6_route(Ipv6Address::new(0xfd00, 0, 0, 0, 0, 0, 0, 1));
    iface.set_any_ip(true);

    let mut sockets = SocketSet::new(vec![]);
    let mut tcp_flows: HashMap<FlowKey, TcpBridgeState> = HashMap::new();
    let mut udp_flows: HashMap<FlowKey, UdpBridgeState> = HashMap::new();
    let mut tmp = vec![0u8; 32 * 1024];

    while shared.running.load(Ordering::Acquire) {
        let now_s = SmolInstant::from_micros(t0.elapsed().as_micros() as i64);

        // Drain incoming packets with short wait when idle so CPU stays low
        if let Ok(pkt) = pkt_rx.recv_timeout(Duration::from_millis(4)) {
            let mut batch = vec![pkt];
            while let Ok(p) = pkt_rx.try_recv() {
                batch.push(p);
                if batch.len() >= 128 {
                    break;
                }
            }
            for p in batch {
                if let Some((proto, src_ip, src_port, dst_ip, dst_port)) = parse_l3_l4(&p) {
                    let key = FlowKey {
                        src: IpEndpoint::new(to_smol_ip(src_ip), src_port),
                        dst: IpEndpoint::new(to_smol_ip(dst_ip), dst_port),
                    };
                    if proto == 6 {
                        if let Some(is_syn) = is_tcp_syn(&p) {
                            if is_syn && !tcp_flows.contains_key(&key) {
                                let app = shared.resolve_app(6, src_ip, src_port, dst_ip, dst_port);
                                let domain = shared.cfg.dns_cache.lookup_ip(dst_ip);
                                let caps = (shared.cfg.caps)();
                                let policy = (shared.cfg.policy)();
                                let dec = policy.decide_flow(&domain, &dst_ip.to_string(), dst_port, "tcp", &app, caps);
                                let handle = sockets.add(make_smoltcp_tcp(key.dst));
                                let route_label = dec.action.as_str().to_string();
                                let counter = shared.cfg.traffic.counter(&app, if route_label.is_empty() { "direct" } else { &route_label });
                                tcp_flows.insert(
                                    key,
                                    TcpBridgeState {
                                        handle,
                                        dst: key.dst,
                                        app,
                                        initial_action: dec.action,
                                        initial_reason: dec.reason,
                                        upstream_started: false,
                                        sniff_buf: Vec::new(),
                                        sniff_deadline: Instant::now() + Duration::from_millis(120),
                                        to_upstream: None,
                                        from_upstream: None,
                                        pending_tx: Vec::new(),
                                        pending_off: 0,
                                        upstream_eof: false,
                                        counter,
                                    },
                                );
                            }
                        }
                    } else if proto == 17 && !udp_flows.contains_key(&key) {
                        let app = shared.resolve_app(17, src_ip, src_port, dst_ip, dst_port);
                        let handle = sockets.add(make_smoltcp_udp(key.dst));
                        let (tx_out, rx_out) = mpsc::channel::<Vec<u8>>();
                        let (tx_in, rx_in) = mpsc::channel::<Vec<u8>>();
                        let counter = shared.cfg.traffic.counter(&app, "direct");
                        spawn_udp_upstream(
                            shared.clone(),
                            SocketAddr::new(dst_ip, dst_port),
                            app,
                            counter.clone(),
                            rx_out,
                            tx_in,
                        );
                        udp_flows.insert(
                            key,
                            UdpBridgeState {
                                handle,
                                src: key.src,
                                to_upstream: tx_out,
                                from_upstream: rx_in,
                                counter,
                                last_seen: Instant::now(),
                            },
                        );
                    }
                }
                dev.rx.push_back(p);
            }
        }

        iface.poll(now_s, &mut dev, &mut sockets);
        while let Some(out) = dev.tx.pop_front() {
            shared.tun_writer.write_pkt(&out);
        }

        // Pump TCP sockets
        let mut dead_tcp = Vec::new();
        for (&key, flow) in tcp_flows.iter_mut() {
            let sock = sockets.get_mut::<tcp::Socket>(flow.handle);
            while sock.can_recv() {
                match sock.recv_slice(&mut tmp) {
                    Ok(n) if n > 0 => {
                        flow.counter.add_up(n);
                        if !flow.upstream_started {
                            flow.sniff_buf.extend_from_slice(&tmp[..n]);
                            let sniffed = sniff_host(&flow.sniff_buf);
                            if !sniffed.is_empty() || flow.sniff_buf.len() >= 1024 || Instant::now() >= flow.sniff_deadline {
                                start_tcp_upstream(&shared, flow, sniffed);
                            }
                        } else if let Some(ref tx) = flow.to_upstream {
                            let _ = tx.send(tmp[..n].to_vec());
                        }
                    }
                    _ => break,
                }
            }
            if !flow.upstream_started && !flow.sniff_buf.is_empty() && Instant::now() >= flow.sniff_deadline {
                let sniffed = sniff_host(&flow.sniff_buf);
                start_tcp_upstream(&shared, flow, sniffed);
            } else if !flow.upstream_started && sock.state() == tcp::State::Established && Instant::now() >= flow.sniff_deadline {
                start_tcp_upstream(&shared, flow, String::new());
            }
            if let Some(ref rx) = flow.from_upstream {
                while sock.can_send() {
                    if flow.pending_off < flow.pending_tx.len() {
                        match sock.send_slice(&flow.pending_tx[flow.pending_off..]) {
                            Ok(n) if n > 0 => {
                                flow.pending_off += n;
                                flow.counter.add_down(n);
                                if flow.pending_off >= flow.pending_tx.len() {
                                    flow.pending_tx.clear();
                                    flow.pending_off = 0;
                                }
                            }
                            _ => break,
                        }
                        continue;
                    }
                    match rx.try_recv() {
                        Ok(data) if !data.is_empty() => {
                            match sock.send_slice(&data) {
                                Ok(n) => {
                                    flow.counter.add_down(n);
                                    if n < data.len() {
                                        flow.pending_tx = data;
                                        flow.pending_off = n;
                                        break;
                                    }
                                }
                                Err(_) => {
                                    flow.pending_tx = data;
                                    flow.pending_off = 0;
                                    break;
                                }
                            }
                        }
                        Ok(_) => {}
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            flow.upstream_eof = true;
                            sock.close();
                            break;
                        }
                    }
                }
            }
            if sock.state() == tcp::State::Closed {
                dead_tcp.push(key);
            }
        }
        for k in dead_tcp {
            if let Some(f) = tcp_flows.remove(&k) {
                sockets.remove(f.handle);
            }
        }

        // Pump UDP sockets
        let mut dead_udp = Vec::new();
        let now_i = Instant::now();
        for (&key, flow) in udp_flows.iter_mut() {
            let sock = sockets.get_mut::<udp::Socket>(flow.handle);
            while let Ok((data, _)) = sock.recv() {
                flow.last_seen = now_i;
                flow.counter.add_up(data.len());
                let _ = flow.to_upstream.send(data.to_vec());
            }
            while let Ok(reply) = flow.from_upstream.try_recv() {
                flow.last_seen = now_i;
                flow.counter.add_down(reply.len());
                let _ = sock.send_slice(&reply, flow.src);
            }
            if now_i.duration_since(flow.last_seen) > Duration::from_secs(60) {
                dead_udp.push(key);
            }
        }
        for k in dead_udp {
            if let Some(f) = udp_flows.remove(&k) {
                sockets.remove(f.handle);
            }
        }

        iface.poll(now_s, &mut dev, &mut sockets);
        while let Some(out) = dev.tx.pop_front() {
            shared.tun_writer.write_pkt(&out);
        }
    }
}

fn start_tcp_upstream(shared: &Arc<SharedRouter>, flow: &mut TcpBridgeState, sniffed: String) {
    flow.upstream_started = true;
    let dst_ip = from_smol_ip(flow.dst.addr);
    let dst_port = flow.dst.port;
    let domain = if !sniffed.is_empty() {
        sniffed
    } else {
        shared.cfg.dns_cache.lookup_ip(dst_ip)
    };
    let policy = (shared.cfg.policy)();
    let caps = (shared.cfg.caps)();
    let dec = if !domain.is_empty() {
        policy.decide_flow(&domain, &dst_ip.to_string(), dst_port, "tcp", &flow.app, caps)
    } else {
        crate::router::Decision {
            action: flow.initial_action.clone(),
            reason: flow.initial_reason.clone(),
            use_ai_dns: false,
        }
    };

    let (tx_out, rx_out) = mpsc::channel::<Vec<u8>>();
    let (tx_in, rx_in) = mpsc::channel::<Vec<u8>>();
    let first = std::mem::take(&mut flow.sniff_buf);
    flow.to_upstream = Some(tx_out);
    flow.from_upstream = Some(rx_in);

    let sh = shared.clone();
    let app = flow.app.clone();
    let dpi_addr = (shared.cfg.dpi_addr)();
    let (ext_addr, ext_mode) = (shared.cfg.ext_socks)();
    let is_ai = policy.is_ai_domain(&domain) || policy.is_ai_app(&app);
    let route_name = dec.action.as_str().to_string();
    let reason = dec.reason.clone();
    let use_ext = !ext_addr.is_empty()
        && ((ext_mode == "ai" && is_ai) || (ext_mode == "awg" && dec.action == Action::Awg));

    shared.cfg.logger.add(
        "tcp",
        &app,
        &domain,
        &format!("{dst_ip}:{dst_port}"),
        if use_ext { "ext-socks" } else if route_name.is_empty() { "direct" } else { &route_name },
        &reason,
    );

    thread::spawn(move || {
        let host_s = if !domain.is_empty() { domain.clone() } else { dst_ip.to_string() };
        let conn: Result<TcpStream, String> = if use_ext {
            dial_socks5(&ext_addr, &host_s, dst_port, Duration::from_secs(8))
        } else if dec.action == Action::Dpi && !dpi_addr.is_empty() {
            dial_socks5(&dpi_addr, &host_s, dst_port, Duration::from_secs(8))
        } else {
            connect_tcp_protected(
                SocketAddr::new(dst_ip, dst_port),
                Duration::from_secs(10),
                sh.cfg.protect.as_ref(),
            )
            .map_err(|e| e.to_string())
        };
        let Ok(mut stream) = conn else { return };
        let _ = stream.set_nodelay(true);
        if !first.is_empty() && stream.write_all(&first).is_err() {
            return;
        }
        let Ok(mut reader) = stream.try_clone() else { return };
        let writer_handle = thread::spawn(move || {
            while let Ok(data) = rx_out.recv() {
                if stream.write_all(&data).is_err() {
                    break;
                }
            }
            let _ = stream.shutdown(Shutdown::Write);
        });
        let mut buf = vec![0u8; 32 * 1024];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if tx_in.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        let _ = writer_handle.join();
    });
}

fn spawn_udp_upstream(
    shared: Arc<SharedRouter>,
    dst: SocketAddr,
    app: String,
    _counter: Arc<TrafficCounter>,
    rx_out: mpsc::Receiver<Vec<u8>>,
    tx_in: mpsc::Sender<Vec<u8>>,
) {
    thread::spawn(move || {
        let Ok(sock) = connect_udp_protected(dst, Duration::from_millis(500), shared.cfg.protect.as_ref()) else {
            return;
        };
        let domain = shared.cfg.dns_cache.lookup_ip(dst.ip());
        shared.cfg.logger.add("udp", &app, &domain, &dst.to_string(), "direct", "default");
        let Ok(rx_sock) = sock.try_clone() else { return };
        let rx_thread = thread::spawn(move || {
            let mut buf = vec![0u8; 2048];
            let mut idle = 0u32;
            while idle < 120 {
                match rx_sock.recv(&mut buf) {
                    Ok(n) if n > 0 => {
                        idle = 0;
                        if tx_in.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => {
                        idle += 1;
                    }
                    _ => break,
                }
            }
        });
        let mut seen = false;
        while let Ok(pkt) = rx_out.recv() {
            if !seen {
                seen = true;
                if is_voice_handshake(&pkt) {
                    for _ in 0..DECOY_REPEATS {
                        let _ = sock.send(DECOY_QUIC);
                    }
                }
            }
            if sock.send(&pkt).is_err() {
                break;
            }
        }
        let _ = rx_thread.join();
    });
}

fn to_smol_ip(ip: IpAddr) -> IpAddress {
    match ip {
        IpAddr::V4(v4) => IpAddress::Ipv4(Ipv4Address::from(v4)),
        IpAddr::V6(v6) => IpAddress::Ipv6(Ipv6Address::from(v6)),
    }
}

fn from_smol_ip(ip: IpAddress) -> IpAddr {
    match ip {
        IpAddress::Ipv4(v4) => IpAddr::V4(Ipv4Addr::from(v4)),
        IpAddress::Ipv6(v6) => IpAddr::V6(Ipv6Addr::from(v6)),
    }
}

fn parse_l3_l4(pkt: &[u8]) -> Option<(u8, IpAddr, u16, IpAddr, u16)> {
    let ver = pkt.first()? >> 4;
    match ver {
        4 => {
            let ip = Ipv4Packet::new_checked(pkt).ok()?;
            let proto = u8::from(ip.next_header());
            let src_ip = IpAddr::V4(Ipv4Addr::from(ip.src_addr()));
            let dst_ip = IpAddr::V4(Ipv4Addr::from(ip.dst_addr()));
            let l4 = ip.payload();
            match proto {
                6 => {
                    let t = TcpPacket::new_checked(l4).ok()?;
                    Some((6, src_ip, t.src_port(), dst_ip, t.dst_port()))
                }
                17 => {
                    let u = UdpPacket::new_checked(l4).ok()?;
                    Some((17, src_ip, u.src_port(), dst_ip, u.dst_port()))
                }
                _ => None,
            }
        }
        6 => {
            let ip = Ipv6Packet::new_checked(pkt).ok()?;
            let proto = u8::from(ip.next_header());
            let src_ip = IpAddr::V6(Ipv6Addr::from(ip.src_addr()));
            let dst_ip = IpAddr::V6(Ipv6Addr::from(ip.dst_addr()));
            let l4 = ip.payload();
            match proto {
                6 => {
                    let t = TcpPacket::new_checked(l4).ok()?;
                    Some((6, src_ip, t.src_port(), dst_ip, t.dst_port()))
                }
                17 => {
                    let u = UdpPacket::new_checked(l4).ok()?;
                    Some((17, src_ip, u.src_port(), dst_ip, u.dst_port()))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

fn is_tcp_syn(pkt: &[u8]) -> Option<bool> {
    let ver = pkt.first()? >> 4;
    let l4 = match ver {
        4 => Ipv4Packet::new_checked(pkt).ok()?.payload(),
        6 => Ipv6Packet::new_checked(pkt).ok()?.payload(),
        _ => return None,
    };
    let t = TcpPacket::new_checked(l4).ok()?;
    Some(t.syn() && !t.ack())
}

fn extract_udp_payload(pkt: &[u8]) -> Option<Vec<u8>> {
    let ver = pkt.first()? >> 4;
    let l4 = match ver {
        4 => Ipv4Packet::new_checked(pkt).ok()?.payload(),
        6 => Ipv6Packet::new_checked(pkt).ok()?.payload(),
        _ => return None,
    };
    let u = UdpPacket::new_checked(l4).ok()?;
    Some(u.payload().to_vec())
}

fn rewrite_ip_addr(pkt: &mut [u8], is_src: bool, new_ip: IpAddr) -> bool {
    let Some(&first) = pkt.first() else { return false };
    match (first >> 4, new_ip) {
        (4, IpAddr::V4(v4)) => {
            if pkt.len() < 20 {
                return false;
            }
            let ihl = ((first & 0x0F) as usize) * 4;
            if ihl < 20 || pkt.len() < ihl {
                return false;
            }
            let proto = pkt[9];
            let oct = v4.octets();
            if is_src {
                pkt[12..16].copy_from_slice(&oct);
            } else {
                pkt[16..20].copy_from_slice(&oct);
            }
            pkt[10] = 0;
            pkt[11] = 0;
            let hcs = internet_checksum(&pkt[..ihl]);
            pkt[10..12].copy_from_slice(&hcs.to_be_bytes());
            recalc_l4_checksum_v4(pkt, ihl, proto);
            true
        }
        (6, IpAddr::V6(v6)) => {
            if pkt.len() < 40 {
                return false;
            }
            let proto = pkt[6];
            let oct = v6.octets();
            if is_src {
                pkt[8..24].copy_from_slice(&oct);
            } else {
                pkt[24..40].copy_from_slice(&oct);
            }
            recalc_l4_checksum_v6(pkt, proto);
            true
        }
        _ => false,
    }
}

fn internet_checksum(data: &[u8]) -> u16 {
    let mut sum = 0u32;
    let mut chunks = data.chunks_exact(2);
    for c in &mut chunks {
        sum += u16::from_be_bytes([c[0], c[1]]) as u32;
    }
    if let Some(&b) = chunks.remainder().first() {
        sum += (b as u32) << 8;
    }
    while (sum >> 16) != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

fn recalc_l4_checksum_v4(pkt: &mut [u8], ihl: usize, proto: u8) {
    let l4_len = pkt.len() - ihl;
    let csum_off = match proto {
        6 if l4_len >= 20 => ihl + 16,
        17 if l4_len >= 8 => ihl + 6,
        _ => return,
    };
    pkt[csum_off] = 0;
    pkt[csum_off + 1] = 0;
    let mut pseudo = Vec::with_capacity(12 + l4_len);
    pseudo.extend_from_slice(&pkt[12..20]);
    pseudo.push(0);
    pseudo.push(proto);
    pseudo.extend_from_slice(&(l4_len as u16).to_be_bytes());
    pseudo.extend_from_slice(&pkt[ihl..]);
    let mut c = internet_checksum(&pseudo);
    if proto == 17 && c == 0 {
        c = 0xFFFF;
    }
    pkt[csum_off..csum_off + 2].copy_from_slice(&c.to_be_bytes());
}

fn recalc_l4_checksum_v6(pkt: &mut [u8], proto: u8) {
    let l4_len = pkt.len() - 40;
    let csum_off = match proto {
        6 if l4_len >= 20 => 40 + 16,
        17 if l4_len >= 8 => 40 + 6,
        _ => return,
    };
    pkt[csum_off] = 0;
    pkt[csum_off + 1] = 0;
    let mut pseudo = Vec::with_capacity(40 + l4_len);
    pseudo.extend_from_slice(&pkt[8..40]);
    pseudo.extend_from_slice(&(l4_len as u32).to_be_bytes());
    pseudo.extend_from_slice(&[0, 0, 0, proto]);
    pseudo.extend_from_slice(&pkt[40..]);
    let mut c = internet_checksum(&pseudo);
    if proto == 17 && c == 0 {
        c = 0xFFFF;
    }
    pkt[csum_off..csum_off + 2].copy_from_slice(&c.to_be_bytes());
}

fn build_udp_packet(src_ip: IpAddr, src_port: u16, dst_ip: IpAddr, dst_port: u16, payload: &[u8]) -> Option<Vec<u8>> {
    match (src_ip, dst_ip) {
        (IpAddr::V4(s), IpAddr::V4(d)) => {
            let total = 20 + 8 + payload.len();
            if total > u16::MAX as usize {
                return None;
            }
            let mut pkt = vec![0u8; total];
            pkt[0] = 0x45;
            pkt[2..4].copy_from_slice(&(total as u16).to_be_bytes());
            pkt[8] = 64;
            pkt[9] = 17;
            pkt[12..16].copy_from_slice(&s.octets());
            pkt[16..20].copy_from_slice(&d.octets());
            let udp_len = (8 + payload.len()) as u16;
            pkt[20..22].copy_from_slice(&src_port.to_be_bytes());
            pkt[22..24].copy_from_slice(&dst_port.to_be_bytes());
            pkt[24..26].copy_from_slice(&udp_len.to_be_bytes());
            pkt[28..].copy_from_slice(payload);
            let hcs = internet_checksum(&pkt[..20]);
            pkt[10..12].copy_from_slice(&hcs.to_be_bytes());
            recalc_l4_checksum_v4(&mut pkt, 20, 17);
            Some(pkt)
        }
        (IpAddr::V6(s), IpAddr::V6(d)) => {
            let plen = 8 + payload.len();
            if plen > u16::MAX as usize {
                return None;
            }
            let mut pkt = vec![0u8; 40 + plen];
            pkt[0] = 0x60;
            pkt[4..6].copy_from_slice(&(plen as u16).to_be_bytes());
            pkt[6] = 17;
            pkt[7] = 64;
            pkt[8..24].copy_from_slice(&s.octets());
            pkt[24..40].copy_from_slice(&d.octets());
            pkt[40..42].copy_from_slice(&src_port.to_be_bytes());
            pkt[42..44].copy_from_slice(&dst_port.to_be_bytes());
            pkt[44..46].copy_from_slice(&(plen as u16).to_be_bytes());
            pkt[48..].copy_from_slice(payload);
            recalc_l4_checksum_v6(&mut pkt, 17);
            Some(pkt)
        }
        _ => None,
    }
}
