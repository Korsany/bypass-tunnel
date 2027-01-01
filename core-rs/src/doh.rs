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
        let Some(expires) = now.checked_add(ttl) else {
            return;
        };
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
                expires,
                payload: payload.to_vec(),
            },
        );
    }

    pub fn clear(&self) {
        self.items.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

fn u16_be(data: &[u8], off: usize) -> Option<u16> {
    let end = off.checked_add(2)?;
    let b = data.get(off..end)?;
    Some(u16::from_be_bytes([b[0], b[1]]))
}

fn u32_be(data: &[u8], off: usize) -> Option<u32> {
    let end = off.checked_add(4)?;
    let b = data.get(off..end)?;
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
            off = off.checked_add(1).ok_or("DNS name offset overflow")?;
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
            if ptr == off {
                return Err("DNS pointer loop");
            }
            if ptr > off {
                return Err("invalid forward DNS pointer");
            }
            if !jumped {
                end = off.checked_add(2).ok_or("DNS name offset overflow")?;
                jumped = true;
            }
            off = ptr;
            seen += 1;
            if seen > 32 {
                return Err("DNS pointer loop");
            }
            continue;
        }
        if l & 0xC0 != 0 {
            return Err("invalid DNS label flags");
        }
        off = off.checked_add(1).ok_or("DNS name offset overflow")?;
        let label_end = off.checked_add(l).ok_or("DNS name offset overflow")?;
        let Some(slice) = data.get(off..label_end) else {
            return Err("truncated DNS label");
        };
        labels.push(String::from_utf8_lossy(slice).to_lowercase());
        off = label_end;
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
    let (Some(qtype), Some(qcls)) = (
        u16_be(query, off),
        off.checked_add(2).and_then(|o| u16_be(query, o)),
    ) else {
        return Err("short DNS question");
    };
    let end = off.checked_add(4).ok_or("DNS question overflow")?;
    if u16_be(query, 4).unwrap_or(0) < 1 {
        return Err("DNS query has no question");
    }
    Ok(Question {
        name,
        qtype,
        qcls,
        end,
    })
}

pub fn rcode(resp: &[u8]) -> i32 {
    if resp.len() < 4 {
        return -1;
    }
    (resp[3] & 0x0F) as i32
}

pub fn min_ttl(resp: &[u8]) -> u32 {
    min_ttl_inner(resp, false).unwrap_or(0)
}

pub(crate) fn min_ttl_opt(resp: &[u8]) -> Option<u32> {
    min_ttl_inner(resp, true)
}

fn min_ttl_inner(resp: &[u8], keep_zero: bool) -> Option<u32> {
    if resp.len() < 12 {
        return None;
    }
    let qdcount = u16_be(resp, 4).unwrap_or(0) as usize;
    let ancount = u16_be(resp, 6).unwrap_or(0) as usize;
    let mut off = 12usize;
    for _ in 0..qdcount {
        let Ok((_, next)) = read_name(resp, off) else { return None };
        let Some(qend) = next.checked_add(4) else { return None };
        if qend > resp.len() {
            return None;
        }
        off = qend;
    }
    let mut best: Option<u32> = None;
    for _ in 0..ancount {
        let Ok((_, next)) = read_name(resp, off) else { break };
        let (Some(ttl), Some(rdlen)) = (
            next.checked_add(4).and_then(|o| u32_be(resp, o)),
            next.checked_add(8).and_then(|o| u16_be(resp, o)),
        ) else {
            break;
        };
        let Some(rr_end) = next
            .checked_add(10)
            .and_then(|o| o.checked_add(rdlen as usize))
        else {
            break;
        };
        if rr_end > resp.len() {
            break;
        }
        off = rr_end;
        if keep_zero || ttl > 0 {
            best = Some(match best {
                Some(cur) => cur.min(ttl),
                None => ttl,
            });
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
    let mut off = 12usize;
    for _ in 0..qdcount {
        let Ok((_, next)) = read_name(resp, off) else { return false };
        let Some(qend) = next.checked_add(4) else { return false };
        if qend > resp.len() {
            return false;
        }
        off = qend;
    }
    let mut has_cname = false;
    let mut has_target = false;
    for _ in 0..ancount {
        let Ok((_, next)) = read_name(resp, off) else { break };
        let (Some(rtype), Some(rdlen)) = (
            u16_be(resp, next),
            next.checked_add(8).and_then(|o| u16_be(resp, o)),
        ) else {
            break;
        };
        let Some(rr_end) = next
            .checked_add(10)
            .and_then(|o| o.checked_add(rdlen as usize))
        else {
            break;
        };
        if rr_end > resp.len() {
            break;
        }
        off = rr_end;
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
    if resp.len() < 12 || (resp[2] & 0x80) == 0 || (resp[2] & 0x02) != 0 || rcode(resp) != 0 {
        return out;
    }
    let qdcount = u16_be(resp, 4).unwrap_or(0) as usize;
    let ancount = u16_be(resp, 6).unwrap_or(0) as usize;
    let mut off = 12usize;
    for _ in 0..qdcount {
        let Ok((_, next)) = read_name(resp, off) else { return out };
        let Some(qend) = next.checked_add(4) else { return out };
        if qend > resp.len() {
            return out;
        }
        off = qend;
    }
    for _ in 0..ancount {
        let Ok((_, next)) = read_name(resp, off) else { break };
        let (Some(rtype), Some(rclass), Some(rdlen)) = (
            u16_be(resp, next),
            next.checked_add(2).and_then(|o| u16_be(resp, o)),
            next.checked_add(8).and_then(|o| u16_be(resp, o)),
        ) else {
            break;
        };
        let Some(rdata_off) = next.checked_add(10) else { break };
        let Some(end) = rdata_off.checked_add(rdlen as usize) else { break };
        if end > resp.len() {
            break;
        }
        if rtype == TYPE_A && rclass == CLASS_IN && rdlen == 4 {
            out.push(Ipv4Addr::new(
                resp[rdata_off],
                resp[rdata_off + 1],
                resp[rdata_off + 2],
                resp[rdata_off + 3],
            ));
        }
        off = end;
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
    let mut out = if let Ok(q) = parse_question(query) {
        let mut v = query[..q.end].to_vec();
        v[4..6].copy_from_slice(&1u16.to_be_bytes());
        v
    } else {
        let mut v = query[..12].to_vec();
        v[4..6].fill(0);
        v
    };
    let flags = (0x8000u16 | 0x0080 | 2).to_be_bytes();
    out[2..4].copy_from_slice(&flags);
    out[6..12].fill(0);
    Some(out)
}

pub fn empty_answer(query: &[u8], qend: usize) -> Option<Vec<u8>> {
    if query.len() < 12 || qend < 12 || qend > query.len() {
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
    let trimmed = host.trim_end_matches('.');
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(12 + trimmed.len() + 6);
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&[0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    let mut wire_len = 0usize;
    for label in trimmed.split('.') {
        if label.is_empty() || label.len() > 63 {
            return Vec::new();
        }
        wire_len += 1 + label.len();
        if wire_len + 1 > 255 {
            return Vec::new();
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
