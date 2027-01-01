//! Port of core/pkg/doh (dns_wire.go, cache.go). Zero external dependencies.

use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const TYPE_A: u16 = 1;
pub const TYPE_CNAME: u16 = 5;
pub const TYPE_AAAA: u16 = 28;
pub const CLASS_IN: u16 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub name: String,
    pub qtype: u16,
    pub qcls: u16,
    pub end: usize,
}

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub struct CacheKey {
    pub name: String,
    pub qtype: u16,
    pub qcls: u16,
}

struct CacheEntry {
    expires: Instant,
    payload: Vec<u8>,
}

pub struct DnsCache {
    max_items: usize,
    items: Mutex<HashMap<CacheKey, CacheEntry>>,
}

impl DnsCache {
    pub fn new(max_items: usize) -> Self {
        let cap = if max_items == 0 { 4096 } else { max_items };
        Self {
            max_items: cap,
            items: Mutex::new(HashMap::with_capacity(256.min(cap))),
        }
    }

    pub fn get(&self, k: &CacheKey) -> Option<Vec<u8>> {
        let now = Instant::now();
        let mut map = self.items.lock().unwrap_or_else(|e| e.into_inner());
        match map.get(k) {
            Some(entry) if entry.expires > now => Some(entry.payload.clone()),
            Some(_) => {
                map.remove(k);
                None
            }
            None => None,
        }
    }

    pub fn put(&self, k: CacheKey, payload: &[u8], ttl: Duration) {
        if ttl.is_zero() {
            return;
        }
        let now = Instant::now();
        let mut map = self.items.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() >= self.max_items {
            map.retain(|_, v| v.expires > now);
            if map.len() >= self.max_items {
                if let Some(evict) = map.keys().next().cloned() {
                    map.remove(&evict);
                }
            }
        }
        map.insert(
            k,
            CacheEntry {
                expires: now + ttl,
                payload: payload.to_vec(),
            },
        );
    }

    pub fn clear(&self) {
        self.items.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

fn u16_be(data: &[u8], off: usize) -> Option<u16> {
    let b = data.get(off..off + 2)?;
    Some(u16::from_be_bytes([b[0], b[1]]))
}

fn u32_be(data: &[u8], off: usize) -> Option<u32> {
    let b = data.get(off..off + 4)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

pub fn read_name(data: &[u8], mut off: usize) -> Result<(String, usize), &'static str> {
    let mut labels = Vec::new();
    let mut jumped = false;
    let mut end = off;
    let mut seen = 0usize;
    loop {
        let Some(&l_byte) = data.get(off) else {
            return Err("truncated DNS name");
        };
        let l = l_byte as usize;
        if l == 0 {
            off += 1;
            if !jumped {
                end = off;
            }
            break;
        }
        if l & 0xC0 == 0xC0 {
            let Some(word) = u16_be(data, off) else {
                return Err("truncated DNS pointer");
            };
            let ptr = (word & 0x3FFF) as usize;
            if !jumped {
                end = off + 2;
                jumped = true;
            }
            off = ptr;
            seen += 1;
            if seen > 32 {
                return Err("DNS pointer loop");
            }
            continue;
        }
        off += 1;
        let Some(slice) = data.get(off..off + l) else {
            return Err("truncated DNS label");
        };
        labels.push(String::from_utf8_lossy(slice).to_lowercase());
        off += l;
        if !jumped {
            end = off;
        }
    }
    Ok((labels.join("."), end))
}

pub fn parse_question(query: &[u8]) -> Result<Question, &'static str> {
    if query.len() < 12 {
        return Err("short DNS query");
    }
    let (name, off) = read_name(query, 12)?;
    let (Some(qtype), Some(qcls)) = (u16_be(query, off), u16_be(query, off + 2)) else {
        return Err("short DNS question");
    };
    Ok(Question {
        name,
        qtype,
        qcls,
        end: off + 4,
    })
}

pub fn rcode(resp: &[u8]) -> i32 {
    if resp.len() < 4 {
        return -1;
    }
    (resp[3] & 0x0F) as i32
}

pub fn min_ttl(resp: &[u8]) -> u32 {
    if resp.len() < 12 {
        return 0;
    }
    let qdcount = u16_be(resp, 4).unwrap_or(0) as usize;
    let ancount = u16_be(resp, 6).unwrap_or(0) as usize;
    let mut off = 12;
    for _ in 0..qdcount {
        let Ok((_, next)) = read_name(resp, off) else { return 0 };
        if next + 4 > resp.len() {
            return 0;
        }
        off = next + 4;
    }
    let mut best = 0u32;
    for _ in 0..ancount {
        let Ok((_, next)) = read_name(resp, off) else { break };
        let (Some(ttl), Some(rdlen)) = (u32_be(resp, next + 4), u16_be(resp, next + 8)) else {
            break;
        };
        off = next + 10 + rdlen as usize;
        if best == 0 || ttl < best {
            best = ttl;
        }
    }
    best
}

pub fn cname_only_miss(resp: &[u8], qtype: u16) -> bool {
    if (qtype != TYPE_A && qtype != TYPE_AAAA) || rcode(resp) != 0 || resp.len() < 12 {
        return false;
    }
    let qdcount = u16_be(resp, 4).unwrap_or(0) as usize;
    let ancount = u16_be(resp, 6).unwrap_or(0) as usize;
    let mut off = 12;
    for _ in 0..qdcount {
        let Ok((_, next)) = read_name(resp, off) else { return false };
        if next + 4 > resp.len() {
            return false;
        }
        off = next + 4;
    }
    let mut has_cname = false;
    let mut has_target = false;
    for _ in 0..ancount {
        let Ok((_, next)) = read_name(resp, off) else { break };
        let (Some(rtype), Some(rdlen)) = (u16_be(resp, next), u16_be(resp, next + 8)) else {
            break;
        };
        off = next + 10 + rdlen as usize;
        if rtype == TYPE_CNAME {
            has_cname = true;
        } else if rtype == qtype {
            has_target = true;
        }
    }
    has_cname && !has_target
}

pub fn extract_ipv4_answers(resp: &[u8]) -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    if resp.len() < 12 || rcode(resp) != 0 {
        return out;
    }
    let qdcount = u16_be(resp, 4).unwrap_or(0) as usize;
    let ancount = u16_be(resp, 6).unwrap_or(0) as usize;
    let mut off = 12;
    for _ in 0..qdcount {
        let Ok((_, next)) = read_name(resp, off) else { return out };
        if next + 4 > resp.len() {
            return out;
        }
        off = next + 4;
    }
    for _ in 0..ancount {
        let Ok((_, next)) = read_name(resp, off) else { break };
        let (Some(rtype), Some(rdlen)) = (u16_be(resp, next), u16_be(resp, next + 8)) else {
            break;
        };
        let rdata_off = next + 10;
        if rdata_off + rdlen as usize > resp.len() {
            break;
        }
        if rtype == TYPE_A && rdlen == 4 {
            out.push(Ipv4Addr::new(
                resp[rdata_off],
                resp[rdata_off + 1],
                resp[rdata_off + 2],
                resp[rdata_off + 3],
            ));
        }
        off = rdata_off + rdlen as usize;
    }
    out
}

pub fn extract_first_ipv4(resp: &[u8]) -> Option<Ipv4Addr> {
    extract_ipv4_answers(resp).into_iter().next()
}

pub fn servfail(query: &[u8]) -> Option<Vec<u8>> {
    if query.len() < 12 {
        return None;
    }
    let mut out = query.to_vec();
    let flags = (0x8000u16 | 0x0080 | 2).to_be_bytes();
    out[2..4].copy_from_slice(&flags);
    out[6..12].fill(0);
    Some(out)
}

pub fn empty_answer(query: &[u8], qend: usize) -> Option<Vec<u8>> {
    if query.len() < 12 || qend > query.len() {
        return None;
    }
    let mut out = vec![0u8; qend];
    out[..2].copy_from_slice(&query[..2]);
    out[2..4].copy_from_slice(&(0x8000u16 | 0x0080).to_be_bytes());
    out[4..6].copy_from_slice(&1u16.to_be_bytes());
    out[12..qend].copy_from_slice(&query[12..qend]);
    Some(out)
}

pub fn build_a_query(id: u16, host: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + host.len() + 6);
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&[0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    for label in host.trim_end_matches('.').split('.') {
        if label.is_empty() || label.len() > 63 {
            continue;
        }
        out.push(label.len() as u8);
        out.extend_from_slice(label.as_bytes());
    }
    out.extend_from_slice(&[0x00, 0x00, TYPE_A as u8, 0x00, CLASS_IN as u8]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_roundtrip_and_pointer_loop() {
        let q = build_a_query(0x1234, "ChatGPT.com.");
        let parsed = parse_question(&q).unwrap();
        assert_eq!(parsed.name, "chatgpt.com");
        assert_eq!(parsed.qtype, TYPE_A);
        assert_eq!(parsed.qcls, CLASS_IN);

        // Append A answer pointing to offset 12 (compression pointer)
        let mut resp = q.clone();
        resp[2] = 0x81;
        resp[3] = 0x80;
        resp[7] = 1; // ANCOUNT = 1
        resp.extend_from_slice(&[0xC0, 0x0C, 0x00, 0x01, 0x00, 0x01]);
        resp.extend_from_slice(&120u32.to_be_bytes());
        resp.extend_from_slice(&4u16.to_be_bytes());
        resp.extend_from_slice(&[1, 2, 3, 4]);

        assert_eq!(min_ttl(&resp), 120);
        assert_eq!(extract_first_ipv4(&resp), Some(Ipv4Addr::new(1, 2, 3, 4)));
        assert!(!cname_only_miss(&resp, TYPE_A));

        let sf = servfail(&q).unwrap();
        assert_eq!(rcode(&sf), 2);
        let empty = empty_answer(&q, parsed.end).unwrap();
        assert_eq!(rcode(&empty), 0);

        // Pointer loop must error safely
        let mut loop_pkt = vec![0u8; 14];
        loop_pkt[12] = 0xC0;
        loop_pkt[13] = 0x0C;
        assert_eq!(read_name(&loop_pkt, 12), Err("DNS pointer loop"));
    }

    #[test]
    fn cache_eviction_and_expiry() {
        let c = DnsCache::new(2);
        let k1 = CacheKey { name: "a.com".into(), qtype: TYPE_A, qcls: CLASS_IN };
        let k2 = CacheKey { name: "b.com".into(), qtype: TYPE_A, qcls: CLASS_IN };
        let k3 = CacheKey { name: "c.com".into(), qtype: TYPE_A, qcls: CLASS_IN };
        c.put(k1.clone(), b"1", Duration::from_millis(10));
        c.put(k2.clone(), b"2", Duration::from_secs(10));
        assert_eq!(c.get(&k1).as_deref(), Some(&b"1"[..]));
        std::thread::sleep(Duration::from_millis(20));
        c.put(k3.clone(), b"3", Duration::from_secs(10));
        assert!(c.get(&k1).is_none());
        assert_eq!(c.get(&k2).as_deref(), Some(&b"2"[..]));
        assert_eq!(c.get(&k3).as_deref(), Some(&b"3"[..]));
    }
}
