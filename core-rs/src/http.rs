//! Minimal pure-Rust HTTP/1.1 + TLS (rustls + ring + webpki-roots) client.
//! Avoids pulling in tokio/hyper/reqwest to keep Android .so minimal.

use crate::h2::H2Conn;
use crate::net::{connect_tcp_host_protected, connect_tcp_protected, ProtectFn};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const MAX_REDIRECTS: usize = 5;
const MAX_INTERIM_RESPONSES: usize = 8;
const H2_IDLE_TTL: Duration = Duration::from_secs(45);
const H2_MAX_PER_ORIGIN: usize = 2;
const H2_MAX_ORIGINS: usize = 16;

type H2PoolKey = (String, u16, Option<IpAddr>, bool);

fn h2_pool() -> &'static Mutex<HashMap<H2PoolKey, Vec<H2Conn>>> {
    static POOL: OnceLock<Mutex<HashMap<H2PoolKey, Vec<H2Conn>>>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(HashMap::new()))
}

fn h2_take(key: &H2PoolKey) -> Option<H2Conn> {
    let mut map = h2_pool().lock().unwrap_or_else(|e| e.into_inner());
    let list = map.get_mut(key)?;
    while let Some(conn) = list.pop() {
        if conn.is_reusable(H2_IDLE_TTL) {
            if list.is_empty() {
                map.remove(key);
            }
            return Some(conn);
        }
    }
    map.remove(key);
    None
}

fn h2_put(key: H2PoolKey, conn: H2Conn) {
    if !conn.is_reusable(H2_IDLE_TTL) {
        return;
    }
    let mut map = h2_pool().lock().unwrap_or_else(|e| e.into_inner());
    if !map.contains_key(&key) && map.len() >= H2_MAX_ORIGINS {
        map.retain(|_, v| {
            v.retain(|c| c.is_reusable(H2_IDLE_TTL));
            !v.is_empty()
        });
        if map.len() >= H2_MAX_ORIGINS {
            if let Some(evict) = map
                .iter()
                .min_by_key(|(_, v)| v.iter().map(|c| c.last_used).min())
                .map(|(k, _)| k.clone())
            {
                map.remove(&evict);
            }
        }
    }
    let list = map.entry(key).or_default();
    list.retain(|c| c.is_reusable(H2_IDLE_TTL));
    if list.len() < H2_MAX_PER_ORIGIN {
        list.push(conn);
    }
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

pub struct ParsedUrl {
    pub https: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
}

pub fn parse_url(raw: &str) -> Result<ParsedUrl, String> {
    let raw = raw.trim();
    let (https, rest) = if let Some(r) = raw.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = raw.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(format!("unsupported URL scheme: {raw}"));
    };
    let auth_end = rest.find(|c| c == '/' || c == '?' || c == '#');
    let (authority_raw, path) = match auth_end {
        Some(i) => {
            let tail = &rest[i..];
            let no_frag = tail.split('#').next().unwrap_or(tail);
            let p = if no_frag.is_empty() {
                "/".to_string()
            } else if no_frag.starts_with('?') {
                format!("/{no_frag}")
            } else {
                no_frag.to_string()
            };
            (&rest[..i], p)
        }
        None => (rest, "/".to_string()),
    };
    let authority = match authority_raw.rsplit_once('@') {
        Some((_, hostport)) => hostport,
        None => authority_raw,
    };
    let default_port = if https { 443 } else { 80 };
    let (host, port) = if let Some(r) = authority.strip_prefix('[') {
        let end = r.find(']').ok_or_else(|| format!("bad IPv6 host: {raw}"))?;
        let h = r[..end].to_string();
        let after = &r[end + 1..];
        let p = if after.is_empty() {
            default_port
        } else if let Some(ps) = after.strip_prefix(':') {
            ps.parse::<u16>().map_err(|_| format!("bad port: {raw}"))?
        } else {
            return Err(format!("bad IPv6 authority: {raw}"));
        };
        (h, p)
    } else if let Some((h, ps)) = authority.rsplit_once(':') {
        (
            h.to_string(),
            ps.parse::<u16>().map_err(|_| format!("bad port: {raw}"))?,
        )
    } else {
        (authority.to_string(), default_port)
    };
    if host.is_empty() {
        return Err(format!("empty host: {raw}"));
    }
    Ok(ParsedUrl {
        https,
        host,
        port,
        path,
    })
}

fn format_host_header(parsed: &ParsedUrl) -> String {
    if (parsed.https && parsed.port == 443) || (!parsed.https && parsed.port == 80) {
        if parsed.host.contains(':') {
            format!("[{}]", parsed.host)
        } else {
            parsed.host.clone()
        }
    } else if parsed.host.contains(':') {
        format!("[{}]:{}", parsed.host, parsed.port)
    } else {
        format!("{}:{}", parsed.host, parsed.port)
    }
}

fn resolve_redirect_url(base: &ParsedUrl, location: &str) -> Result<String, String> {
    let loc = location.trim();
    if loc.is_empty() {
        return Err("empty redirect Location".into());
    }
    let loc = loc.split('#').next().unwrap_or(loc);
    if loc.starts_with("http://") || loc.starts_with("https://") {
        return Ok(loc.to_string());
    }
    let scheme = if base.https { "https" } else { "http" };
    let authority = format_host_header(base);
    if loc.starts_with("//") {
        return Ok(format!("{scheme}:{loc}"));
    }
    if loc.starts_with('/') {
        return Ok(format!("{scheme}://{authority}{loc}"));
    }
    let base_path = base.path.split('?').next().unwrap_or("/");
    if loc.starts_with('?') {
        return Ok(format!("{scheme}://{authority}{base_path}{loc}"));
    }
    let (rel_path, rel_query) = match loc.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (loc, None),
    };
    let base_dir = match base_path.rfind('/') {
        Some(idx) => &base_path[..=idx],
        None => "/",
    };
    let combined = format!("{base_dir}{rel_path}");
    let mut segs: Vec<&str> = Vec::new();
    for seg in combined.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                segs.pop();
            }
            s => segs.push(s),
        }
    }
    let mut norm = format!("/{}", segs.join("/"));
    if combined.ends_with('/') && !norm.ends_with('/') {
        norm.push('/');
    }
    if let Some(q) = rel_query {
        norm.push('?');
        norm.push_str(q);
    }
    Ok(format!("{scheme}://{authority}{norm}"))
}

pub fn tls_client_config() -> Arc<ClientConfig> {
    static CFG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    CFG.get_or_init(|| {
        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut cfg = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("ring supports TLS 1.2/1.3")
            .with_root_certificates(roots)
            .with_no_client_auth();
        cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
        Arc::new(cfg)
    })
    .clone()
}

pub(crate) fn tls_client_config_h2() -> Arc<ClientConfig> {
    static CFG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    CFG.get_or_init(|| {
        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut cfg = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("ring supports TLS 1.2/1.3")
            .with_root_certificates(roots)
            .with_no_client_auth();
        cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        Arc::new(cfg)
    })
    .clone()
}

fn remaining_timeout(deadline: Option<Instant>) -> Result<Option<Duration>, String> {
    let Some(dl) = deadline else {
        return Ok(None);
    };
    let rem = dl.saturating_duration_since(Instant::now());
    if rem.is_zero() {
        return Err("HTTP timeout".into());
    }
    Ok(Some(rem))
}

trait TimeoutStream: Read + Write {
    fn set_io_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()>;
}

impl TimeoutStream for TcpStream {
    fn set_io_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        self.set_read_timeout(timeout)?;
        self.set_write_timeout(timeout)?;
        Ok(())
    }
}

impl TimeoutStream for StreamOwned<ClientConnection, TcpStream> {
    fn set_io_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        let sock = self.get_mut();
        sock.set_read_timeout(timeout)?;
        sock.set_write_timeout(timeout)?;
        Ok(())
    }
}

pub fn request(
    method: &str,
    url: &str,
    pinned_ip: Option<IpAddr>,
    headers: &[(&str, &str)],
    body: &[u8],
    timeout: Duration,
    max_body: usize,
    protect: Option<&ProtectFn>,
) -> Result<HttpResponse, String> {
    let deadline = if timeout.is_zero() {
        None
    } else {
        Instant::now().checked_add(timeout)
    };
    let mut cur_method = method.to_string();
    let mut cur_url = url.to_string();
    let mut cur_pinned = pinned_ip;
    let mut cur_body = body;
    let mut drop_content_headers = false;
    let mut strip_auth_headers = false;
    let mut redirects = 0usize;

    loop {
        let parsed = parse_url(&cur_url)?;
        let host_header = format_host_header(&parsed);
        let mut req = format!(
            "{cur_method} {} HTTP/1.1\r\nHost: {host_header}\r\nConnection: close\r\n",
            parsed.path
        );
        for (k, v) in headers {
            if k.eq_ignore_ascii_case("content-length") {
                continue;
            }
            if drop_content_headers && k.eq_ignore_ascii_case("content-type") {
                continue;
            }
            if strip_auth_headers
                && (k.eq_ignore_ascii_case("authorization") || k.eq_ignore_ascii_case("cookie"))
            {
                continue;
            }
            req.push_str(k);
            req.push_str(": ");
            req.push_str(v);
            req.push_str("\r\n");
        }
        if !cur_body.is_empty() {
            req.push_str(&format!("Content-Length: {}\r\n", cur_body.len()));
        }
        req.push_str("\r\n");
        let expect_body = !cur_method.eq_ignore_ascii_case("HEAD");
        let resp = if parsed.https {
            let pool_key: H2PoolKey = (
                parsed.host.to_ascii_lowercase(),
                parsed.port,
                cur_pinned,
                protect.is_some(),
            );
            let mut reused_resp: Option<HttpResponse> = None;
            if let Some(mut h2c) = h2_take(&pool_key) {
                match h2c.request(
                    &cur_method,
                    &parsed,
                    &host_header,
                    headers,
                    cur_body,
                    max_body,
                    expect_body,
                    drop_content_headers,
                    strip_auth_headers,
                    deadline,
                ) {
                    Ok((r, can_reuse)) => {
                        if can_reuse {
                            h2_put(pool_key.clone(), h2c);
                        }
                        reused_resp = Some(r);
                    }
                    Err(_) => {
                        // Stale pooled H2 connection; transparently retry with a fresh one.
                    }
                }
            }
            if let Some(r) = reused_resp {
                r
            } else {
                let conn_timeout = remaining_timeout(deadline)?.unwrap_or(Duration::ZERO);
                let tcp = match cur_pinned {
                    Some(ip) => connect_tcp_protected(SocketAddr::new(ip, parsed.port), conn_timeout, protect),
                    None => connect_tcp_host_protected(&parsed.host, parsed.port, conn_timeout, protect),
                }
                .map_err(|e| format!("connect {}:{}: {e}", parsed.host, parsed.port))?;

                let sni = ServerName::try_from(parsed.host.clone())
                    .map_err(|e| format!("invalid SNI {}: {e}", parsed.host))?;
                let conn = ClientConnection::new(tls_client_config_h2(), sni)
                    .map_err(|e| format!("tls init: {e}"))?;
                let mut tls = StreamOwned::new(conn, tcp);
                while tls.conn.is_handshaking() {
                    refresh_timeouts(&mut tls, deadline)?;
                    match tls.conn.complete_io(&mut tls.sock) {
                        Ok(_) => {}
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) => return Err(format!("tls handshake: {e}")),
                    }
                }
                if tls.conn.alpn_protocol() == Some(b"h2".as_slice()) {
                    let mut h2c = H2Conn::connect(tls, deadline)?;
                    let (r, can_reuse) = h2c.request(
                        &cur_method,
                        &parsed,
                        &host_header,
                        headers,
                        cur_body,
                        max_body,
                        expect_body,
                        drop_content_headers,
                        strip_auth_headers,
                        deadline,
                    )?;
                    if can_reuse {
                        h2_put(pool_key, h2c);
                    }
                    r
                } else {
                    write_and_read(&mut tls, req.as_bytes(), cur_body, max_body, expect_body, deadline)?
                }
            }
        } else {
            let conn_timeout = remaining_timeout(deadline)?.unwrap_or(Duration::ZERO);
            let mut tcp: TcpStream = match cur_pinned {
                Some(ip) => connect_tcp_protected(SocketAddr::new(ip, parsed.port), conn_timeout, protect),
                None => connect_tcp_host_protected(&parsed.host, parsed.port, conn_timeout, protect),
            }
            .map_err(|e| format!("connect {}:{}: {e}", parsed.host, parsed.port))?;
            write_and_read(&mut tcp, req.as_bytes(), cur_body, max_body, expect_body, deadline)?
        };

        if matches!(resp.status, 301 | 302 | 303 | 307 | 308) {
            if let Some(loc) = resp.header("location") {
                if redirects >= MAX_REDIRECTS {
                    return Err("too many redirects".into());
                }
                let next_url = resolve_redirect_url(&parsed, loc)?;
                let next_parsed = parse_url(&next_url)?;
                if !next_parsed.host.eq_ignore_ascii_case(&parsed.host) {
                    cur_pinned = None;
                }
                if !next_parsed.host.eq_ignore_ascii_case(&parsed.host)
                    || (parsed.https && !next_parsed.https)
                    || next_parsed.port != parsed.port
                {
                    strip_auth_headers = true;
                }
                if resp.status == 303
                    && !cur_method.eq_ignore_ascii_case("GET")
                    && !cur_method.eq_ignore_ascii_case("HEAD")
                {
                    cur_method = "GET".to_string();
                    cur_body = &[];
                    drop_content_headers = true;
                }
                cur_url = next_url;
                redirects += 1;
                continue;
            }
        }
        return Ok(resp);
    }
}

fn parse_content_length_value(val: &str, current: &mut Option<usize>) -> Result<(), String> {
    for part in val.split(',') {
        let p = part.trim();
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("invalid Content-Length: {val}"));
        }
        let parsed = p
            .parse::<usize>()
            .map_err(|_| format!("invalid Content-Length: {val}"))?;
        if let Some(prev) = *current {
            if prev != parsed {
                return Err("conflicting Content-Length headers".into());
            }
        } else {
            *current = Some(parsed);
        }
    }
    Ok(())
}

fn refresh_timeouts<S: TimeoutStream>(
    stream: &mut S,
    deadline: Option<Instant>,
) -> Result<(), String> {
    let rem = remaining_timeout(deadline)?;
    stream
        .set_io_timeout(rem)
        .map_err(|e| format!("set timeout: {e}"))
}

fn write_and_read<S: TimeoutStream>(
    stream: &mut S,
    head: &[u8],
    body: &[u8],
    max_body: usize,
    expect_body: bool,
    deadline: Option<Instant>,
) -> Result<HttpResponse, String> {
    refresh_timeouts(stream, deadline)?;
    stream.write_all(head).map_err(|e| format!("write head: {e}"))?;
    if !body.is_empty() {
        refresh_timeouts(stream, deadline)?;
        stream.write_all(body).map_err(|e| format!("write body: {e}"))?;
    }
    refresh_timeouts(stream, deadline)?;
    stream.flush().map_err(|e| format!("flush: {e}"))?;

    let mut raw = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let limit = max_body.saturating_add(16 * 1024);
    let mut search_from = 0usize;
    let mut interim_count = 0usize;

    let (status, headers, content_len, is_chunked, mut body_raw) = loop {
        let header_end = loop {
            if let Some(pos) = find_header_end(&raw, search_from) {
                break pos;
            }
            if raw.len() > 64 * 1024 {
                return Err("HTTP headers too large".into());
            }
            search_from = raw.len().saturating_sub(3);
            refresh_timeouts(stream, deadline)?;
            match stream.read(&mut chunk) {
                Ok(0) => return Err("unexpected EOF before HTTP headers".into()),
                Ok(n) => raw.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(format!("read headers: {e}")),
            }
        };

        let head_str = String::from_utf8_lossy(&raw[..header_end]);
        let mut lines = head_str.split("\r\n");
        let status_line = lines.next().ok_or("empty HTTP status line")?;
        let status = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse::<u16>().ok())
            .ok_or_else(|| format!("bad HTTP status line: {status_line}"))?;

        let after = header_end + 4;
        if (100..=199).contains(&status) && status != 101 {
            interim_count += 1;
            if interim_count > MAX_INTERIM_RESPONSES {
                return Err("too many 1xx interim responses".into());
            }
            raw.drain(..after);
            search_from = 0;
            continue;
        }

        let mut headers = Vec::new();
        let mut content_len: Option<usize> = None;
        let mut is_chunked = false;
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                let key = k.trim().to_string();
                let val = v.trim().to_string();
                if key.eq_ignore_ascii_case("content-length") {
                    parse_content_length_value(&val, &mut content_len)?;
                } else if key.eq_ignore_ascii_case("transfer-encoding")
                    && val
                        .split(',')
                        .any(|tok| tok.trim().eq_ignore_ascii_case("chunked"))
                {
                    is_chunked = true;
                }
                headers.push((key, val));
            }
        }

        break (status, headers, content_len, is_chunked, raw[after..].to_vec());
    };

    if !expect_body || status == 204 || status == 304 {
        return Ok(HttpResponse {
            status,
            headers,
            body: Vec::new(),
        });
    }

    // RFC 9112 §6.3: Transfer-Encoding: chunked takes precedence over Content-Length.
    if is_chunked {
        let mut hit_limit = false;
        while body_raw.len() < limit {
            if body_raw.ends_with(b"\r\n\r\n") && decode_chunked(&body_raw).is_ok() {
                break;
            }
            refresh_timeouts(stream, deadline)?;
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => body_raw.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(format!("read body: {e}")),
            }
            if body_raw.len() >= limit {
                hit_limit = true;
                break;
            }
        }
        let mut dec = if hit_limit || body_raw.len() >= limit {
            decode_chunked_prefix(&body_raw, max_body)?
        } else {
            decode_chunked(&body_raw)?
        };
        dec.truncate(max_body);
        return Ok(HttpResponse {
            status,
            headers,
            body: dec,
        });
    }

    if let Some(want) = content_len {
        let cap = want.min(max_body);
        while body_raw.len() < cap {
            refresh_timeouts(stream, deadline)?;
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => body_raw.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(format!("read body: {e}")),
            }
        }
        if body_raw.len() < cap {
            return Err(format!(
                "truncated HTTP body: got {} of {cap} bytes",
                body_raw.len()
            ));
        }
        body_raw.truncate(cap);
        return Ok(HttpResponse {
            status,
            headers,
            body: body_raw,
        });
    }

    // Read until EOF (or max limit) for close-delimited bodies.
    while body_raw.len() < limit {
        refresh_timeouts(stream, deadline)?;
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => body_raw.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(format!("read body: {e}")),
        }
    }

    body_raw.truncate(max_body);
    Ok(HttpResponse {
        status,
        headers,
        body: body_raw,
    })
}

fn find_header_end(buf: &[u8], start: usize) -> Option<usize> {
    let s = start.min(buf.len());
    buf[s..]
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|pos| s + pos)
}

pub(crate) fn decode_chunked(data: &[u8]) -> Result<Vec<u8>, String> {
    decode_chunked_inner(data, None)
}

fn decode_chunked_prefix(data: &[u8], max_bytes: usize) -> Result<Vec<u8>, String> {
    decode_chunked_inner(data, Some(max_bytes))
}

fn decode_chunked_inner(data: &[u8], max_prefix: Option<usize>) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < data.len() {
        let Some(rel) = data[pos..].windows(2).position(|w| w == b"\r\n") else {
            if max_prefix.is_some() {
                return Ok(out);
            }
            return Err("truncated chunk size line".into());
        };
        let size_line = std::str::from_utf8(&data[pos..pos + rel])
            .map_err(|_| "non-UTF8 chunk size line".to_string())?;
        let hex_part = size_line.split(';').next().unwrap_or("").trim();
        if hex_part.is_empty() || !hex_part.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("invalid chunk size: {hex_part}"));
        }
        let sz = usize::from_str_radix(hex_part, 16)
            .map_err(|_| format!("chunk size overflow: {hex_part}"))?;
        pos = pos
            .checked_add(rel)
            .and_then(|v| v.checked_add(2))
            .ok_or_else(|| "chunk offset overflow".to_string())?;
        if sz == 0 {
            let has_empty_trailer = pos
                .checked_add(2)
                .and_then(|p2| data.get(pos..p2))
                == Some(b"\r\n".as_slice());
            let has_trailer_end = data[pos..].windows(4).any(|w| w == b"\r\n\r\n");
            if has_empty_trailer || has_trailer_end || max_prefix.is_some() {
                return Ok(out);
            }
            return Err("truncated chunked terminator".into());
        }
        let end = pos
            .checked_add(sz)
            .ok_or_else(|| "chunk size overflow".to_string())?;
        if end > data.len() {
            if let Some(cap) = max_prefix {
                let avail = data.len() - pos;
                let need = cap.saturating_sub(out.len()).min(avail);
                out.extend_from_slice(&data[pos..pos + need]);
                return Ok(out);
            }
            return Err("truncated chunked body".into());
        }
        out.extend_from_slice(&data[pos..end]);
        if let Some(cap) = max_prefix {
            if out.len() >= cap {
                out.truncate(cap);
                return Ok(out);
            }
        }
        let after_crlf = end
            .checked_add(2)
            .ok_or_else(|| "chunk offset overflow".to_string())?;
        if data.get(end..after_crlf) != Some(b"\r\n".as_slice()) {
            if max_prefix.is_some() && end + 2 > data.len() {
                return Ok(out);
            }
            return Err("missing CRLF after chunk data".into());
        }
        pos = after_crlf;
    }
    if max_prefix.is_some() {
        Ok(out)
    } else {
        Err("missing chunked terminator 0\\r\\n".into())
    }
}
