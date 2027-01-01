//! Port of core/pkg/warpgen/warpgen.go.
//! Registers a fresh Cloudflare WARP X25519 keypair via HTTPS (`crate::http`)
//! and returns a ready-to-import AmneziaWG .conf string. Zero new dependencies.

use crate::http::request;
use crate::net::ProtectFn;
use awgtun::x25519::{PublicKey, StaticSecret};
use base64::Engine;
use serde::Deserialize;
use std::io::Read;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Default)]
pub struct Options {
    /// "awg2", "awg3", "awg31", "wg"
    pub profile_type: String,
    /// "1111", "8888", "bezmezhau", "geodema", "geohide", "malw"
    pub dns_preset: String,
    pub include_ipv6: bool,
    pub protect: Option<ProtectFn>,
}

const WARP_ENDPOINTS: &[&str] = &[
    "162.159.192.1:2408",
    "162.159.193.1:2408",
    "162.159.195.1:2408",
    "188.114.96.1:7559",
    "188.114.97.1:1701",
    "188.114.98.1:4500",
    "188.114.99.5:3138",
    "8.35.211.3:968",
    "8.35.211.10:2408",
    "8.39.125.3:3581",
];

fn dns_preset(key: &str) -> (&'static str, &'static str, &'static str) {
    match key {
        "8888" => ("8888", "8.8.8.8, 8.8.4.4", "2001:4860:4860::8888, 2001:4860:4860::8844"),
        "bezmezhau" => ("bezmezhau", "143.20.64.55, 31.58.216.201", ""),
        "geodema" => ("geodema", "2.27.169.10, 2.27.169.11", ""),
        "geohide" => ("geohide", "37.221.93.141, 37.221.93.128, 45.13.237.213, 31.25.239.132, 143.20.64.192", ""),
        "malw" => ("malw", "179.254.166.171, 164.5.224.81", "2a12:bec4:1bb0:27dd::2, 2a13:82c0:0:d::3"),
        _ => ("1111", "1.1.1.1, 1.0.0.1", "2606:4700:4700::1111, 2606:4700:4700::1001"),
    }
}

fn fill_random(buf: &mut [u8]) -> Result<(), String> {
    let mut off = 0;
    while off < buf.len() {
        let n = unsafe {
            libc::getrandom(
                buf[off..].as_mut_ptr() as *mut libc::c_void,
                buf.len() - off,
                0,
            )
        };
        if n > 0 {
            off += n as usize;
            continue;
        }
        if n < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            if err.raw_os_error() == Some(libc::ENOSYS) {
                let mut f = std::fs::File::open("/dev/urandom")
                    .map_err(|e| format!("open urandom: {e}"))?;
                return f
                    .read_exact(&mut buf[off..])
                    .map_err(|e| format!("read urandom: {e}"));
            }
            return Err(format!("getrandom: {err}"));
        }
    }
    Ok(())
}

fn rand_range(lo: u32, hi: u32) -> Result<u32, String> {
    if hi <= lo {
        return Ok(lo);
    }
    let span = (hi - lo) as u64 + 1;
    let total = u32::MAX as u64 + 1;
    let limit = total - (total % span);
    let mut b = [0u8; 4];
    loop {
        fill_random(&mut b)?;
        let v = u32::from_ne_bytes(b) as u64;
        if v < limit {
            return Ok(lo + (v % span) as u32);
        }
    }
}

fn iso8601_utc_now() -> String {
    let dur = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = dur.as_secs();
    let ms = dur.subsec_millis();
    // Howard Hinnant civil-from-days algorithm (UTC, zero chrono dep).
    let days = (secs / 86_400) as i64;
    let sod = secs % 86_400;
    let hh = sod / 3_600;
    let mm = (sod % 3_600) / 60;
    let ss = sod % 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}.{ms:03}Z")
}

#[derive(Deserialize)]
struct RegResponse {
    config: RegConfig,
}
#[derive(Deserialize)]
struct RegConfig {
    interface: RegInterface,
    peers: Vec<RegPeer>,
}
#[derive(Deserialize)]
struct RegInterface {
    addresses: RegAddrs,
}
#[derive(Deserialize)]
struct RegAddrs {
    #[serde(default)]
    v4: String,
    #[serde(default)]
    v6: String,
}
#[derive(Deserialize)]
struct RegPeer {
    #[serde(default)]
    public_key: String,
}

/// Returns `(filename, conf_text)`.
pub fn generate(opts: &Options) -> Result<(String, String), String> {
    let mut priv_bytes = [0u8; 32];
    fill_random(&mut priv_bytes)?;
    let secret = StaticSecret::from(priv_bytes);
    let public = PublicKey::from(&secret);
    let priv_b64 = base64::engine::general_purpose::STANDARD.encode(secret.to_bytes());
    let pub_b64 = base64::engine::general_purpose::STANDARD.encode(public.as_bytes());

    let body = serde_json::json!({
        "key": pub_b64,
        "install_id": "",
        "fcm_token": "",
        "tos": iso8601_utc_now(),
        "type": "Android",
        "locale": "en_US",
        "model": "PC",
        "warp_enabled": true,
    })
    .to_string();

    let headers = [
        ("Content-Type", "application/json"),
        ("User-Agent", "okhttp/3.12.1"),
        ("CF-Client-Version", "a-6.11-2223"),
    ];
    let resp = request(
        "POST",
        "https://api.cloudflareclient.com/v0a2158/reg",
        None,
        &headers,
        body.as_bytes(),
        Duration::from_secs(12),
        64 * 1024,
        opts.protect.as_ref(),
    )?;
    if !(200..300).contains(&resp.status) {
        let msg = String::from_utf8_lossy(&resp.body);
        return Err(format!("WARP API HTTP {}: {}", resp.status, msg.trim()));
    }
    let reg: RegResponse =
        serde_json::from_slice(&resp.body).map_err(|e| format!("decode WARP response: {e}"))?;
    let peer_pub = reg
        .config
        .peers
        .first()
        .map(|p| p.public_key.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or("WARP API returned no peer public key")?;

    let v4 = {
        let s = reg.config.interface.addresses.v4.trim();
        if s.is_empty() { "172.16.0.2" } else { s }
    };
    let v6 = reg.config.interface.addresses.v6.trim();

    let (dns_key, dns_v4, dns_v6) = dns_preset(&opts.dns_preset.trim().to_ascii_lowercase());
    let profile_type = match opts.profile_type.trim().to_ascii_lowercase().as_str() {
        "awg2" => "awg2",
        "awg3" => "awg3",
        "awg31" => "awg31",
        "wg" => "wg",
        _ => "awg2",
    };

    let (addr, dns, allowed_ips) = if opts.include_ipv6 {
        let a = if v6.is_empty() { v4.to_string() } else { format!("{v4}, {v6}") };
        let d = if dns_v6.is_empty() { dns_v4.to_string() } else { format!("{dns_v4}, {dns_v6}") };
        (a, d, "0.0.0.0/0, ::/0")
    } else {
        (v4.to_string(), dns_v4.to_string(), "0.0.0.0/0")
    };

    let endpoint = WARP_ENDPOINTS[rand_range(0, (WARP_ENDPOINTS.len() - 1) as u32)? as usize];
    let mut out = format!(
        "[Interface]\nPrivateKey = {priv_b64}\nAddress = {addr}\nDNS = {dns}\nMTU = 1280\n"
    );
    if profile_type != "wg" {
        out.push_str("S1 = 0\nS2 = 0\nS3 = 0\nS4 = 0\n");
        out.push_str("Jc = 6\nJmin = 10\nJmax = 50\n");
        out.push_str("H1 = 1\nH2 = 2\nH3 = 3\nH4 = 4\n");
        out.push_str("I1 = <b 0xc50000000108><r 8><b 0x00004400><r 48>\n");
    }
    if profile_type == "awg3" || profile_type == "awg31" {
        out.push_str(&format!(
            "ContentPaddingAddition = {}\nRekeyAfterTime = {}\nRekeyTimeout = 8\nRejectAfterTime = {}\nKeepaliveTimeout = {}\nMaxHandshakeAttempts = {}\n",
            rand_range(36, 84)?,
            rand_range(120, 140)?,
            rand_range(172, 185)?,
            rand_range(10, 18)?,
            rand_range(20, 26)?,
        ));
    }
    if profile_type == "awg31" {
        out.push_str("RandomTrailers = on\nDisableCookies = on\n");
    }
    out.push_str(&format!(
        "\n[Peer]\nPublicKey = {peer_pub}\nAllowedIPs = {allowed_ips}\nEndpoint = {endpoint}\n"
    ));

    Ok((format!("warp_{profile_type}_{dns_key}.conf"), out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_format_valid() {
        let s = iso8601_utc_now();
        assert_eq!(s.len(), 24);
        assert!(s.ends_with('Z'));
        assert_eq!(&s[4..5], "-");
        assert_eq!(&s[10..11], "T");
    }
}
