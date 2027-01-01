//! Helpers ported from core/pkg/netstack (sniff.go, dnscache.go, traffic.go, logger.go, voice.go).

use crate::doh::read_name;
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const DECOY_QUIC: &[u8] = include_bytes!("../../core/pkg/netstack/decoy_quic.bin");
pub const DECOY_REPEATS: usize = 6;

pub fn is_voice_handshake(b: &[u8]) -> bool {
    if b.len() == 74 && b[0] == 0x00 && b[1] == 0x01 && b[2] == 0x00 && b[3] == 70 {
        return true;
    }
    b.len() >= 20 && (b[0] & 0xC0) == 0 && b[4..8] == [0x21, 0x12, 0xA4, 0x42]
}

pub fn sniff_host(data: &[u8]) -> String {
    if data.is_empty() {
        return String::new();
    }
    if let Some(sni) = sniff_tls(data) {
        return sni;
    }
    sniff_http(data).unwrap_or_default()
}

fn sniff_tls(data: &[u8]) -> Option<String> {
    if data.len() < 5 || data[0] != 0x16 || data[1] != 0x03 {
        return None;
    }
    let rec_len = u16::from_be_bytes([data[3], data[4]]) as usize;
    let end = (5 + rec_len).min(data.len());
    let buf = &data[5..end];
    if buf.len() < 4 || buf[0] != 0x01 {
        return None;
    }
    let hs_len = ((buf[1] as usize) << 16) | ((buf[2] as usize) << 8) | (buf[3] as usize);
    let buf = &buf[4..buf.len().min(4 + hs_len)];
    if buf.len() < 35 {
        return None;
    }
    let mut pos = 34;
    let sid_len = *buf.get(pos)? as usize;
    pos += 1 + sid_len;
    if pos + 2 > buf.len() {
        return None;
    }
    let cs_len = u16::from_be_bytes([buf[pos], buf[pos + 1]]) as usize;
    pos += 2 + cs_len;
    let cm_len = *buf.get(pos)? as usize;
    pos += 1 + cm_len;
    if pos + 2 > buf.len() {
        return None;
    }
    let ext_total = u16::from_be_bytes([buf[pos], buf[pos + 1]]) as usize;
    pos += 2;
    let ext_end = (pos + ext_total).min(buf.len());
    while pos + 4 <= ext_end {
        let ext_type = u16::from_be_bytes([buf[pos], buf[pos + 1]]);
        let ext_len = u16::from_be_bytes([buf[pos + 2], buf[pos + 3]]) as usize;
        pos += 4;
        if pos + ext_len > ext_end {
            return None;
        }
        if ext_type == 0x0000 {
            let ext = &buf[pos..pos + ext_len];
            if ext.len() < 2 {
                return None;
            }
            let list_len = (u16::from_be_bytes([ext[0], ext[1]]) as usize).min(ext.len() - 2);
            let mut p = 2;
            while p + 3 <= 2 + list_len {
                let name_type = ext[p];
                let name_len = u16::from_be_bytes([ext[p + 1], ext[p + 2]]) as usize;
                p += 3;
                if p + name_len > 2 + list_len {
                    return None;
                }
                if name_type == 0x00 {
                    let s = String::from_utf8_lossy(&ext[p..p + name_len]).trim().to_ascii_lowercase();
                    return (!s.is_empty()).then_some(s);
                }
                p += name_len;
            }
        }
        pos += ext_len;
    }
    None
}

fn sniff_http(data: &[u8]) -> Option<String> {
    const METHODS: &[&[u8]] = &[
        b"GET ", b"POST ", b"HEAD ", b"PUT ", b"DELETE ", b"OPTIONS ", b"PATCH ", b"CONNECT ",
    ];
    if !METHODS.iter().any(|m| data.starts_with(m)) {
        return None;
    }
    let header_end = data.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(data.len());
    let text = String::from_utf8_lossy(&data[..header_end]);
    for line in text.split("\r\n").skip(1) {
        if line.len() > 5 && line.as_bytes()[..5].eq_ignore_ascii_case(b"host:") {
            let mut host = line[5..].trim();
            if let Some(rest) = host.strip_prefix('[') {
                host = rest.split_once(']').map(|(h, _)| h).unwrap_or(rest);
            } else if let Some((h, _)) = host.split_once(':') {
                host = h;
            }
            let s = host.trim().to_ascii_lowercase();
            return (!s.is_empty()).then_some(s);
        }
    }
    None
}

#[derive(Default)]
struct DnsCacheInner {
    entries: HashMap<IpAddr, (String, Instant)>,
    ai_failed: HashMap<String, Instant>,
    supercell_failed: HashMap<String, Instant>,
    resp_cache: HashMap<(String, u16), (Vec<u8>, Instant)>,
}

#[derive(Default)]
pub struct ReverseDnsCache {
    inner: Mutex<DnsCacheInner>,
}

impl ReverseDnsCache {
    pub fn new() -> Self {
        Self::default()
    }

    fn question_key(pkt: &[u8]) -> Option<(String, u16)> {
        if pkt.len() < 12 || u16::from_be_bytes([pkt[4], pkt[5]]) == 0 {
            return None;
        }
        let (name, next) = read_name(pkt, 12).ok()?;
        if next.checked_add(4).is_none_or(|e| e > pkt.len()) {
            return None;
        }
        let qtype = u16::from_be_bytes([pkt[next], pkt[next + 1]]);
        Some((name.trim_end_matches('.').to_ascii_lowercase(), qtype))
    }

    pub fn get_response(&self, query: &[u8]) -> Option<Vec<u8>> {
        let key = Self::question_key(query)?;
        let now = Instant::now();
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let (payload, exp) = inner.resp_cache.get(&key)?;
        if now > *exp || payload.len() < 12 {
            return None;
        }
        let mut out = payload.clone();
        out[0] = query[0];
        out[1] = query[1];
        Some(out)
    }

    pub fn put_response(&self, query: &[u8], resp: &[u8], ttl: Duration) {
        let Some(key) = Self::question_key(query) else { return };
        if resp.len() < 12 {
            return;
        }
        let ttl = ttl.clamp(Duration::from_secs(15), Duration::from_secs(120));
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.resp_cache.len() >= 1024 && !inner.resp_cache.contains_key(&key) {
            inner.resp_cache.retain(|_, (_, exp)| *exp > now);
            while inner.resp_cache.len() >= 1024 {
                if let Some(evict) = inner
                    .resp_cache
                    .iter()
                    .min_by_key(|(_, (_, exp))| *exp)
                    .map(|(k, _)| k.clone())
                {
                    inner.resp_cache.remove(&evict);
                } else {
                    break;
                }
            }
        }
        inner.resp_cache.insert(key, (resp.to_vec(), now + ttl));
    }

    pub fn record_ip(&self, ip: IpAddr, domain: &str, ttl: Duration) {
        let d = domain.trim().trim_end_matches('.').to_ascii_lowercase();
        if d.is_empty() {
            return;
        }
        let ttl = ttl.clamp(Duration::from_secs(60), Duration::from_secs(600));
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.entries.len() >= 4096 && !inner.entries.contains_key(&ip) {
            inner.entries.retain(|_, (_, exp)| *exp > now);
            while inner.entries.len() >= 4096 {
                if let Some(evict) = inner
                    .entries
                    .iter()
                    .min_by_key(|(_, (_, exp))| *exp)
                    .map(|(k, _)| *k)
                {
                    inner.entries.remove(&evict);
                } else {
                    break;
                }
            }
        }
        inner.entries.insert(ip, (d, now + ttl));
    }

    pub fn lookup_ip(&self, ip: IpAddr) -> String {
        let now = Instant::now();
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner
            .entries
            .get(&ip)
            .filter(|(_, exp)| *exp > now)
            .map(|(d, _)| d.clone())
            .unwrap_or_default()
    }

    pub fn mark_ai_failed(&self, domain: &str, ttl: Duration) {
        let d = domain.trim().trim_end_matches('.').to_ascii_lowercase();
        if d.is_empty() {
            return;
        }
        let ttl = if ttl.is_zero() { Duration::from_secs(60) } else { ttl };
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.ai_failed.len() >= 256 {
            inner.ai_failed.retain(|_, exp| *exp > now);
            while inner.ai_failed.len() >= 1024 && !inner.ai_failed.contains_key(&d) {
                if let Some(evict) = inner
                    .ai_failed
                    .iter()
                    .min_by_key(|(_, exp)| *exp)
                    .map(|(k, _)| k.clone())
                {
                    inner.ai_failed.remove(&evict);
                } else {
                    break;
                }
            }
        }
        inner.ai_failed.insert(d, now + ttl);
    }

    pub fn clear_ai_failed(&self, domain: &str) {
        let d = domain.trim().trim_end_matches('.').to_ascii_lowercase();
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).ai_failed.remove(&d);
    }

    pub fn is_ai_failed(&self, domain: &str) -> bool {
        let d = domain.trim().trim_end_matches('.').to_ascii_lowercase();
        let now = Instant::now();
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .ai_failed
            .get(&d)
            .is_some_and(|exp| *exp > now)
    }

    pub fn mark_supercell_failed(&self, domain: &str, ttl: Duration) {
        let d = domain.trim().trim_end_matches('.').to_ascii_lowercase();
        if d.is_empty() {
            return;
        }
        let ttl = if ttl.is_zero() { Duration::from_secs(60) } else { ttl };
        let now = Instant::now();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.supercell_failed.len() >= 256 {
            inner.supercell_failed.retain(|_, exp| *exp > now);
            while inner.supercell_failed.len() >= 1024 && !inner.supercell_failed.contains_key(&d) {
                if let Some(evict) = inner
                    .supercell_failed
                    .iter()
                    .min_by_key(|(_, exp)| *exp)
                    .map(|(k, _)| k.clone())
                {
                    inner.supercell_failed.remove(&evict);
                } else {
                    break;
                }
            }
        }
        inner.supercell_failed.insert(d, now + ttl);
    }

    pub fn clear_supercell_failed(&self, domain: &str) {
        let d = domain.trim().trim_end_matches('.').to_ascii_lowercase();
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).supercell_failed.remove(&d);
    }

    pub fn is_supercell_failed(&self, domain: &str) -> bool {
        let d = domain.trim().trim_end_matches('.').to_ascii_lowercase();
        let now = Instant::now();
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .supercell_failed
            .get(&d)
            .is_some_and(|exp| *exp > now)
    }
}

pub struct TrafficCounter {
    pub up: AtomicI64,
    pub down: AtomicI64,
}

impl TrafficCounter {
    pub fn add_up(&self, n: usize) {
        self.up.fetch_add(n as i64, Ordering::Relaxed);
    }
    pub fn add_down(&self, n: usize) {
        self.down.fetch_add(n as i64, Ordering::Relaxed);
    }
}

#[derive(Serialize)]
struct TrafficRow {
    app: String,
    route: String,
    up: i64,
    down: i64,
}

#[derive(Default)]
pub struct Traffic {
    m: Mutex<HashMap<(String, String), Arc<TrafficCounter>>>,
}

impl Traffic {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn counter(&self, app: &str, route: &str) -> Arc<TrafficCounter> {
        let mut m = self.m.lock().unwrap_or_else(|e| e.into_inner());
        let key = (app.to_string(), route.to_string());
        m.entry(key)
            .or_insert_with(|| Arc::new(TrafficCounter { up: AtomicI64::new(0), down: AtomicI64::new(0) }))
            .clone()
    }

    pub fn json(&self) -> String {
        let m = self.m.lock().unwrap_or_else(|e| e.into_inner());
        let mut rows: Vec<TrafficRow> = m
            .iter()
            .map(|((app, route), c)| TrafficRow {
                app: app.clone(),
                route: route.clone(),
                up: c.up.load(Ordering::Relaxed),
                down: c.down.load(Ordering::Relaxed),
            })
            .collect();
        drop(m);
        rows.sort_by(|a, b| (b.up + b.down).cmp(&(a.up + a.down)));
        serde_json::to_string(&rows).unwrap_or_else(|_| "[]".into())
    }
}

#[derive(Clone, Serialize)]
pub struct FlowLogEntry {
    pub ts: String,
    pub proto: String,
    pub app: String,
    pub domain: String,
    pub dst: String,
    pub route: String,
    pub reason: String,
}

pub struct FlowLogger {
    enabled: AtomicBool,
    max: usize,
    entries: Mutex<VecDeque<FlowLogEntry>>,
}

impl FlowLogger {
    pub fn new(max: usize) -> Self {
        let max = if max == 0 { 200 } else { max };
        Self {
            enabled: AtomicBool::new(false),
            max,
            entries: Mutex::new(VecDeque::with_capacity(max)),
        }
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Release);
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    pub fn add(&self, proto: &str, app: &str, domain: &str, dst: &str, route: &str, reason: &str) {
        if !self.enabled.load(Ordering::Acquire) {
            return;
        }
        let secs = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() % 86_400;
        let ts = format!("{:02}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60);
        let entry = FlowLogEntry {
            ts,
            proto: proto.into(),
            app: app.into(),
            domain: domain.into(),
            dst: dst.into(),
            route: route.into(),
            reason: reason.into(),
        };
        let mut q = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if q.len() >= self.max {
            q.pop_front();
        }
        q.push_back(entry);
    }

    pub fn clear(&self) {
        self.entries.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    pub fn json(&self) -> String {
        let q = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let rev: Vec<&FlowLogEntry> = q.iter().rev().collect();
        serde_json::to_string(&rev).unwrap_or_else(|_| "[]".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_and_http_sniff() {
        let mut d = vec![0u8; 74];
        d[0] = 0;
        d[1] = 1;
        d[2] = 0;
        d[3] = 70;
        assert!(is_voice_handshake(&d));
        assert_eq!(sniff_host(b"GET / HTTP/1.1\r\nHost: Example.COM:443\r\n\r\n"), "example.com");
    }
}
