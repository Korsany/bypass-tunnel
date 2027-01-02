//! Single-stack transparent TUN router combining:
//! - Direct L3 NAT forwarding into `AwgTunnel` (zero double TCP termination, zero extra stack)
//! - Direct DNS:53 interception via `doh`/`AiSwitcher`/`upstream_dns` + `ReverseDnsCache`
//! - `xray-smoltcp 0.14.4` (Reno + IW10 + ABC + NewReno/SACK loss recovery) for `direct`/`dpi`/`ext_socks`

use crate::awg::AwgTunnel;
use crate::doh::{
    extract_ipv4_answers, min_ttl, parse_question, rcode, read_name, servfail, TYPE_AAAA,
};
use crate::net::{connect_tcp_protected, connect_udp_protected, ProtectFn};
use crate::netstack_helpers::{
    is_voice_handshake, sniff_host, FlowLogger, ReverseDnsCache, Traffic, TrafficCounter,
    DECOY_QUIC, DECOY_REPEATS,
};
use crate::probe::dial_socks5;
use crate::router::{Action, FlowCaps, Policy};
use smoltcp::iface::{Config as IfaceConfig, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::tcp;
use smoltcp::time::Instant as SmolInstant;
use smoltcp::wire::{
    HardwareAddress, IpAddress, IpCidr, IpEndpoint, Ipv4Address, Ipv4Packet,
    Ipv6Address, Ipv6Packet, TcpPacket, UdpPacket,
};
use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const TCP_BUF: usize = 64 * 1024;
const MAX_NAT_ENTRIES: usize = 4096;
const MAX_DNS_INFLIGHT: usize = 32;
const MAX_TCP_FLOWS: usize = 256;
const MAX_UDP_FLOWS: usize = 256;
const PKT_CHAN_CAP: usize = 2048;
const FLOW_CHAN_CAP: usize = 256;
const MAX_TLS_SNIFF: usize = 16 * 1024;
const MAX_SNIFF_OTHER: usize = 1024;
const APP_CACHE_MAX: usize = 512;
const APP_CACHE_TTL: Duration = Duration::from_secs(30);
const APP_CACHE_EMPTY_TTL: Duration = Duration::from_secs(10);

pub type AppResolverFn = Arc<dyn Fn(i32, &str, u16, &str, u16) -> String + Send + Sync>;
pub type PolicyFn = Arc<dyn Fn() -> Arc<Policy> + Send + Sync>;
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
    fd: Mutex<i32>,
}

impl TunWriter {
    fn write_pkt(&self, pkt: &[u8]) -> bool {
        if pkt.is_empty() {
            return false;
        }
        let fd = self.fd.lock().unwrap_or_else(|e| e.into_inner());
        if *fd < 0 {
            return false;
        }
        let n = unsafe {
            libc::write(*fd, pkt.as_ptr() as *const libc::c_void, pkt.len())
        };
        n == pkt.len() as isize
    }

    fn close(&self) {
        let mut fd = self.fd.lock().unwrap_or_else(|e| e.into_inner());
        if *fd >= 0 {
            unsafe { libc::close(*fd) };
            *fd = -1;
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
    pending_udp: Mutex<HashMap<(SocketAddr, u16), mpsc::SyncSender<Vec<u8>>>>,
    pending_tcp: Mutex<HashMap<(SocketAddr, u16), mpsc::SyncSender<Vec<u8>>>>,
    next_ephemeral: AtomicU16,
    next_tcp_ephemeral: AtomicU16,
    dns_inflight: AtomicUsize,
    running: AtomicBool,
}

impl SharedRouter {
    fn resolve_app(&self, proto: i32, src_ip: IpAddr, src_port: u16, dst_ip: IpAddr, dst_port: u16) -> String {
        let Some(ref r) = self.cfg.app_resolver else {
            return String::new();
        };
        r(proto, &src_ip.to_string(), src_port, &dst_ip.to_string(), dst_port)
    }

    fn caps_for_domain(&self, domain: &str) -> FlowCaps {
        let mut caps = (self.cfg.caps)();
        if !domain.is_empty() {
            if self.cfg.dns_cache.is_ai_failed(domain) {
                caps.ai_dns_failed = true;
            }
            if self.cfg.dns_cache.is_supercell_failed(domain) {
                caps.supercell_dns_failed = true;
            }
        }
        caps
    }

    fn handle_awg_inbound(&self, mut pkt: Vec<u8>) {
        if !self.running.load(Ordering::Acquire) {
            return;
        }
        let Some((proto, src_ip, src_port, _dst_ip, dst_port)) = parse_l3_l4(&pkt) else {
            return;
        };
        if proto == 17 {
            let pkey = (SocketAddr::new(src_ip, src_port), dst_port);
            let waiter = self
                .pending_udp
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&pkey);
            if let Some(tx) = waiter {
                if let Some(payload) = extract_udp_payload(&pkt) {
                    let _ = tx.try_send(payload);
                    return;
                }
            }
        } else if proto == 6 {
            let pkey = (SocketAddr::new(src_ip, src_port), dst_port);
            let sender = self
                .pending_tcp
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&pkey)
                .cloned();
            if let Some(tx) = sender {
                let _ = tx.try_send(pkt);
                return;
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
        if rewrite_ip_addr(&mut pkt, false, tun_dst_ip) && self.tun_writer.write_pkt(&pkt) {
            counter.add_down(pkt.len());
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
            let now = Instant::now();
            if nat.len() >= MAX_NAT_ENTRIES && !nat.contains_key(&key) {
                nat.retain(|_, v| now.duration_since(v.last_seen) < Duration::from_secs(180));
                while nat.len() >= MAX_NAT_ENTRIES {
                    if let Some(oldest) = nat
                        .iter()
                        .min_by_key(|(_, v)| v.last_seen)
                        .map(|(k, _)| *k)
                    {
                        nat.remove(&oldest);
                    } else {
                        break;
                    }
                }
            }
            if let Some(e) = nat.get_mut(&key) {
                e.last_seen = now;
                e.tun_src_ip = src_ip;
                (false, e.counter.clone())
            } else {
                let c = self.cfg.traffic.counter(app, "awg");
                nat.insert(
                    key,
                    NatEntry {
                        tun_src_ip: src_ip,
                        counter: c.clone(),
                        last_seen: now,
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
        let acquired = self
            .dns_inflight
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < MAX_DNS_INFLIGHT).then_some(n + 1)
            })
            .is_ok();
        if !acquired {
            if let Some(sf) = servfail(&payload) {
                if let Some(pkt) = build_udp_packet(dst_ip, dst_port, src_ip, src_port, &sf) {
                    let _ = self.tun_writer.write_pkt(&pkt);
                }
            }
            return;
        }

        let me = self.clone();
        let spawn_res = thread::Builder::new().spawn(move || {
            struct DnsSlotGuard<'a>(&'a AtomicUsize);
            impl Drop for DnsSlotGuard<'_> {
                fn drop(&mut self) {
                    self.0.fetch_sub(1, Ordering::AcqRel);
                }
            }
            let _slot = DnsSlotGuard(&me.dns_inflight);
            let app = me.resolve_app(17, src_ip, src_port, dst_ip, dst_port);
            let q = parse_question(&payload).ok();
            let domain = q.as_ref().map(|x| x.name.clone()).unwrap_or_default();
            let policy = (me.cfg.policy)();
            let is_ai = policy.is_ai_domain(&domain);
            let is_sc = policy.is_supercell_domain(&domain);

            let (resp, route) = if !is_ai && !is_sc {
                if let Some(cached) = me.cfg.dns_cache.get_response(&payload) {
                    (cached, "doh-cache")
                } else {
                    match (me.cfg.resolve_dns)(&payload, false, false) {
                        Ok(r) if r.len() >= 12 => {
                            if rcode(&r) == 0 {
                                let ttl = min_ttl(&r).max(15);
                                me.cfg.dns_cache.put_response(
                                    &payload,
                                    &r,
                                    Duration::from_secs(ttl as u64),
                                );
                            }
                            (r, "doh")
                        }
                        _ => (servfail(&payload).unwrap_or_default(), "doh-fail"),
                    }
                }
            } else if is_ai {
                match (me.cfg.resolve_dns)(&payload, true, false) {
                    Ok(r) if r.len() >= 12 && rcode(&r) != 2 => {
                        me.cfg.dns_cache.clear_ai_failed(&domain);
                        (r, "ai-dns")
                    }
                    _ => {
                        me.cfg.dns_cache.mark_ai_failed(&domain, Duration::from_secs(60));
                        (servfail(&payload).unwrap_or_default(), "ai-dns-fail")
                    }
                }
            } else {
                match (me.cfg.resolve_dns)(&payload, false, true) {
                    Ok(r) if r.len() >= 12 && rcode(&r) != 2 => {
                        me.cfg.dns_cache.clear_supercell_failed(&domain);
                        (r, "sc-dns")
                    }
                    _ => {
                        me.cfg
                            .dns_cache
                            .mark_supercell_failed(&domain, Duration::from_secs(60));
                        match (me.cfg.resolve_dns)(&payload, false, false) {
                            Ok(r) if r.len() >= 12 => (r, "sc-dns-fb"),
                            _ => (servfail(&payload).unwrap_or_default(), "sc-dns-fail"),
                        }
                    }
                }
            };

            if resp.len() >= 12 && rcode(&resp) == 0 && !domain.is_empty() {
                let ttl = Duration::from_secs(min_ttl(&resp).max(60) as u64);
                for ip in extract_ipv4_answers(&resp) {
                    me.cfg.dns_cache.record_ip(IpAddr::V4(ip), &domain, ttl);
                }
                for ip in extract_ipv6_answers(&resp) {
                    me.cfg.dns_cache.record_ip(IpAddr::V6(ip), &domain, ttl);
                }
            }
            if !resp.is_empty() {
                me.cfg
                    .logger
                    .add("dns", &app, &domain, &format!("{dst_ip}:{dst_port}"), route, "dns");
                if let Some(pkt) = build_udp_packet(dst_ip, dst_port, src_ip, src_port, &resp) {
                    let _ = me.tun_writer.write_pkt(&pkt);
                }
            }
        });
        if spawn_res.is_err() {
            self.dns_inflight.fetch_sub(1, Ordering::AcqRel);
        }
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
    to_upstream: Option<mpsc::SyncSender<Vec<u8>>>,
    from_upstream: Option<mpsc::Receiver<Vec<u8>>>,
    pending_up: Option<Vec<u8>>,
    pending_tx: Vec<u8>,
    pending_off: usize,
    upstream_eof: bool,
    counter: Arc<TrafficCounter>,
}

struct UdpBridgeState {
    src: SocketAddr,
    dst: SocketAddr,
    to_upstream: mpsc::SyncSender<Vec<u8>>,
    from_upstream: mpsc::Receiver<Vec<u8>>,
    counter: Arc<TrafficCounter>,
    last_seen: Instant,
    stop: Arc<AtomicBool>,
}

struct FdCloser(i32);
impl Drop for FdCloser {
    fn drop(&mut self) {
        if self.0 >= 0 {
            unsafe { libc::close(self.0) };
        }
    }
}

pub struct NetstackEngine {
    shared: Arc<SharedRouter>,
    #[allow(dead_code)]
    tun_fd: i32,
    wake_write_fd: Mutex<i32>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl NetstackEngine {
    pub fn start(cfg: NetstackConfig) -> Result<Arc<Self>, String> {
        let fd = cfg.tun_fd;
        if fd < 0 {
            return Err("invalid TUN fd".into());
        }
        let mut wake_fds = [0i32; 2];
        if unsafe { libc::pipe2(wake_fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } != 0 {
            unsafe { libc::close(fd) };
            return Err(format!("pipe2 failed: {}", io::Error::last_os_error()));
        }
        let wake_read_fd = wake_fds[0];
        let wake_write_fd = wake_fds[1];

        let mtu = if (576..=9000).contains(&cfg.mtu) { cfg.mtu } else { 1400 };
        let tun_writer = Arc::new(TunWriter { fd: Mutex::new(fd) });
        let shared = Arc::new(SharedRouter {
            cfg,
            tun_writer: tun_writer.clone(),
            nat: Mutex::new(HashMap::new()),
            pending_udp: Mutex::new(HashMap::new()),
            pending_tcp: Mutex::new(HashMap::new()),
            next_ephemeral: AtomicU16::new(49152),
            next_tcp_ephemeral: AtomicU16::new(61000),
            dns_inflight: AtomicUsize::new(0),
            running: AtomicBool::new(true),
        });

        let (pkt_tx, pkt_rx) = mpsc::sync_channel::<Vec<u8>>(PKT_CHAN_CAP);

        // Reader thread: poll(tun_fd, wake_fd) -> classify DNS:53 / AWG L3 NAT / smoltcp stack
        let sh_r = shared.clone();
        let rx_thread = match thread::Builder::new().spawn(move || {
            let _wake_guard = FdCloser(wake_read_fd);
            let mut buf = vec![0u8; mtu + 128];
            let mut backoff = Duration::from_millis(5);
            let mut app_cache: HashMap<(u8, IpAddr, u16, IpAddr, u16), (String, Instant)> =
                HashMap::new();
            let mut pfds = [
                libc::pollfd {
                    fd,
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: wake_read_fd,
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            while sh_r.running.load(Ordering::Acquire) {
                pfds[0].revents = 0;
                pfds[1].revents = 0;
                let pr = unsafe { libc::poll(pfds.as_mut_ptr(), 2, -1) };
                if pr < 0 {
                    let errno = io::Error::last_os_error().raw_os_error();
                    if errno == Some(libc::EINTR) {
                        continue;
                    }
                    break;
                }
                if !sh_r.running.load(Ordering::Acquire) || pfds[1].revents != 0 {
                    break;
                }
                if (pfds[0].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                    break;
                }
                if (pfds[0].revents & libc::POLLIN) == 0 {
                    continue;
                }
                let n = unsafe {
                    libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len())
                };
                if n == 0 {
                    break;
                }
                if n < 0 {
                    if !sh_r.running.load(Ordering::Acquire) {
                        break;
                    }
                    let err = io::Error::last_os_error();
                    let errno = err.raw_os_error();
                    if matches!(errno, Some(libc::EBADF | libc::ENODEV | libc::ESHUTDOWN)) {
                        break;
                    }
                    if matches!(err.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) {
                        continue;
                    }
                    thread::sleep(backoff);
                    backoff = (backoff * 2).min(Duration::from_millis(100));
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
                // 3. Cached app lookup per 5-tuple to avoid hammering app_resolver per packet
                let now = Instant::now();
                let cache_key = (proto, src_ip, src_port, dst_ip, dst_port);
                let app = if let Some((cached, exp)) = app_cache.get(&cache_key) {
                    if now < *exp {
                        cached.clone()
                    } else {
                        let resolved = sh_r.resolve_app(proto as i32, src_ip, src_port, dst_ip, dst_port);
                        let ttl = if resolved.is_empty() { APP_CACHE_EMPTY_TTL } else { APP_CACHE_TTL };
                        app_cache.insert(cache_key, (resolved.clone(), now + ttl));
                        resolved
                    }
                } else {
                    if app_cache.len() >= APP_CACHE_MAX {
                        app_cache.retain(|_, (_, exp)| *exp > now);
                        while app_cache.len() >= APP_CACHE_MAX {
                            if let Some(evict) = app_cache
                                .iter()
                                .min_by_key(|(_, (_, exp))| *exp)
                                .map(|(k, _)| *k)
                            {
                                app_cache.remove(&evict);
                            } else {
                                break;
                            }
                        }
                    }
                    let resolved = sh_r.resolve_app(proto as i32, src_ip, src_port, dst_ip, dst_port);
                    let ttl = if resolved.is_empty() { APP_CACHE_EMPTY_TTL } else { APP_CACHE_TTL };
                    app_cache.insert(cache_key, (resolved.clone(), now + ttl));
                    resolved
                };
                // 4. Check if this flow routes straight into AWG (fast zero-extra-stack L3 NAT)
                let domain = sh_r.cfg.dns_cache.lookup_ip(dst_ip);
                let caps = sh_r.caps_for_domain(&domain);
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
                // 5. Everything else (direct, dpi, ext_socks, or awg fallback) goes into xray-smoltcp / UDP bridge
                let _ = pkt_tx.try_send(pkt);
            }
        }) {
            Ok(h) => h,
            Err(e) => {
                unsafe {
                    libc::close(wake_read_fd);
                    libc::close(wake_write_fd);
                }
                tun_writer.close();
                return Err(format!("spawn rx thread: {e}"));
            }
        };

        // smoltcp worker thread (owns Interface & SocketSet, zero locking on packet path)
        let sh_s = shared.clone();
        let stack_thread = match thread::Builder::new().spawn(move || {
            run_smoltcp_loop(sh_s, mtu, pkt_rx);
        }) {
            Ok(h) => h,
            Err(e) => {
                shared.running.store(false, Ordering::Release);
                let b = [1u8; 1];
                unsafe {
                    let _ = libc::write(wake_write_fd, b.as_ptr() as *const libc::c_void, 1);
                }
                let _ = rx_thread.join();
                unsafe { libc::close(wake_write_fd) };
                tun_writer.close();
                return Err(format!("spawn stack thread: {e}"));
            }
        };

        Ok(Arc::new(Self {
            shared,
            tun_fd: fd,
            wake_write_fd: Mutex::new(wake_write_fd),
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
            let nat = self.shared.nat.lock().unwrap_or_else(|e| e.into_inner());
            let mut map = self.shared.pending_udp.lock().unwrap_or_else(|e| e.into_inner());
            let mut chosen = 0u16;
            for _ in 0..256 {
                let raw = self.shared.next_ephemeral.fetch_add(1, Ordering::Relaxed);
                let p = 49152 + (raw % 11847);
                let nkey = NatKey {
                    proto: 17,
                    remote_ip: dst.ip(),
                    remote_port: dst.port(),
                    local_port: p,
                };
                if !map.contains_key(&(dst, p)) && !nat.contains_key(&nkey) {
                    map.insert((dst, p), tx);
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
            map: &'a Mutex<HashMap<(SocketAddr, u16), mpsc::SyncSender<Vec<u8>>>>,
            key: (SocketAddr, u16),
        }
        impl Drop for PortGuard<'_> {
            fn drop(&mut self) {
                self.map.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.key);
            }
        }
        let _guard = PortGuard {
            map: &self.shared.pending_udp,
            key: (dst, port),
        };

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
        {
            let wfd = self.wake_write_fd.lock().unwrap_or_else(|e| e.into_inner());
            if *wfd >= 0 {
                let b = [1u8; 1];
                unsafe {
                    let _ = libc::write(*wfd, b.as_ptr() as *const libc::c_void, 1);
                }
            }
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
        {
            let mut wfd = self.wake_write_fd.lock().unwrap_or_else(|e| e.into_inner());
            if *wfd >= 0 {
                unsafe { libc::close(*wfd) };
                *wfd = -1;
            }
        }
        self.shared.tun_writer.close();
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
    let mut last_activity = Instant::now();

    while shared.running.load(Ordering::Acquire) {
        // No flows: nothing to poll, so sleep until a packet arrives. With flows,
        // upstream channels are still polled: 4 ms when busy, 40 ms when quiet.
        let first = if tcp_flows.is_empty() && udp_flows.is_empty() {
            match pkt_rx.recv() {
                Ok(p) => Some(p),
                Err(_) => break,
            }
        } else {
            let wait = if last_activity.elapsed() < Duration::from_millis(500) { 4 } else { 40 };
            match pkt_rx.recv_timeout(Duration::from_millis(wait)) {
                Ok(p) => Some(p),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        };
        let batch = if let Some(pkt) = first {
            last_activity = Instant::now();
            let mut b = vec![pkt];
            while let Ok(p) = pkt_rx.try_recv() {
                b.push(p);
                if b.len() >= 128 {
                    break;
                }
            }
            b
        } else {
            Vec::new()
        };

        // Update now_s AFTER recv_timeout so timers and poll use fresh timestamp.
        let now_s = SmolInstant::from_micros(t0.elapsed().as_micros() as i64);

        for p in batch {
            if let Some((proto, src_ip, src_port, dst_ip, dst_port)) = parse_l3_l4(&p) {
                let key = FlowKey {
                    src: IpEndpoint::new(to_smol_ip(src_ip), src_port),
                    dst: IpEndpoint::new(to_smol_ip(dst_ip), dst_port),
                };
                if proto == 17 {
                    // Direct UDP bridge keyed by full 4-tuple (avoids smoltcp udp::Socket demux bug).
                    let Some(payload) = extract_udp_payload(&p) else {
                        continue;
                    };
                    let now_i = Instant::now();
                    if let Some(flow) = udp_flows.get_mut(&key) {
                        let plen = payload.len();
                        if flow.to_upstream.try_send(payload).is_ok() {
                            flow.last_seen = now_i;
                            flow.counter.add_up(plen);
                        }
                    } else if udp_flows.len() < MAX_UDP_FLOWS {
                        let app = shared.resolve_app(17, src_ip, src_port, dst_ip, dst_port);
                        let domain = shared.cfg.dns_cache.lookup_ip(dst_ip);
                        let caps = shared.caps_for_domain(&domain);
                        let (tx_out, rx_out) = mpsc::sync_channel::<Vec<u8>>(FLOW_CHAN_CAP);
                        let (tx_in, rx_in) = mpsc::sync_channel::<Vec<u8>>(FLOW_CHAN_CAP);
                        let counter = shared.cfg.traffic.counter(&app, "direct");
                        let stop = Arc::new(AtomicBool::new(false));
                        let src_sa = SocketAddr::new(src_ip, src_port);
                        let dst_sa = SocketAddr::new(dst_ip, dst_port);
                        spawn_udp_upstream(
                            shared.clone(),
                            dst_sa,
                            app,
                            caps.dpi_enabled,
                            stop.clone(),
                            rx_out,
                            tx_in,
                        );
                        counter.add_up(payload.len());
                        let _ = tx_out.try_send(payload);
                        udp_flows.insert(
                            key,
                            UdpBridgeState {
                                src: src_sa,
                                dst: dst_sa,
                                to_upstream: tx_out,
                                from_upstream: rx_in,
                                counter,
                                last_seen: now_i,
                                stop,
                            },
                        );
                    }
                    continue;
                }
                if proto == 6 {
                    if let Some(true) = is_tcp_syn(&p) {
                        if !tcp_flows.contains_key(&key) {
                            if tcp_flows.len() >= MAX_TCP_FLOWS {
                                continue;
                            }
                            let app = shared.resolve_app(6, src_ip, src_port, dst_ip, dst_port);
                            let domain = shared.cfg.dns_cache.lookup_ip(dst_ip);
                            let caps = shared.caps_for_domain(&domain);
                            let policy = (shared.cfg.policy)();
                            let dec = policy.decide_flow(
                                &domain,
                                &dst_ip.to_string(),
                                dst_port,
                                "tcp",
                                &app,
                                caps,
                            );
                            if dec.action == Action::Block {
                                shared.cfg.logger.add(
                                    "tcp",
                                    &app,
                                    &domain,
                                    &format!("{dst_ip}:{dst_port}"),
                                    "block",
                                    &dec.reason,
                                );
                                continue;
                            }
                            let handle = sockets.add(make_smoltcp_tcp(key.dst));
                            let route_label = dec.action.as_str().to_string();
                            let counter = shared.cfg.traffic.counter(
                                &app,
                                if route_label.is_empty() { "direct" } else { &route_label },
                            );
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
                                    pending_up: None,
                                    pending_tx: Vec::new(),
                                    pending_off: 0,
                                    upstream_eof: false,
                                    counter,
                                },
                            );
                            // Poll immediately so the newly added Listen socket binds this exact 4-tuple
                            // before any subsequent SYN in the batch can be added.
                            dev.rx.push_back(p);
                            iface.poll(now_s, &mut dev, &mut sockets);
                            while let Some(out) = dev.tx.pop_front() {
                                let _ = shared.tun_writer.write_pkt(&out);
                            }
                            continue;
                        }
                    }
                }
            }
            dev.rx.push_back(p);
        }

        iface.poll(now_s, &mut dev, &mut sockets);
        while let Some(out) = dev.tx.pop_front() {
            let _ = shared.tun_writer.write_pkt(&out);
        }

        // Pump TCP sockets
        let mut dead_tcp = Vec::new();
        for (&key, flow) in tcp_flows.iter_mut() {
            let sock = sockets.get_mut::<tcp::Socket>(flow.handle);
            let mut aborted = false;

            // Flush any backpressured upstream chunk before pulling more bytes from smoltcp.
            if let Some(chunk) = flow.pending_up.take() {
                if let Some(ref tx) = flow.to_upstream {
                    match tx.try_send(chunk) {
                        Ok(()) => {}
                        Err(mpsc::TrySendError::Full(c)) => {
                            flow.pending_up = Some(c);
                        }
                        Err(mpsc::TrySendError::Disconnected(_)) => {
                            flow.to_upstream = None;
                        }
                    }
                }
            }

            while flow.pending_up.is_none() && sock.can_recv() {
                match sock.recv_slice(&mut tmp) {
                    Ok(n) if n > 0 => {
                        flow.counter.add_up(n);
                        if !flow.upstream_started {
                            flow.sniff_buf.extend_from_slice(&tmp[..n]);
                            let sniffed = sniff_host(&flow.sniff_buf);
                            let target = tls_sniff_target(&flow.sniff_buf);
                            if !sniffed.is_empty()
                                || flow.sniff_buf.len() >= target
                                || Instant::now() >= flow.sniff_deadline
                            {
                                if start_tcp_upstream(&shared, flow, sniffed) {
                                    sock.abort();
                                    aborted = true;
                                    break;
                                }
                            }
                        } else if let Some(ref tx) = flow.to_upstream {
                            match tx.try_send(tmp[..n].to_vec()) {
                                Ok(()) => {}
                                Err(mpsc::TrySendError::Full(c)) => {
                                    flow.pending_up = Some(c);
                                    break;
                                }
                                Err(mpsc::TrySendError::Disconnected(_)) => {
                                    flow.to_upstream = None;
                                    break;
                                }
                            }
                        }
                    }
                    _ => break,
                }
            }

            if aborted {
                dead_tcp.push(key);
                continue;
            }

            let peer_closed_rx = !sock.may_recv()
                && !sock.can_recv()
                && !matches!(sock.state(), tcp::State::Listen | tcp::State::SynReceived);

            if !flow.upstream_started && peer_closed_rx {
                if !flow.sniff_buf.is_empty() {
                    let sniffed = sniff_host(&flow.sniff_buf);
                    if start_tcp_upstream(&shared, flow, sniffed) {
                        sock.abort();
                        dead_tcp.push(key);
                        continue;
                    }
                    flow.to_upstream = None;
                } else {
                    sock.close();
                }
            } else if !flow.upstream_started
                && !flow.sniff_buf.is_empty()
                && Instant::now() >= flow.sniff_deadline
            {
                let sniffed = sniff_host(&flow.sniff_buf);
                if start_tcp_upstream(&shared, flow, sniffed) {
                    sock.abort();
                    dead_tcp.push(key);
                    continue;
                }
            } else if !flow.upstream_started
                && sock.state() == tcp::State::Established
                && Instant::now() >= flow.sniff_deadline
            {
                if start_tcp_upstream(&shared, flow, String::new()) {
                    sock.abort();
                    dead_tcp.push(key);
                    continue;
                }
            }

            // Propagate client half-close (CloseWait) to upstream writer so it sends FIN.
            if flow.upstream_started
                && flow.pending_up.is_none()
                && flow.to_upstream.is_some()
                && peer_closed_rx
            {
                flow.to_upstream = None;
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
                        Ok(data) if !data.is_empty() => match sock.send_slice(&data) {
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
                        },
                        Ok(_) => {}
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            flow.upstream_eof = true;
                            flow.from_upstream = None;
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

        // Pump direct UDP bridge flows
        let mut dead_udp = Vec::new();
        let now_i = Instant::now();
        for (&key, flow) in udp_flows.iter_mut() {
            let mut disconnected = false;
            loop {
                match flow.from_upstream.try_recv() {
                    Ok(reply) => {
                        flow.last_seen = now_i;
                        if let Some(pkt) = build_udp_packet(
                            flow.dst.ip(),
                            flow.dst.port(),
                            flow.src.ip(),
                            flow.src.port(),
                            &reply,
                        ) {
                            if shared.tun_writer.write_pkt(&pkt) {
                                flow.counter.add_down(reply.len());
                            }
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            if disconnected || now_i.duration_since(flow.last_seen) > Duration::from_secs(60) {
                dead_udp.push(key);
            }
        }
        for k in dead_udp {
            if let Some(f) = udp_flows.remove(&k) {
                f.stop.store(true, Ordering::Release);
            }
        }

        let now_end = SmolInstant::from_micros(t0.elapsed().as_micros() as i64);
        iface.poll(now_end, &mut dev, &mut sockets);
        while let Some(out) = dev.tx.pop_front() {
            last_activity = Instant::now();
            let _ = shared.tun_writer.write_pkt(&out);
        }
    }

    for (_, f) in udp_flows {
        f.stop.store(true, Ordering::Release);
    }
}

/// Returns `true` if the caller must immediately abort the smoltcp socket (e.g. `Action::Block`).
fn start_tcp_upstream(shared: &Arc<SharedRouter>, flow: &mut TcpBridgeState, sniffed: String) -> bool {
    flow.upstream_started = true;
    let dst_ip = from_smol_ip(flow.dst.addr);
    let dst_port = flow.dst.port;
    let domain = if !sniffed.is_empty() {
        sniffed
    } else {
        shared.cfg.dns_cache.lookup_ip(dst_ip)
    };
    let policy = (shared.cfg.policy)();
    let caps = shared.caps_for_domain(&domain);
    let dec = if !domain.is_empty() {
        policy.decide_flow(&domain, &dst_ip.to_string(), dst_port, "tcp", &flow.app, caps)
    } else {
        crate::router::Decision {
            action: flow.initial_action.clone(),
            reason: flow.initial_reason.clone(),
            use_ai_dns: false,
        }
    };

    if dec.action == Action::Block {
        shared.cfg.logger.add(
            "tcp",
            &flow.app,
            &domain,
            &format!("{dst_ip}:{dst_port}"),
            "block",
            &dec.reason,
        );
        return true;
    }

    let (tx_out, rx_out) = mpsc::sync_channel::<Vec<u8>>(FLOW_CHAN_CAP);
    let (tx_in, rx_in) = mpsc::sync_channel::<Vec<u8>>(FLOW_CHAN_CAP);
    let first = std::mem::take(&mut flow.sniff_buf);
    flow.to_upstream = Some(tx_out);
    flow.from_upstream = Some(rx_in);

    let sh = shared.clone();
    let app = flow.app.clone();
    let dpi_addr = (shared.cfg.dpi_addr)();
    let (ext_addr, ext_mode) = (shared.cfg.ext_socks)();
    let is_ai = policy.is_ai_domain(&domain) || policy.is_ai_app(&app);
    let reason = dec.reason.clone();
    let action = dec.action.clone();
    let use_ext = !ext_addr.is_empty()
        && ((ext_mode == "ai" && is_ai) || (ext_mode == "awg" && action == Action::Awg));

    let _ = thread::Builder::new().spawn(move || {
        let host_s = if !domain.is_empty() { domain.clone() } else { dst_ip.to_string() };
        let dst_str = format!("{dst_ip}:{dst_port}");
        let mut ext_failed = false;
        let mut pending_awg: Option<(Arc<AwgTunnel>, IpAddr, String)> = None;

        let conn_and_route: Option<(TcpStream, &'static str, String)> = (|| {
            if use_ext {
                match dial_socks5(&ext_addr, &host_s, dst_port, Duration::from_secs(8)) {
                    Ok(s) => return Some((s, "ext-socks", reason.clone())),
                    Err(_) => {
                        ext_failed = true;
                    }
                }
            }
            let suffix = if ext_failed { " (ext-socks-fallback)" } else { "" };
            match action {
                Action::Block => None,
                Action::Dpi => {
                    if !dpi_addr.is_empty() {
                        if let Ok(s) = dial_socks5(&dpi_addr, &host_s, dst_port, Duration::from_secs(8)) {
                            return Some((s, "dpi", format!("{reason}{suffix}")));
                        }
                        let fb_reason = format!("{reason}{suffix} (dpi-fallback)");
                        connect_tcp_protected(
                            SocketAddr::new(dst_ip, dst_port),
                            Duration::from_secs(10),
                            sh.cfg.protect.as_ref(),
                        )
                        .ok()
                        .map(|s| (s, "direct", fb_reason))
                    } else {
                        let fb_reason = format!("{reason}{suffix} (dpi-empty-fallback)");
                        connect_tcp_protected(
                            SocketAddr::new(dst_ip, dst_port),
                            Duration::from_secs(10),
                            sh.cfg.protect.as_ref(),
                        )
                        .ok()
                        .map(|s| (s, "direct", fb_reason))
                    }
                }
                Action::Awg => {
                    if let Some(awg) = (sh.cfg.awg)() {
                        let local_ip = match dst_ip {
                            IpAddr::V4(_) => awg.local_ipv4().map(IpAddr::V4),
                            IpAddr::V6(_) => awg.local_ipv6().map(IpAddr::V6),
                        };
                        if let Some(lip) = local_ip {
                            if awg.is_running() {
                                pending_awg = Some((awg, lip, format!("{reason}{suffix} (sni)")));
                                return None;
                            }
                        }
                    }
                    let fb_reason = format!("{reason}{suffix} (awg-sni-fallback)");
                    connect_tcp_protected(
                        SocketAddr::new(dst_ip, dst_port),
                        Duration::from_secs(10),
                        sh.cfg.protect.as_ref(),
                    )
                    .ok()
                    .map(|s| (s, "direct", fb_reason))
                }
                Action::Tgws => {
                    let fb_reason = format!("{reason}{suffix} (tgws-not-wired)");
                    connect_tcp_protected(
                        SocketAddr::new(dst_ip, dst_port),
                        Duration::from_secs(10),
                        sh.cfg.protect.as_ref(),
                    )
                    .ok()
                    .map(|s| (s, "direct", fb_reason))
                }
                _ => {
                    let fb_reason = format!("{reason}{suffix}");
                    connect_tcp_protected(
                        SocketAddr::new(dst_ip, dst_port),
                        Duration::from_secs(10),
                        sh.cfg.protect.as_ref(),
                    )
                    .ok()
                    .map(|s| (s, "direct", fb_reason))
                }
            }
        })();

        if let Some((awg, lip, awg_reason)) = pending_awg {
            sh.cfg.logger.add("tcp", &app, &domain, &dst_str, "awg", &awg_reason);
            run_awg_tcp_bridge(&sh, &awg, lip, dst_ip, dst_port, &first, rx_out, tx_in);
            return;
        }
        let Some((mut stream, actual_route, actual_reason)) = conn_and_route else {
            sh.cfg.logger.add("tcp", &app, &domain, &dst_str, "fail", &reason);
            return;
        };
        sh.cfg.logger.add("tcp", &app, &domain, &dst_str, actual_route, &actual_reason);

        // Clear connect/handshake timeouts so idle long-lived TCP connections are not killed after 10s.
        let _ = stream.set_read_timeout(None);
        let _ = stream.set_write_timeout(None);
        let _ = stream.set_nodelay(true);
        if !first.is_empty() && stream.write_all(&first).is_err() {
            return;
        }
        let Ok(mut reader) = stream.try_clone() else { return };
        let Ok(writer_handle) = thread::Builder::new().spawn(move || {
            let mut write_err = false;
            while let Ok(data) = rx_out.recv() {
                if stream.write_all(&data).is_err() {
                    write_err = true;
                    break;
                }
            }
            if write_err {
                let _ = stream.shutdown(Shutdown::Both);
            } else {
                let _ = stream.shutdown(Shutdown::Write);
            }
        }) else {
            return;
        };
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
        // Drop tx_in BEFORE joining writer_handle so smoltcp sees EOF and drops rx_out (prevents server-first FIN deadlock).
        drop(tx_in);
        let _ = writer_handle.join();
    });
    false
}

fn run_awg_tcp_bridge(
    shared: &Arc<SharedRouter>,
    awg: &AwgTunnel,
    local_ip: IpAddr,
    dst_ip: IpAddr,
    dst_port: u16,
    first: &[u8],
    rx_out: mpsc::Receiver<Vec<u8>>,
    tx_in: mpsc::SyncSender<Vec<u8>>,
) {
    let dst_sa = SocketAddr::new(dst_ip, dst_port);
    let (tx_awg, rx_awg) = mpsc::sync_channel::<Vec<u8>>(FLOW_CHAN_CAP);
    let port = {
        let nat = shared.nat.lock().unwrap_or_else(|e| e.into_inner());
        let mut pending = shared.pending_tcp.lock().unwrap_or_else(|e| e.into_inner());
        let mut chosen = 0u16;
        for _ in 0..256 {
            let raw = shared.next_tcp_ephemeral.fetch_add(1, Ordering::Relaxed);
            let p = 61000 + (raw % 4000);
            let nkey = NatKey {
                proto: 6,
                remote_ip: dst_ip,
                remote_port: dst_port,
                local_port: p,
            };
            if !pending.contains_key(&(dst_sa, p)) && !nat.contains_key(&nkey) {
                pending.insert((dst_sa, p), tx_awg);
                chosen = p;
                break;
            }
        }
        if chosen == 0 {
            return;
        }
        chosen
    };
    struct TcpInterceptGuard<'a> {
        map: &'a Mutex<HashMap<(SocketAddr, u16), mpsc::SyncSender<Vec<u8>>>>,
        key: (SocketAddr, u16),
    }
    impl Drop for TcpInterceptGuard<'_> {
        fn drop(&mut self) {
            self.map.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.key);
        }
    }
    let _guard = TcpInterceptGuard {
        map: &shared.pending_tcp,
        key: (dst_sa, port),
    };

    let t0 = Instant::now();
    let mtu = awg.mtu() as usize;
    let mut dev = MemDev {
        mtu: if (576..=9000).contains(&mtu) { mtu } else { 1280 },
        rx: VecDeque::new(),
        tx: VecDeque::new(),
    };
    let mut icfg = IfaceConfig::new(HardwareAddress::Ip);
    icfg.random_seed = (t0.elapsed().as_nanos() as u64) ^ (port as u64) ^ 0xA9C0_1234;
    let mut iface = Interface::new(icfg, &mut dev, SmolInstant::from_millis(0));
    let smol_local = to_smol_ip(local_ip);
    let prefix = match local_ip {
        IpAddr::V4(_) => 32,
        IpAddr::V6(_) => 128,
    };
    iface.update_ip_addrs(|a| {
        let _ = a.push(IpCidr::new(smol_local, prefix));
    });
    match smol_local {
        IpAddress::Ipv4(v4) => {
            let _ = iface.routes_mut().add_default_ipv4_route(v4);
        }
        IpAddress::Ipv6(v6) => {
            let _ = iface.routes_mut().add_default_ipv6_route(v6);
        }
    }

    let mut sockets = SocketSet::new(vec![]);
    let mut sock = tcp::Socket::new(
        tcp::SocketBuffer::new(vec![0u8; TCP_BUF]),
        tcp::SocketBuffer::new(vec![0u8; TCP_BUF]),
    );
    sock.set_congestion_control(tcp::CongestionControl::Reno);
    sock.set_reno_initial_window(10);
    sock.set_reno_appropriate_byte_counting(true);
    sock.set_loss_recovery(true);
    let h = sockets.add(sock);
    let dst_ep = IpEndpoint::new(to_smol_ip(dst_ip), dst_port);
    if sockets.get_mut::<tcp::Socket>(h).connect(iface.context(), dst_ep, port).is_err() {
        return;
    }

    let mut pending_up: Vec<u8> = first.to_vec();
    let mut pending_up_off = 0usize;
    let mut up_eof = false;
    let mut pending_down: Vec<u8> = Vec::new();
    let mut pending_down_off = 0usize;
    let mut rx_buf = vec![0u8; 32 * 1024];
    let mut last_activity = Instant::now();

    while shared.running.load(Ordering::Acquire) && awg.is_running() {
        if let Ok(p) = rx_awg.recv_timeout(Duration::from_millis(3)) {
            dev.rx.push_back(p);
            last_activity = Instant::now();
            while let Ok(p2) = rx_awg.try_recv() {
                dev.rx.push_back(p2);
                if dev.rx.len() >= 64 {
                    break;
                }
            }
        }
        let now = SmolInstant::from_micros(t0.elapsed().as_micros() as i64);
        iface.poll(now, &mut dev, &mut sockets);
        while let Some(out) = dev.tx.pop_front() {
            let _ = awg.send_ip(&out);
            last_activity = Instant::now();
        }

        let s = sockets.get_mut::<tcp::Socket>(h);
        // Pump client -> AWG
        while s.can_send() {
            if pending_up_off < pending_up.len() {
                match s.send_slice(&pending_up[pending_up_off..]) {
                    Ok(n) if n > 0 => {
                        pending_up_off += n;
                        last_activity = Instant::now();
                        if pending_up_off >= pending_up.len() {
                            pending_up.clear();
                            pending_up_off = 0;
                        }
                    }
                    _ => break,
                }
                continue;
            }
            if up_eof {
                s.close();
                break;
            }
            match rx_out.try_recv() {
                Ok(data) if !data.is_empty() => {
                    pending_up = data;
                    pending_up_off = 0;
                }
                Ok(_) => {}
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    up_eof = true;
                    s.close();
                    break;
                }
            }
        }

        // Pump AWG -> client
        if pending_down_off < pending_down.len() {
            match tx_in.try_send(pending_down[pending_down_off..].to_vec()) {
                Ok(()) => {
                    pending_down.clear();
                    pending_down_off = 0;
                }
                Err(mpsc::TrySendError::Full(_)) => {}
                Err(mpsc::TrySendError::Disconnected(_)) => break,
            }
        }
        while pending_down_off >= pending_down.len() && s.can_recv() {
            match s.recv_slice(&mut rx_buf) {
                Ok(n) if n > 0 => {
                    last_activity = Instant::now();
                    match tx_in.try_send(rx_buf[..n].to_vec()) {
                        Ok(()) => {}
                        Err(mpsc::TrySendError::Full(v)) => {
                            pending_down = v;
                            pending_down_off = 0;
                            break;
                        }
                        Err(mpsc::TrySendError::Disconnected(_)) => return,
                    }
                }
                _ => break,
            }
        }

        if matches!(s.state(), tcp::State::Closed | tcp::State::TimeWait) {
            break;
        }
        if s.state() == tcp::State::CloseWait && !s.can_recv() && pending_down_off >= pending_down.len() {
            break;
        }
        if last_activity.elapsed() > Duration::from_secs(120) {
            break;
        }
    }
    drop(tx_in);
}

fn spawn_udp_upstream(
    shared: Arc<SharedRouter>,
    dst: SocketAddr,
    app: String,
    dpi_enabled: bool,
    stop: Arc<AtomicBool>,
    rx_out: mpsc::Receiver<Vec<u8>>,
    tx_in: mpsc::SyncSender<Vec<u8>>,
) {
    let _ = thread::Builder::new().spawn(move || {
        let Ok(sock) = connect_udp_protected(dst, Duration::from_millis(500), shared.cfg.protect.as_ref()) else {
            return;
        };
        let domain = shared.cfg.dns_cache.lookup_ip(dst.ip());
        shared.cfg.logger.add("udp", &app, &domain, &dst.to_string(), "direct", "default");
        let Ok(rx_sock) = sock.try_clone() else { return };
        let rx_stop = stop.clone();
        let rx_shared = shared.clone();
        let Ok(rx_thread) = thread::Builder::new().spawn(move || {
            let mut buf = vec![0u8; 32 * 1024];
            let mut idle = 0u32;
            while idle < 120
                && !rx_stop.load(Ordering::Acquire)
                && rx_shared.running.load(Ordering::Acquire)
            {
                match rx_sock.recv(&mut buf) {
                    Ok(n) if n > 0 => {
                        idle = 0;
                        if matches!(
                            tx_in.try_send(buf[..n].to_vec()),
                            Err(mpsc::TrySendError::Disconnected(_))
                        ) {
                            break;
                        }
                    }
                    Err(e)
                        if e.kind() == io::ErrorKind::WouldBlock
                            || e.kind() == io::ErrorKind::TimedOut =>
                    {
                        idle += 1;
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    _ => break,
                }
            }
        }) else {
            return;
        };
        let mut seen = false;
        while let Ok(pkt) = rx_out.recv() {
            if stop.load(Ordering::Acquire) || !shared.running.load(Ordering::Acquire) {
                break;
            }
            if !seen {
                seen = true;
                if dpi_enabled && is_voice_handshake(&pkt) {
                    for _ in 0..DECOY_REPEATS {
                        let _ = sock.send(DECOY_QUIC);
                    }
                }
            }
            if sock.send(&pkt).is_err() {
                break;
            }
        }
        stop.store(true, Ordering::Release);
        let _ = rx_thread.join();
    });
}

fn tls_sniff_target(buf: &[u8]) -> usize {
    if buf.first() == Some(&0x16) {
        if buf.len() < 5 {
            return MAX_SNIFF_OTHER;
        }
        if buf[1] == 0x03 {
            let rec_len = u16::from_be_bytes([buf[3], buf[4]]) as usize;
            return (5 + rec_len).clamp(MAX_SNIFF_OTHER, MAX_TLS_SNIFF);
        }
    }
    MAX_SNIFF_OTHER
}

fn extract_ipv6_answers(resp: &[u8]) -> Vec<Ipv6Addr> {
    let mut out = Vec::new();
    if resp.len() < 12 || rcode(resp) != 0 {
        return out;
    }
    let qdcount = u16::from_be_bytes([resp[4], resp[5]]) as usize;
    let ancount = u16::from_be_bytes([resp[6], resp[7]]) as usize;
    let mut off = 12;
    for _ in 0..qdcount {
        let Ok((_, next)) = read_name(resp, off) else { return out };
        if next.checked_add(4).is_none_or(|e| e > resp.len()) {
            return out;
        }
        off = next + 4;
    }
    for _ in 0..ancount {
        let Ok((_, next)) = read_name(resp, off) else { break };
        if next.checked_add(10).is_none_or(|e| e > resp.len()) {
            break;
        }
        let rtype = u16::from_be_bytes([resp[next], resp[next + 1]]);
        let rdlen = u16::from_be_bytes([resp[next + 8], resp[next + 9]]) as usize;
        let rdata_off = next + 10;
        let Some(rdata_end) = rdata_off.checked_add(rdlen) else { break };
        if rdata_end > resp.len() {
            break;
        }
        if rtype == TYPE_AAAA && rdlen == 16 {
            if let Ok(octets) = <[u8; 16]>::try_from(&resp[rdata_off..rdata_end]) {
                out.push(Ipv6Addr::from(octets));
            }
        }
        off = rdata_end;
    }
    out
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
            if pkt.len() < 20 {
                return None;
            }
            let frag_offset = u16::from_be_bytes([pkt[6], pkt[7]]) & 0x1FFF;
            if frag_offset != 0 {
                return None;
            }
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
            let frag_flags_off = u16::from_be_bytes([pkt[6], pkt[7]]) & 0x3FFF;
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
            if frag_flags_off == 0 {
                recalc_l4_checksum_v4(pkt, ihl, proto);
            }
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
    if pkt.len() < 20 || ihl < 20 {
        return;
    }
    let total_len = u16::from_be_bytes([pkt[2], pkt[3]]) as usize;
    if total_len < ihl || total_len > pkt.len() {
        return;
    }
    let l4_len = total_len - ihl;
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
    pseudo.extend_from_slice(&pkt[ihl..total_len]);
    let mut c = internet_checksum(&pseudo);
    if proto == 17 && c == 0 {
        c = 0xFFFF;
    }
    pkt[csum_off..csum_off + 2].copy_from_slice(&c.to_be_bytes());
}

fn recalc_l4_checksum_v6(pkt: &mut [u8], proto: u8) {
    if pkt.len() < 40 {
        return;
    }
    let payload_len = u16::from_be_bytes([pkt[4], pkt[5]]) as usize;
    let Some(total_len) = 40usize.checked_add(payload_len) else {
        return;
    };
    if total_len > pkt.len() {
        return;
    }
    let l4_len = payload_len;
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
    pseudo.extend_from_slice(&pkt[40..total_len]);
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
