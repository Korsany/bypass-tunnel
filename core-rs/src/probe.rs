//! Port of core/pkg/probe (probe.go, socks5.go).

use crate::dpi::{DpiEngine, DEFAULT_PRESETS};
use crate::http::{parse_url, request, tls_client_config};
use crate::net::ProtectFn;
use rustls::pki_types::ServerName;
use rustls::{ClientConnection, StreamOwned};
use serde::Serialize;
use std::io::{self, Read, Write};
use std::net::{IpAddr, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize)]
pub struct Target {
    pub id: &'static str,
    pub url: &'static str,
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub min_bytes: u64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub any_status: bool,
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

#[derive(Debug, Clone, Serialize)]
pub struct ProbeResult {
    pub id: String,
    pub url: String,
    pub ok: bool,
    pub status_code: u16,
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub bytes: u64,
    pub latency_ms: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PresetReport {
    pub preset_id: String,
    pub passed: usize,
    pub total: usize,
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub bytes: u64,
    pub avg_latency_ms: u64,
    pub results: Vec<ProbeResult>,
}

pub const DEFAULT_TARGETS: &[Target] = &[
    Target { id: "connectivity", url: "http://www.gstatic.com/generate_204", min_bytes: 0, any_status: false },
    Target { id: "youtube", url: "https://www.youtube.com/", min_bytes: 16 * 1024, any_status: false },
    Target { id: "youtube_img", url: "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg", min_bytes: 8 * 1024, any_status: false },
    Target { id: "youtube_video", url: "https://redirector.googlevideo.com/report_mapping?di=no", min_bytes: 16, any_status: false },
    Target { id: "discord", url: "https://discord.com/api/v9/experiments", min_bytes: 100, any_status: false },
    Target { id: "discord_cdn", url: "https://cdn.discordapp.com/embed/avatars/0.png", min_bytes: 500, any_status: false },
    Target { id: "telegram", url: "https://web.telegram.org/", min_bytes: 0, any_status: false },
    Target { id: "claude", url: "https://claude.ai/", min_bytes: 0, any_status: false },
    Target { id: "gemini", url: "https://gemini.google.com/", min_bytes: 0, any_status: false },
];

pub const DEFAULT_DPI_TARGETS: &[Target] = &[
    Target { id: "youtube", url: "https://www.youtube.com/", min_bytes: 16 * 1024, any_status: false },
    Target { id: "youtube_img", url: "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg", min_bytes: 8 * 1024, any_status: false },
    Target { id: "youtube_video", url: "https://redirector.googlevideo.com/report_mapping?di=no", min_bytes: 16, any_status: false },
    Target { id: "youtubei", url: "https://youtubei.googleapis.com/generate_204", min_bytes: 0, any_status: true },
    Target { id: "discord", url: "https://discord.com/api/v9/experiments", min_bytes: 100, any_status: false },
    Target { id: "discord_cdn", url: "https://cdn.discordapp.com/embed/avatars/0.png", min_bytes: 500, any_status: false },
];

pub fn dial_socks5(proxy_addr: &str, host: &str, port: u16, timeout: Duration) -> Result<TcpStream, String> {
    let paddr = proxy_addr.parse().map_err(|e| format!("bad socks5 addr: {e}"))?;
    let mut s = TcpStream::connect_timeout(&paddr, timeout).map_err(|e| e.to_string())?;
    let _ = s.set_read_timeout(Some(timeout));
    let _ = s.set_write_timeout(Some(timeout));
    s.write_all(&[0x05, 0x01, 0x00]).map_err(|e| e.to_string())?;
    let mut greet = [0u8; 2];
    s.read_exact(&mut greet).map_err(|e| e.to_string())?;
    if greet != [0x05, 0x00] {
        return Err("socks5 auth rejected".into());
    }
    let mut req = vec![0x05, 0x01, 0x00];
    if let Ok(ip) = host.parse::<IpAddr>() {
        match ip {
            IpAddr::V4(v4) => {
                req.push(0x01);
                req.extend_from_slice(&v4.octets());
            }
            IpAddr::V6(v6) => {
                req.push(0x04);
                req.extend_from_slice(&v6.octets());
            }
        }
    } else {
        if host.is_empty() || host.len() > 255 {
            return Err("socks5 bad host".into());
        }
        req.push(0x03);
        req.push(host.len() as u8);
        req.extend_from_slice(host.as_bytes());
    }
    req.extend_from_slice(&port.to_be_bytes());
    s.write_all(&req).map_err(|e| e.to_string())?;

    let mut resp = [0u8; 4];
    s.read_exact(&mut resp).map_err(|e| e.to_string())?;
    if resp[0] != 0x05 || resp[1] != 0x00 {
        return Err(format!("socks5 error {}", resp[1]));
    }
    match resp[3] {
        0x01 => {
            let mut b = [0u8; 6];
            s.read_exact(&mut b).map_err(|e| e.to_string())?;
        }
        0x04 => {
            let mut b = [0u8; 18];
            s.read_exact(&mut b).map_err(|e| e.to_string())?;
        }
        0x03 => {
            let mut lb = [0u8; 1];
            s.read_exact(&mut lb).map_err(|e| e.to_string())?;
            let mut b = vec![0u8; lb[0] as usize + 2];
            s.read_exact(&mut b).map_err(|e| e.to_string())?;
        }
        other => return Err(format!("socks5 bad atyp {other}")),
    }
    Ok(s)
}

fn probe_via_socks5(proxy_addr: &str, url: &str, timeout: Duration, max_body: usize) -> Result<(u16, u64), String> {
    let parsed = parse_url(url)?;
    let tcp = dial_socks5(proxy_addr, &parsed.host, parsed.port, timeout)?;
    let req = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: Mozilla/5.0 (Linux; Android 14) BypassTunnel/1.5.1\r\nConnection: close\r\n\r\n",
        parsed.path, parsed.host
    );
    let mut raw = Vec::with_capacity(8192);
    let mut buf = [0u8; 4096];
    let mut header_end = None;
    let limit = max_body.saturating_add(16 * 1024);

    if parsed.https {
        let sni = ServerName::try_from(parsed.host.clone()).map_err(|e| e.to_string())?;
        let conn = ClientConnection::new(tls_client_config(), sni).map_err(|e| e.to_string())?;
        let mut tls = StreamOwned::new(conn, tcp);
        tls.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
        tls.flush().map_err(|e| e.to_string())?;
        read_http(&mut tls, &mut raw, &mut buf, &mut header_end, max_body, limit)?;
    } else {
        let mut tcp = tcp;
        tcp.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
        tcp.flush().map_err(|e| e.to_string())?;
        read_http(&mut tcp, &mut raw, &mut buf, &mut header_end, max_body, limit)?;
    }
    let Some(he) = header_end else {
        return Err("no HTTP headers".into());
    };
    let status = String::from_utf8_lossy(&raw[..he])
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    let body_bytes = raw.len().saturating_sub(he + 4).min(max_body) as u64;
    Ok((status, body_bytes))
}

fn read_http<S: Read>(
    stream: &mut S,
    raw: &mut Vec<u8>,
    buf: &mut [u8],
    header_end: &mut Option<usize>,
    max_body: usize,
    limit: usize,
) -> Result<(), String> {
    while raw.len() < limit {
        match stream.read(buf) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if header_end.is_none() {
                    *header_end = raw.windows(4).position(|w| w == b"\r\n\r\n");
                }
                if let Some(he) = *header_end {
                    if raw.len() - (he + 4) >= max_body {
                        break;
                    }
                }
            }
            Err(e)
                if e.kind() == io::ErrorKind::UnexpectedEof
                    || e.kind() == io::ErrorKind::WouldBlock
                    || e.kind() == io::ErrorKind::TimedOut =>
            {
                break
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

pub fn probe_all(
    targets: &[Target],
    socks5_addr: &str,
    timeout: Duration,
    protect: Option<ProtectFn>,
) -> Vec<ProbeResult> {
    let targets = if targets.is_empty() { DEFAULT_TARGETS } else { targets };
    let timeout = if timeout.is_zero() { Duration::from_secs(5) } else { timeout };

    thread::scope(|scope| {
        let handles: Vec<_> = targets
            .iter()
            .map(|t| {
                let p_ref = protect.as_ref();
                scope.spawn(move || {
                    let t0 = Instant::now();
                    let read_limit = (64 * 1024).max(t.min_bytes as usize);
                    let outcome = if !socks5_addr.is_empty() {
                        probe_via_socks5(socks5_addr, t.url, timeout, read_limit)
                    } else {
                        let headers = [("User-Agent", "Mozilla/5.0 (Linux; Android 14) BypassTunnel/1.5.1")];
                        request("GET", t.url, None, &headers, &[], timeout, read_limit, p_ref)
                            .map(|r| (r.status, r.body.len() as u64))
                    };
                    match outcome {
                        Ok((status, bytes)) => {
                            let ok = if t.any_status {
                                true
                            } else {
                                (200..400).contains(&status) && bytes >= t.min_bytes
                            };
                            let error = if !ok && (200..400).contains(&status) && bytes < t.min_bytes {
                                format!("short body: {bytes} < {} bytes", t.min_bytes)
                            } else {
                                String::new()
                            };
                            ProbeResult {
                                id: t.id.into(),
                                url: t.url.into(),
                                ok,
                                status_code: status,
                                bytes,
                                latency_ms: t0.elapsed().as_millis() as u64,
                                error,
                            }
                        }
                        Err(e) => ProbeResult {
                            id: t.id.into(),
                            url: t.url.into(),
                            ok: false,
                            status_code: 0,
                            bytes: 0,
                            latency_ms: t0.elapsed().as_millis() as u64,
                            error: e,
                        },
                    }
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    })
}

pub fn auto_select_dpi_preset(
    engine: &DpiEngine,
    listen_addr: &str,
    socket_dir: &str,
    protect: Option<ProtectFn>,
    targets: &[Target],
    timeout: Duration,
) -> Result<(String, Vec<PresetReport>), String> {
    let addr = if listen_addr.is_empty() { "127.0.0.1:1080" } else { listen_addr };
    let targets = if targets.is_empty() { DEFAULT_DPI_TARGETS } else { targets };
    let base_timeout = timeout.max(Duration::from_secs(4));

    let mut reports = Vec::new();
    let mut best: Option<(String, usize, u64, u64)> = None;

    for preset in DEFAULT_PRESETS {
        if preset.id == "direct" {
            continue;
        }
        engine.stop();
        if engine.start(addr, preset.id, socket_dir, protect.clone()).is_err() {
            reports.push(PresetReport {
                preset_id: preset.id.into(),
                passed: 0,
                total: targets.len(),
                bytes: 0,
                avg_latency_ms: 0,
                results: Vec::new(),
            });
            continue;
        }
        let t = if preset.args.contains(" -A") {
            base_timeout.max(Duration::from_secs(10))
        } else {
            base_timeout
        };
        let results = probe_all(targets, addr, t, None);
        let mut passed = 0usize;
        let mut lat_sum = 0u64;
        let mut byte_sum = 0u64;
        for r in &results {
            byte_sum += r.bytes;
            if r.ok {
                passed += 1;
                lat_sum += r.latency_ms;
            }
        }
        let avg_lat = if passed > 0 { lat_sum / passed as u64 } else { 0 };
        reports.push(PresetReport {
            preset_id: preset.id.into(),
            passed,
            total: targets.len(),
            bytes: byte_sum,
            avg_latency_ms: avg_lat,
            results,
        });
        let better = match &best {
            None => true,
            Some((_, bp, bb, bl)) => {
                passed > *bp
                    || (passed == *bp && byte_sum > *bb)
                    || (passed == *bp && byte_sum == *bb && passed > 0 && avg_lat < *bl)
            }
        };
        if better {
            best = Some((preset.id.into(), passed, byte_sum, avg_lat));
        }
        if passed == targets.len() && avg_lat < 3000 {
            return Ok((preset.id.into(), reports));
        }
    }

    let Some((best_id, _, _, _)) = best else {
        engine.stop();
        return Err("no working ciadpi preset found".into());
    };
    if engine.active_preset() != best_id || !engine.is_running() {
        engine.stop();
        engine.start(addr, &best_id, socket_dir, protect)?;
    }
    Ok((best_id, reports))
}
