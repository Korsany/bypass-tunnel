//! Port of core/pkg/doh (resolver.go, aidns.go, aiplain.go).
//! Uses the minimal pure-Rust HTTP/1.1 + rustls client in `crate::http`.

use crate::doh::{
    build_a_query, cname_only_miss, empty_answer, extract_first_ipv4, extract_ipv4_answers,
    parse_question, rcode, servfail, CacheKey, DnsCache, TYPE_A, TYPE_AAAA,
};
use crate::http::{parse_url, request};
use crate::net::{connect_udp_protected, ProtectFn};
use serde::Serialize;
use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const MAX_DNS_WORKERS: usize = 32;
const MAX_PROBE_CONCURRENCY: usize = 4;

struct WorkerSlot {
    counter: Arc<AtomicUsize>,
}

impl WorkerSlot {
    fn try_acquire(counter: &Arc<AtomicUsize>, max: usize) -> Option<Self> {
        let mut cur = counter.load(Ordering::Relaxed);
        loop {
            if cur >= max {
                return None;
            }
            match counter.compare_exchange_weak(cur, cur + 1, Ordering::AcqRel, Ordering::Relaxed) {
                Ok(_) => {
                    return Some(Self {
                        counter: Arc::clone(counter),
                    });
                }
                Err(actual) => cur = actual,
            }
        }
    }
}

impl Drop for WorkerSlot {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
    }
}

fn random_txid() -> u16 {
    let mut b = [0u8; 2];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        if f.read_exact(&mut b).is_ok() {
            return u16::from_ne_bytes(b);
        }
    }
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let c = COUNTER.fetch_add(1, Ordering::Relaxed);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mixed = t.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ c.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    (mixed ^ (mixed >> 32)) as u16
}

pub const DEFAULT_ENDPOINTS: &[&str] = &[
    "https://1.1.1.1/dns-query",
    "https://1.0.0.1/dns-query",
    "https://cloudflare-dns.com/dns-query",
    "https://dns.google/dns-query",
];

pub const GEOHIDE_PLAIN_SERVERS: &[&str] = &["37.221.93.141:53", "37.221.93.128:53"];

pub const DEFAULT_AI_PROBE_HOSTS: &[&str] = &[
    "chatgpt.com",
    "claude.ai",
    "gemini.google.com",
    "geminiweb-pa.clients6.google.com",
    "cloudcode-pa.googleapis.com",
    "daily-cloudcode-pa.googleapis.com",
    "antigravity-unleash.goog",
    "aicode.googleapis.com",
];

#[derive(Debug, Clone, Serialize)]
pub struct AiDnsProvider {
    pub id: &'static str,
    pub endpoint: &'static str,
}

pub const DEFAULT_AI_PROVIDERS: &[AiDnsProvider] = &[
    AiDnsProvider { id: "geohide", endpoint: "https://eu.geohide.ru/dns-query" },
    AiDnsProvider { id: "bezmezhau", endpoint: "https://sync.bezmezhau.com/dns-query" },
    AiDnsProvider { id: "geodema", endpoint: "https://dns.geodema.love/dns-query" },
    AiDnsProvider { id: "malw", endpoint: "https://dns.malw.link/dns-query" },
    AiDnsProvider { id: "comss", endpoint: "https://dns.comss.one/dns-query" },
];

const REGION_BLOCK_MARKERS: &[&str] = &[
    "not available in your country",
    "not available in your region",
    "unsupported_country_region_territory",
    "unsupported country",
    "country is not supported",
    "region is not supported",
    "service is not available in your",
    "access denied from your country",
    "geo-restricted",
    "geoblocked",
];

fn resolve_pinned_ip(host: &str) -> Option<IpAddr> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Some(ip);
    }
    match host.to_ascii_lowercase().as_str() {
        "cloudflare-dns.com" => "1.1.1.1".parse().ok(),
        "dns.google" => "8.8.8.8".parse().ok(),
        "dns.quad9.net" => "9.9.9.9".parse().ok(),
        _ => None,
    }
}

#[derive(Clone)]
pub struct ResolverConfig {
    pub endpoints: Vec<String>,
    pub fallbacks: Vec<String>,
    pub timeout: Duration,
    pub min_ttl: Duration,
    pub max_ttl: Duration,
    pub cache_size: usize,
    pub filter_aaaa: String,
    pub no_fallback: bool,
    pub protect: Option<ProtectFn>,
}

impl Default for ResolverConfig {
    fn default() -> Self {
        Self {
            endpoints: DEFAULT_ENDPOINTS.iter().map(|s| (*s).to_string()).collect(),
            fallbacks: vec!["1.1.1.1".into(), "8.8.8.8".into()],
            timeout: Duration::from_secs(4),
            min_ttl: Duration::from_secs(30),
            max_ttl: Duration::from_secs(600),
            cache_size: 8192,
            filter_aaaa: "auto".into(),
            no_fallback: false,
            protect: None,
        }
    }
}

struct EndpointState {
    failures: u32,
    blocked_until: Option<Instant>,
    latency: Duration,
}

struct Endpoint {
    raw_url: String,
    pinned_ip: Option<IpAddr>,
    timeout: Duration,
    protect: Option<ProtectFn>,
    state: Mutex<EndpointState>,
}

impl Endpoint {
    fn penalty_and_blocked(&self, now: Instant) -> (f64, bool) {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(until) = st.blocked_until {
            if now < until {
                return (1e9 + (until - now).as_secs_f64(), true);
            }
        }
        ((st.failures as f64) * 100.0 + st.latency.as_secs_f64(), false)
    }

    fn record_success(&self, latency: Duration) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.latency = latency;
        st.failures = 0;
        st.blocked_until = None;
    }

    fn record_failure(&self) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.failures = st.failures.saturating_add(1);
        let shift = st.failures.saturating_sub(1).min(6);
        let backoff = Duration::from_secs((5u64 << shift).min(300));
        st.blocked_until = Some(Instant::now() + backoff);
    }

    fn query(&self, payload: &[u8]) -> Result<Vec<u8>, String> {
        let started = Instant::now();
        let headers = [
            ("Content-Type", "application/dns-message"),
            ("Accept", "application/dns-message"),
            ("User-Agent", "bypass-tunnel-doh/1.0"),
        ];
        let resp = match request(
            "POST",
            &self.raw_url,
            self.pinned_ip,
            &headers,
            payload,
            self.timeout,
            64 * 1024,
            self.protect.as_ref(),
        ) {
            Ok(r) => r,
            Err(e) => {
                self.record_failure();
                return Err(e);
            }
        };
        if resp.status != 200 {
            self.record_failure();
            return Err(format!("HTTP {} from {}", resp.status, self.raw_url));
        }
        if resp.body.len() < 12 {
            self.record_failure();
            return Err("short DoH reply".into());
        }
        let rc = rcode(&resp.body);
        if rc == 2 || rc == 5 {
            self.record_failure();
            return Err(format!("DNS rcode {rc} from {}", self.raw_url));
        }
        self.record_success(started.elapsed());
        Ok(resp.body)
    }
}

struct ServerState {
    lifecycle: Mutex<()>,
    running: AtomicBool,
    listen: Mutex<String>,
    threads: Mutex<Vec<JoinHandle<()>>>,
    active_workers: Arc<AtomicUsize>,
}

pub struct Resolver {
    cfg: ResolverConfig,
    cache: DnsCache,
    endpoints: Vec<Arc<Endpoint>>,
    server: ServerState,
}

impl Resolver {
    pub fn new(mut cfg: ResolverConfig) -> Result<Arc<Self>, String> {
        if cfg.endpoints.is_empty() {
            cfg.endpoints = DEFAULT_ENDPOINTS.iter().map(|s| (*s).to_string()).collect();
        }
        if cfg.no_fallback {
            cfg.fallbacks.clear();
        } else if cfg.fallbacks.is_empty() {
            cfg.fallbacks = vec!["1.1.1.1".into(), "8.8.8.8".into()];
        }
        if cfg.timeout.is_zero() {
            cfg.timeout = Duration::from_secs(4);
        }
        if cfg.min_ttl.is_zero() {
            cfg.min_ttl = Duration::from_secs(30);
        }
        if cfg.max_ttl.is_zero() {
            cfg.max_ttl = Duration::from_secs(600);
        }
        if cfg.min_ttl > cfg.max_ttl {
            std::mem::swap(&mut cfg.min_ttl, &mut cfg.max_ttl);
        }
        if cfg.cache_size == 0 {
            cfg.cache_size = 8192;
        }
        if cfg.filter_aaaa.is_empty() {
            cfg.filter_aaaa = "auto".into();
        }

        let mut eps = Vec::with_capacity(cfg.endpoints.len());
        for raw in &cfg.endpoints {
            let trimmed = raw.trim();
            let Ok(parsed) = parse_url(trimmed) else { continue };
            if !parsed.https {
                continue;
            }
            eps.push(Arc::new(Endpoint {
                raw_url: trimmed.to_string(),
                pinned_ip: resolve_pinned_ip(&parsed.host),
                timeout: cfg.timeout,
                protect: cfg.protect.clone(),
                state: Mutex::new(EndpointState {
                    failures: 0,
                    blocked_until: None,
                    latency: Duration::ZERO,
                }),
            }));
        }
        if eps.is_empty() {
            return Err("no valid DoH HTTPS endpoints configured".into());
        }

        Ok(Arc::new(Self {
            cache: DnsCache::new(cfg.cache_size),
            endpoints: eps,
            cfg,
            server: ServerState {
                lifecycle: Mutex::new(()),
                running: AtomicBool::new(false),
                listen: Mutex::new(String::new()),
                threads: Mutex::new(Vec::new()),
                active_workers: Arc::new(AtomicUsize::new(0)),
            },
        }))
    }

    pub fn clear_cache(&self) {
        self.cache.clear();
    }

    fn should_filter_aaaa(&self) -> bool {
        matches!(
            self.cfg.filter_aaaa.to_ascii_lowercase().as_str(),
            "on" | "true" | "1" | "yes"
        )
    }

    pub fn resolve(&self, query: &[u8]) -> Result<Vec<u8>, String> {
        if query.len() < 12 {
            return Err("short DNS query".into());
        }
        let q = parse_question(query).ok();
        if let Some(ref q) = q {
            if q.qtype == TYPE_AAAA && self.should_filter_aaaa() {
                return empty_answer(query, q.end).ok_or_else(|| "empty_answer failed".into());
            }
        }
        let key = q.as_ref().map(|q| CacheKey {
            name: q.name.clone(),
            qtype: q.qtype,
            qcls: q.qcls,
        });
        if let Some(ref k) = key {
            if let Some(mut cached) = self.cache.get(k) {
                if cached.len() >= 12 {
                    cached[0] = query[0];
                    cached[1] = query[1];
                    return Ok(cached);
                }
            }
        }

        let now = Instant::now();
        let mut ordered: Vec<(Arc<Endpoint>, f64, bool)> = self
            .endpoints
            .iter()
            .map(|ep| {
                let (pen, blocked) = ep.penalty_and_blocked(now);
                (Arc::clone(ep), pen, blocked)
            })
            .collect();
        ordered.sort_by(|a, b| a.1.total_cmp(&b.1));
        let all_blocked = !ordered.is_empty() && ordered.iter().all(|(_, _, blocked)| *blocked);
        let mut tried_half_open = false;

        let mut incomplete: Option<Vec<u8>> = None;
        for (ep, _, blocked) in ordered {
            if blocked {
                if all_blocked && !tried_half_open {
                    tried_half_open = true;
                } else {
                    continue;
                }
            }
            let Ok(resp) = ep.query(query) else { continue };
            if resp.len() < 12 || resp[0] != query[0] || resp[1] != query[1] {
                continue;
            }
            let is_qr = (resp[2] & 0x80) != 0;
            let is_tc = (resp[2] & 0x02) != 0;
            if !is_qr {
                continue;
            }
            let rc = rcode(&resp);
            if rc == 2 || rc == 5 {
                continue;
            }
            if let Some(ref q) = q {
                if cname_only_miss(&resp, q.qtype) {
                    if incomplete.is_none() {
                        incomplete = Some(resp);
                    }
                    continue;
                }
            }
            if let Some(k) = key {
                if is_qr && !is_tc {
                    let raw_ttl = crate::doh::min_ttl_opt(&resp);
                    if raw_ttl != Some(0) {
                        let ttl = if rc == 3 || rc == 1 || rc == 4 {
                            let neg_cap = self.cfg.max_ttl.min(Duration::from_secs(30));
                            let neg_min = self.cfg.min_ttl.min(neg_cap);
                            let ttl_s = raw_ttl.unwrap_or(15) as u64;
                            Duration::from_secs(ttl_s).max(neg_min).min(neg_cap)
                        } else {
                            let ttl_s = raw_ttl.unwrap_or(60) as u64;
                            Duration::from_secs(ttl_s)
                                .max(self.cfg.min_ttl)
                                .min(self.cfg.max_ttl)
                        };
                        self.cache.put(k, &resp, ttl);
                    }
                }
            }
            return Ok(resp);
        }

        if let Some(inc) = incomplete {
            if let Some(k) = key {
                let is_qr = (inc[2] & 0x80) != 0;
                let is_tc = (inc[2] & 0x02) != 0;
                if is_qr && !is_tc {
                    self.cache.put(k, &inc, self.cfg.min_ttl);
                }
            }
            return Ok(inc);
        }

        for server in &self.cfg.fallbacks {
            if let Ok(resp) = self.plain_udp_query(server, query) {
                if resp.len() >= 12
                    && resp[0] == query[0]
                    && resp[1] == query[1]
                    && (resp[2] & 0x80) != 0
                {
                    return Ok(resp);
                }
            }
        }
        Err("all DoH and fallback upstreams failed".into())
    }

    fn lookup_ipv4s(&self, host: &str) -> Result<Vec<String>, String> {
        if let Ok(ip) = host.parse::<IpAddr>() {
            return Ok(vec![ip.to_string()]);
        }
        let query = build_a_query(random_txid(), host);
        if query.is_empty() {
            return Err(format!("invalid domain name: {host}"));
        }
        let resp = self.resolve(&query)?;
        let ips: Vec<String> = extract_ipv4_answers(&resp)
            .into_iter()
            .map(|ip| ip.to_string())
            .collect();
        if ips.is_empty() {
            return Err(format!("no A record for {host}"));
        }
        Ok(ips)
    }

    pub fn lookup_ipv4(&self, host: &str) -> Result<String, String> {
        self.lookup_ipv4s(host)?
            .into_iter()
            .next()
            .ok_or_else(|| format!("no A record for {host}"))
    }

    fn plain_udp_query(&self, server: &str, query: &[u8]) -> Result<Vec<u8>, String> {
        let addr: SocketAddr = if let Ok(ip) = server.parse::<IpAddr>() {
            SocketAddr::new(ip, 53)
        } else {
            server
                .parse::<SocketAddr>()
                .map_err(|e| format!("bad fallback DNS {server}: {e}"))?
        };
        let sock = connect_udp_protected(addr, Duration::from_secs(2), self.cfg.protect.as_ref())
            .map_err(|e| e.to_string())?;
        sock.send(query).map_err(|e| e.to_string())?;
        let mut buf = [0u8; 4096];
        let n = sock.recv(&mut buf).map_err(|e| e.to_string())?;
        Ok(buf[..n].to_vec())
    }

    pub fn start_server(self: &Arc<Self>, listen_addr: &str) -> Result<String, String> {
        let _guard = self.server.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
        let addr = if listen_addr.is_empty() {
            "127.0.0.1:5335"
        } else {
            listen_addr
        };
        if self.server.running.load(Ordering::Acquire) {
            return Ok(self.server.listen.lock().unwrap_or_else(|e| e.into_inner()).clone());
        }

        let udp = UdpSocket::bind(addr).map_err(|e| format!("bind udp {addr}: {e}"))?;
        let actual = udp.local_addr().map_err(|e| e.to_string())?;
        udp.set_read_timeout(Some(Duration::from_millis(250)))
            .map_err(|e| e.to_string())?;
        let udp = Arc::new(udp);
        let tcp = TcpListener::bind(actual).map_err(|e| format!("bind tcp {actual}: {e}"))?;
        tcp.set_nonblocking(true).map_err(|e| e.to_string())?;

        let actual_s = actual.to_string();
        *self.server.listen.lock().unwrap_or_else(|e| e.into_inner()) = actual_s.clone();
        self.server.running.store(true, Ordering::Release);

        let me_udp = self.clone();
        let udp_thread = thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while me_udp.server.running.load(Ordering::Acquire) {
                match udp.recv_from(&mut buf) {
                    Ok((n, src)) => {
                        let Some(slot) =
                            WorkerSlot::try_acquire(&me_udp.server.active_workers, MAX_DNS_WORKERS)
                        else {
                            continue;
                        };
                        let q = buf[..n].to_vec();
                        let r = me_udp.clone();
                        let sock = Arc::clone(&udp);
                        thread::spawn(move || {
                            let _slot = slot;
                            let resp = r
                                .resolve(&q)
                                .ok()
                                .filter(|b| !b.is_empty())
                                .or_else(|| servfail(&q));
                            if let Some(bytes) = resp {
                                let _ = sock.send_to(&bytes, src);
                            }
                        });
                    }
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            || e.kind() == std::io::ErrorKind::TimedOut
                            || e.kind() == std::io::ErrorKind::Interrupted =>
                    {
                        continue;
                    }
                    Err(_) => break,
                }
            }
        });

        let me_tcp = self.clone();
        let tcp_thread = thread::spawn(move || {
            while me_tcp.server.running.load(Ordering::Acquire) {
                match tcp.accept() {
                    Ok((stream, _)) => {
                        let Some(slot) =
                            WorkerSlot::try_acquire(&me_tcp.server.active_workers, MAX_DNS_WORKERS)
                        else {
                            drop(stream);
                            continue;
                        };
                        let r = me_tcp.clone();
                        thread::spawn(move || {
                            let _slot = slot;
                            handle_tcp_dns(&r, stream);
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                        continue;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(50));
                    }
                    Err(_) => break,
                }
            }
        });

        let mut threads = self.server.threads.lock().unwrap_or_else(|e| e.into_inner());
        threads.push(udp_thread);
        threads.push(tcp_thread);
        Ok(actual_s)
    }

    pub fn stop(&self) {
        let _guard = self.server.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
        if !self.server.running.swap(false, Ordering::AcqRel) {
            return;
        }
        let threads: Vec<_> = self
            .server
            .threads
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
            .collect();
        for t in threads {
            let _ = t.join();
        }
        self.server.listen.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    pub fn is_running(&self) -> bool {
        self.server.running.load(Ordering::Acquire)
    }
}

fn handle_tcp_dns(resolver: &Resolver, mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let mut len_buf = [0u8; 2];
    if stream.read_exact(&mut len_buf).is_err() {
        return;
    }
    let qlen = u16::from_be_bytes(len_buf) as usize;
    if qlen == 0 {
        return;
    }
    let mut query = vec![0u8; qlen];
    if stream.read_exact(&mut query).is_err() {
        return;
    }
    let mut resp = resolver
        .resolve(&query)
        .ok()
        .filter(|b| !b.is_empty())
        .or_else(|| servfail(&query));
    if let Some(ref bytes) = resp {
        if bytes.len() > u16::MAX as usize {
            resp = servfail(&query);
        }
    }
    if let Some(bytes) = resp {
        if let Ok(len) = u16::try_from(bytes.len()) {
            let len_out = len.to_be_bytes();
            let _ = stream.write_all(&len_out);
            let _ = stream.write_all(&bytes);
        }
    }
}

pub fn is_explicit_region_block(status_code: u16, body: &str) -> bool {
    let lower = body.to_lowercase();
    if lower.contains("cf-browser-verification")
        || lower.contains("just a moment")
        || lower.contains("__cf_chl")
    {
        return false;
    }
    if status_code == 451 {
        return true;
    }
    REGION_BLOCK_MARKERS.iter().any(|m| lower.contains(m))
}

fn check_region_block(host: &str, ip: &str, protect: Option<&ProtectFn>) -> Result<bool, String> {
    let pinned: IpAddr = ip.parse().map_err(|e| format!("bad ip {ip}: {e}"))?;
    let url = format!("https://{host}/");
    let headers = [("User-Agent", "Mozilla/5.0 (Linux; Android 14) BypassTunnel/1.1")];
    let resp = request(
        "GET",
        &url,
        Some(pinned),
        &headers,
        &[],
        Duration::from_secs(5),
        64 * 1024,
        protect,
    )?;
    let body = String::from_utf8_lossy(&resp.body);
    Ok(is_explicit_region_block(resp.status, &body))
}

fn same_ip_set(a: &[String], b: &[String]) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let set: HashSet<&str> = b.iter().map(String::as_str).collect();
    a.iter().any(|ip| set.contains(ip.as_str()))
}

pub struct AiSwitcher {
    providers: &'static [AiDnsProvider],
    resolvers: Vec<Option<Arc<Resolver>>>,
    ref_resolver: Option<Arc<Resolver>>,
    active_idx: Mutex<(usize, u64)>,
    protect: Option<ProtectFn>,
}

impl AiSwitcher {
    pub fn new(protect: Option<ProtectFn>) -> Self {
        let ref_resolver = Resolver::new(ResolverConfig {
            endpoints: vec!["https://1.1.1.1/dns-query".into()],
            timeout: Duration::from_millis(1200),
            no_fallback: true,
            protect: protect.clone(),
            ..Default::default()
        })
        .ok();
        let resolvers = DEFAULT_AI_PROVIDERS
            .iter()
            .map(|p| {
                Resolver::new(ResolverConfig {
                    endpoints: vec![p.endpoint.to_string()],
                    no_fallback: true,
                    protect: protect.clone(),
                    ..Default::default()
                })
                .ok()
            })
            .collect();
        Self {
            providers: DEFAULT_AI_PROVIDERS,
            resolvers,
            ref_resolver,
            active_idx: Mutex::new((0, 0)),
            protect,
        }
    }

    pub fn active_provider_id(&self) -> &'static str {
        let idx = self.active_idx.lock().unwrap_or_else(|e| e.into_inner()).0;
        self.providers.get(idx).map(|p| p.id).unwrap_or("")
    }

    pub fn set_preferred_provider(&self, id: &str) {
        let id = id.trim();
        let mut active = self.active_idx.lock().unwrap_or_else(|e| e.into_inner());
        if id.is_empty() {
            active.0 = 0;
            active.1 = active.1.wrapping_add(1);
            return;
        }
        if let Some((i, _)) = self.providers.iter().enumerate().find(|(_, p)| p.id == id) {
            active.0 = i;
            active.1 = active.1.wrapping_add(1);
        }
    }

    pub fn clear_cache(&self) {
        for r in self.resolvers.iter().flatten() {
            r.clear_cache();
        }
        if let Some(ref r) = self.ref_resolver {
            r.clear_cache();
        }
    }

    fn reference_ipv4s(&self, host: &str) -> Vec<String> {
        let Some(ref r) = self.ref_resolver else {
            return Vec::new();
        };
        if host.is_empty() {
            return Vec::new();
        }
        r.lookup_ipv4s(host).unwrap_or_default()
    }

    pub fn resolve(&self, query: &[u8]) -> Result<Vec<u8>, String> {
        let (start, start_gen) = *self.active_idx.lock().unwrap_or_else(|e| e.into_inner());
        let n = self.providers.len();
        let q = parse_question(query).ok();
        let is_a = q.as_ref().is_some_and(|q| q.qtype == TYPE_A);
        let ref_ips = match q.as_ref() {
            Some(q) if q.qtype == TYPE_A => self.reference_ipv4s(&q.name),
            _ => Vec::new(),
        };

        let mut passthrough: Option<(usize, Vec<u8>)> = None;
        let mut fallback_resp: Option<Vec<u8>> = None;
        let mut last_err = String::from("all AI DNS providers failed");

        for offset in 0..n {
            let idx = (start + offset) % n;
            let Some(ref r) = self.resolvers[idx] else {
                continue;
            };
            match r.resolve(query) {
                Ok(resp) if resp.len() >= 12 => {
                    if (resp[2] & 0x80) == 0 {
                        continue;
                    }
                    let rc = rcode(&resp);
                    if rc != 0 {
                        if rc != 2 && rc != 5 && fallback_resp.is_none() {
                            fallback_resp = Some(resp);
                        }
                        continue;
                    }
                    if is_a {
                        let got: Vec<String> = extract_ipv4_answers(&resp)
                            .into_iter()
                            .map(|ip| ip.to_string())
                            .collect();
                        if got.is_empty() {
                            if fallback_resp.is_none() {
                                fallback_resp = Some(resp);
                            }
                            continue;
                        }
                        if !ref_ips.is_empty() && same_ip_set(&got, &ref_ips) {
                            if passthrough.is_none() {
                                passthrough = Some((idx, resp));
                            }
                            continue;
                        }
                    }
                    if offset != 0 {
                        let mut active = self.active_idx.lock().unwrap_or_else(|e| e.into_inner());
                        if active.1 == start_gen {
                            active.0 = idx;
                        }
                    }
                    return Ok(resp);
                }
                Ok(_) => {}
                Err(e) => last_err = e,
            }
        }
        if let Some((idx, resp)) = passthrough {
            if idx != start {
                let mut active = self.active_idx.lock().unwrap_or_else(|e| e.into_inner());
                if active.1 == start_gen {
                    active.0 = idx;
                }
            }
            return Ok(resp);
        }
        if let Some(resp) = fallback_resp {
            return Ok(resp);
        }
        Err(last_err)
    }

    pub fn stop(&self) {
        for r in self.resolvers.iter().flatten() {
            r.stop();
        }
        if let Some(ref r) = self.ref_resolver {
            r.stop();
        }
    }

    pub fn select_best_provider_json(&self, test_domain: &str) -> String {
        let domain = if test_domain.trim().is_empty() {
            "chatgpt.com"
        } else {
            test_domain.trim()
        };

        #[derive(Serialize)]
        struct Res {
            id: &'static str,
            endpoint: &'static str,
            ok: bool,
            substituted: bool,
            latency_ms: u64,
            #[serde(skip_serializing_if = "std::ops::Not::not")]
            region_blocked: bool,
            #[serde(skip_serializing_if = "String::is_empty")]
            error: String,
        }
        #[derive(Serialize)]
        struct Payload {
            active: String,
            results: Vec<Res>,
        }

        let start_gen = self.active_idx.lock().unwrap_or_else(|e| e.into_inner()).1;
        let ref_ips = self.reference_ipv4s(domain);
        let mut results = Vec::with_capacity(self.providers.len());
        let mut selected: Option<(usize, &'static str)> = None;
        let mut fallback: Option<(usize, &'static str)> = None;

        for (i, p) in self.providers.iter().enumerate() {
            let mut res = Res {
                id: p.id,
                endpoint: p.endpoint,
                ok: false,
                substituted: false,
                latency_ms: 0,
                region_blocked: false,
                error: String::new(),
            };
            let Some(ref r) = self.resolvers[i] else {
                res.error = "init failed".into();
                results.push(res);
                continue;
            };
            let t0 = Instant::now();
            let ips = match r.lookup_ipv4s(domain) {
                Ok(ips) => ips,
                Err(e) => {
                    res.latency_ms = t0.elapsed().as_millis() as u64;
                    res.error = e;
                    results.push(res);
                    continue;
                }
            };
            res.latency_ms = t0.elapsed().as_millis() as u64;
            res.substituted = !ref_ips.is_empty() && !same_ip_set(&ips, &ref_ips);
            let Some(ip) = ips.first() else {
                res.error = "no A record".into();
                results.push(res);
                continue;
            };

            match check_region_block(domain, ip, self.protect.as_ref()) {
                Ok(true) => {
                    res.region_blocked = true;
                    res.error = "region blocked".into();
                }
                Err(e) => {
                    res.error = e;
                    if fallback.is_none() && res.substituted {
                        fallback = Some((i, p.id));
                    }
                }
                Ok(false) => {
                    res.ok = true;
                    if res.substituted && selected.is_none() {
                        selected = Some((i, p.id));
                    } else if fallback.is_none() {
                        fallback = Some((i, p.id));
                    }
                }
            }
            results.push(res);
        }

        let chosen = selected.or(fallback);
        let active_str = if let Some((idx, id)) = chosen {
            let mut active = self.active_idx.lock().unwrap_or_else(|e| e.into_inner());
            if active.1 == start_gen {
                active.0 = idx;
                id.to_string()
            } else {
                self.providers
                    .get(active.0)
                    .map(|p| p.id.to_string())
                    .unwrap_or_default()
            }
        } else {
            String::new()
        };
        serde_json::to_string(&Payload { active: active_str, results }).unwrap_or_else(|_| "{}".into())
    }

    pub fn probe_ai_hosts_json(&self, hosts: &[String]) -> String {
        let targets: Vec<String> = if hosts.is_empty() {
            DEFAULT_AI_PROBE_HOSTS.iter().map(|s| (*s).to_string()).collect()
        } else {
            hosts.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
        };

        #[derive(Serialize)]
        struct HostRes {
            host: String,
            ok: bool,
            #[serde(skip_serializing_if = "String::is_empty")]
            provider: String,
            #[serde(skip_serializing_if = "String::is_empty")]
            ip: String,
            #[serde(skip_serializing_if = "String::is_empty")]
            ref_ip: String,
            substituted: bool,
            latency_ms: u64,
            #[serde(skip_serializing_if = "std::ops::Not::not")]
            region_blocked: bool,
            #[serde(skip_serializing_if = "String::is_empty")]
            error: String,
        }
        #[derive(Serialize)]
        struct Payload {
            results: Vec<HostRes>,
        }

        let results: Vec<HostRes> = if targets.is_empty() {
            Vec::new()
        } else {
            let worker_count = targets.len().min(MAX_PROBE_CONCURRENCY).max(1);
            let next_idx = AtomicUsize::new(0);
            let slots: Vec<Mutex<Option<HostRes>>> =
                (0..targets.len()).map(|_| Mutex::new(None)).collect();
            thread::scope(|scope| {
                for _ in 0..worker_count {
                    let targets = &targets;
                    let next_idx = &next_idx;
                    let slots = &slots;
                    scope.spawn(move || loop {
                        let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                        if idx >= targets.len() {
                            break;
                        }
                        let host = &targets[idx];
                        let t0 = Instant::now();
                        let ref_ips = self.reference_ipv4s(host);
                        let mut res = HostRes {
                            host: host.clone(),
                            ok: false,
                            provider: String::new(),
                            ip: String::new(),
                            ref_ip: ref_ips.first().cloned().unwrap_or_default(),
                            substituted: false,
                            latency_ms: 0,
                            region_blocked: false,
                            error: String::new(),
                        };

                        let mut picked: Option<(&'static str, String)> = None;
                        let mut passthrough: Option<(&'static str, String)> = None;
                        let mut last_err = String::new();

                        for (i, p) in self.providers.iter().enumerate() {
                            let Some(ref r) = self.resolvers[i] else { continue };
                            match r.lookup_ipv4s(host) {
                                Ok(ips) if !ips.is_empty() => {
                                    let first_ip = ips[0].clone();
                                    if !ref_ips.is_empty() && same_ip_set(&ips, &ref_ips) {
                                        if passthrough.is_none() {
                                            passthrough = Some((p.id, first_ip));
                                        }
                                        continue;
                                    }
                                    res.substituted = !ref_ips.is_empty();
                                    picked = Some((p.id, first_ip));
                                    break;
                                }
                                Ok(_) => {}
                                Err(e) => last_err = e,
                            }
                        }

                        let chosen = picked.or(passthrough);
                        res.latency_ms = t0.elapsed().as_millis() as u64;
                        let Some((prov, ip)) = chosen else {
                            res.error = if last_err.is_empty() {
                                "no DNS answer".into()
                            } else {
                                last_err
                            };
                            *slots[idx].lock().unwrap_or_else(|e| e.into_inner()) = Some(res);
                            continue;
                        };
                        res.provider = prov.to_string();
                        res.ip = ip.clone();
                        match check_region_block(host, &ip, self.protect.as_ref()) {
                            Ok(true) => {
                                res.region_blocked = true;
                                res.error = "region blocked".into();
                            }
                            Err(e) => res.error = e,
                            Ok(false) => res.ok = true,
                        }
                        res.latency_ms = t0.elapsed().as_millis() as u64;
                        *slots[idx].lock().unwrap_or_else(|e| e.into_inner()) = Some(res);
                    });
                }
            });
            slots
                .into_iter()
                .filter_map(|m| m.into_inner().unwrap_or_else(|e| e.into_inner()))
                .collect()
        };

        serde_json::to_string(&Payload { results }).unwrap_or_else(|_| "{}".into())
    }
}

pub fn plain_then_doh<D, F, N>(
    query: &[u8],
    servers: &[&str],
    mut exchange_udp: D,
    fallback: F,
    mut note: N,
) -> Result<Vec<u8>, String>
where
    D: FnMut(SocketAddr, &[u8]) -> Result<Vec<u8>, String>,
    F: FnOnce(&[u8]) -> Result<Vec<u8>, String>,
    N: FnMut(&str, &str, &str),
{
    let (domain, qtype) = parse_question(query)
        .map(|q| (q.name, q.qtype))
        .unwrap_or_else(|_| (String::new(), 0));

    for server in servers {
        let addr: SocketAddr = match server.parse() {
            Ok(a) => a,
            Err(e) => {
                note(&domain, server, &format!("type={qtype} error: {e}"));
                continue;
            }
        };
        match exchange_udp(addr, query) {
            Ok(resp)
                if resp.len() >= 12
                    && resp[0] == query[0]
                    && resp[1] == query[1]
                    && (resp[2] & 0x80) != 0
                    && (resp[2] & 0x02) == 0 =>
            {
                let first = extract_first_ipv4(&resp).map(|ip| ip.to_string()).unwrap_or_default();
                let rc = rcode(&resp);
                note(&domain, server, &format!("type={qtype} rcode={rc} ip={first}"));
                let usable_a = first
                    .parse::<std::net::Ipv4Addr>()
                    .is_ok_and(|ip| !ip.is_unspecified() && !ip.is_loopback());
                if rc == 0 && (qtype != TYPE_A || usable_a) {
                    return Ok(resp);
                }
            }
            Ok(_) => {
                note(&domain, server, &format!("type={qtype} error: bad DNS reply"));
            }
            Err(e) => {
                note(&domain, server, &format!("type={qtype} error: {e}"));
            }
        }
    }
    let res = fallback(query);
    match &res {
        Ok(resp) => {
            let first = extract_first_ipv4(resp).map(|ip| ip.to_string()).unwrap_or_default();
            note(&domain, "doh", &format!("type={qtype} rcode={} ip={first}", rcode(resp)));
        }
        Err(e) => note(&domain, "doh", &format!("type={qtype} error: {e}")),
    }
    res
}
