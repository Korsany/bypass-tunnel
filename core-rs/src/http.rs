//! Minimal pure-Rust HTTP/1.1 + TLS (rustls + ring + webpki-roots) client.
//! Avoids pulling in tokio/hyper/reqwest to keep Android .so minimal.

use crate::net::{connect_tcp_host_protected, connect_tcp_protected, ProtectFn};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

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
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], rest[i..].to_string()),
        None => (rest, "/".to_string()),
    };
    let default_port = if https { 443 } else { 80 };
    let (host, port) = if let Some(r) = authority.strip_prefix('[') {
        let end = r.find(']').ok_or_else(|| format!("bad IPv6 host: {raw}"))?;
        let h = r[..end].to_string();
        let after = &r[end + 1..];
        let p = if let Some(ps) = after.strip_prefix(':') {
            ps.parse::<u16>().map_err(|_| format!("bad port: {raw}"))?
        } else {
            default_port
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
    let parsed = parse_url(url)?;
    let tcp = match pinned_ip {
        Some(ip) => connect_tcp_protected(SocketAddr::new(ip, parsed.port), timeout, protect),
        None => connect_tcp_host_protected(&parsed.host, parsed.port, timeout, protect),
    }
    .map_err(|e| format!("connect {}:{}: {e}", parsed.host, parsed.port))?;

    let host_header = if (parsed.https && parsed.port == 443) || (!parsed.https && parsed.port == 80)
    {
        if parsed.host.contains(':') {
            format!("[{}]", parsed.host)
        } else {
            parsed.host.clone()
        }
    } else if parsed.host.contains(':') {
        format!("[{}]:{}", parsed.host, parsed.port)
    } else {
        format!("{}:{}", parsed.host, parsed.port)
    };

    let mut req = format!("{method} {} HTTP/1.1\r\nHost: {host_header}\r\nConnection: close\r\n", parsed.path);
    for (k, v) in headers {
        req.push_str(k);
        req.push_str(": ");
        req.push_str(v);
        req.push_str("\r\n");
    }
    if !body.is_empty() {
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    req.push_str("\r\n");

    if parsed.https {
        let sni = ServerName::try_from(parsed.host.clone())
            .map_err(|e| format!("invalid SNI {}: {e}", parsed.host))?;
        let conn = ClientConnection::new(tls_client_config(), sni)
            .map_err(|e| format!("tls init: {e}"))?;
        let mut tls = StreamOwned::new(conn, tcp);
        write_and_read(&mut tls, req.as_bytes(), body, max_body)
    } else {
        let mut tcp: TcpStream = tcp;
        write_and_read(&mut tcp, req.as_bytes(), body, max_body)
    }
}

fn write_and_read<S: Read + Write>(
    stream: &mut S,
    head: &[u8],
    body: &[u8],
    max_body: usize,
) -> Result<HttpResponse, String> {
    stream.write_all(head).map_err(|e| format!("write head: {e}"))?;
    if !body.is_empty() {
        stream.write_all(body).map_err(|e| format!("write body: {e}"))?;
    }
    stream.flush().map_err(|e| format!("flush: {e}"))?;

    let mut raw = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let limit = max_body.saturating_add(16 * 1024);
    let header_end = loop {
        match stream.read(&mut chunk) {
            Ok(0) => return Err("unexpected EOF before HTTP headers".into()),
            Ok(n) => {
                raw.extend_from_slice(&chunk[..n]);
                if let Some(pos) = find_header_end(&raw) {
                    break pos;
                }
                if raw.len() > 64 * 1024 {
                    return Err("HTTP headers too large".into());
                }
            }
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

    let mut headers = Vec::new();
    let mut content_len: Option<usize> = None;
    let mut is_chunked = false;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_string();
            let val = v.trim().to_string();
            if key.eq_ignore_ascii_case("content-length") {
                content_len = val.parse::<usize>().ok();
            } else if key.eq_ignore_ascii_case("transfer-encoding")
                && val.to_ascii_lowercase().contains("chunked")
            {
                is_chunked = true;
            }
            headers.push((key, val));
        }
    }

    let mut body_raw = raw[header_end + 4..].to_vec();
    if let Some(want) = content_len {
        let cap = want.min(max_body);
        while body_raw.len() < cap {
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    body_raw.extend_from_slice(&chunk[..n]);
                    if body_raw.len() >= limit {
                        break;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => break,
                Err(e) => return Err(format!("read body: {e}")),
            }
        }
        body_raw.truncate(cap);
        return Ok(HttpResponse { status, headers, body: body_raw });
    }

    // Read until EOF (or max limit) for chunked or close-delimited bodies.
    while body_raw.len() < limit {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => body_raw.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => break,
            Err(e) => return Err(format!("read body: {e}")),
        }
    }

    let body = if is_chunked {
        let mut dec = decode_chunked(&body_raw);
        dec.truncate(max_body);
        dec
    } else {
        body_raw.truncate(max_body);
        body_raw
    };
    Ok(HttpResponse { status, headers, body })
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn decode_chunked(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < data.len() {
        let Some(rel) = data[pos..].windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let size_line = String::from_utf8_lossy(&data[pos..pos + rel]);
        let hex_part = size_line.split(';').next().unwrap_or("").trim();
        let Ok(sz) = usize::from_str_radix(hex_part, 16) else {
            break;
        };
        if sz == 0 {
            break;
        }
        pos += rel + 2;
        let end = (pos + sz).min(data.len());
        out.extend_from_slice(&data[pos..end]);
        pos = end;
        if data.get(pos..pos + 2) == Some(b"\r\n") {
            pos += 2;
        }
    }
    out
}
