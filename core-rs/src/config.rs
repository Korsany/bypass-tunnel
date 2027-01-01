//! Port of core/pkg/config (awg.go, uapi.go). Behaviour must match Go.

use base64::engine::{general_purpose::GeneralPurposeConfig, GeneralPurpose};
use base64::{alphabet, Engine};
use std::io::Read;
use std::net::{IpAddr, ToSocketAddrs};
use std::path::Path;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct AwgConfig {
    pub name: String,
    pub interface: Interface,
    pub peer: Peer,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Interface {
    pub private_key: String,
    pub address: Vec<String>,
    pub dns: Vec<String>,
    pub mtu: i64,
    pub jc: i64,
    pub jmin: i64,
    pub jmax: i64,
    /// S1..S4
    pub s: [i64; 4],
    /// H1..H4
    pub h: [String; 4],
    /// I1..I5
    pub i: [String; 5],
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Peer {
    pub public_key: String,
    pub preshared_key: String,
    pub allowed_ips: Vec<String>,
    pub endpoint: String,
    pub persistent_keepalive: i64,
}

const MAX_LINE: usize = 1024 * 1024;

pub fn parse_conf(name: &str, data: &[u8]) -> Result<AwgConfig, String> {
    let mut cfg = AwgConfig { name: name.into(), ..Default::default() };
    let mut section = String::new();
    for (n, raw) in String::from_utf8_lossy(data).split('\n').enumerate() {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        if raw.len() > MAX_LINE {
            return Err(format!("{name}: scan error: bufio.Scanner: token too long"));
        }
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(s) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = s.trim().to_lowercase();
            continue;
        }
        let at = format!("{name}:{}", n + 1);
        let Some((key, val)) = line.split_once('=') else {
            return Err(format!("{at}: invalid line {line:?}"));
        };
        let (key, val) = (key.trim().to_lowercase(), val.trim());
        match section.as_str() {
            "interface" => interface_field(&mut cfg.interface, &key, val),
            "peer" => peer_field(&mut cfg.peer, &key, val),
            _ => Err(format!("unexpected key {key:?} outside [Interface]/[Peer]")),
        }
        .map_err(|e| format!("{at}: {e}"))?;
    }
    cfg.validate().map_err(|e| format!("{name}: {e}"))?;
    Ok(cfg)
}

pub fn parse_zip(path: &Path) -> Result<Vec<AwgConfig>, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for idx in 0..zip.len() {
        let mut f = zip.by_index(idx).map_err(|e| e.to_string())?;
        let full = f.name().to_string();
        if f.is_dir() || !full.to_lowercase().ends_with(".conf") {
            continue;
        }
        let mut data = Vec::new();
        f.read_to_end(&mut data).map_err(|e| format!("read {full}: {e}"))?;
        let base = full.rsplit(['/', '\\']).next().unwrap_or(&full);
        out.push(parse_conf(base, &data)?);
    }
    if out.is_empty() {
        return Err("zip archive contains no .conf files".into());
    }
    Ok(out)
}

impl AwgConfig {
    pub fn validate(&self) -> Result<(), String> {
        let missing = if self.interface.private_key.is_empty() {
            "Interface.PrivateKey"
        } else if self.interface.address.is_empty() {
            "Interface.Address"
        } else if self.peer.public_key.is_empty() {
            "Peer.PublicKey"
        } else if self.peer.endpoint.is_empty() {
            "Peer.Endpoint"
        } else {
            return Ok(());
        };
        Err(format!("missing {missing}"))
    }

    /// UAPI text. An empty `resolved` means: resolve the endpoint here.
    pub fn to_uapi(&self, resolved: &str) -> Result<String, String> {
        self.validate()?;
        let (i, p) = (&self.interface, &self.peer);
        let private = key_hex(&i.private_key).map_err(|e| format!("invalid Interface.PrivateKey: {e}"))?;
        let public = key_hex(&p.public_key).map_err(|e| format!("invalid Peer.PublicKey: {e}"))?;
        let endpoint = if resolved.is_empty() {
            resolve_endpoint(&p.endpoint).map_err(|e| format!("resolve endpoint {:?}: {e}", p.endpoint))?
        } else {
            resolved.to_string()
        };

        let mut out = String::new();
        let mut kv = |k: &str, v: &str| {
            out.push_str(k);
            out.push('=');
            out.push_str(v);
            out.push('\n');
        };
        kv("private_key", &private);
        let ints = [("jc", i.jc), ("jmin", i.jmin), ("jmax", i.jmax), ("s1", i.s[0]), ("s2", i.s[1]), ("s3", i.s[2]), ("s4", i.s[3])];
        for (k, v) in ints {
            if v > 0 {
                kv(k, &v.to_string());
            }
        }
        for (n, v) in i.h.iter().enumerate().filter(|(_, v)| !v.is_empty()) {
            kv(&format!("h{}", n + 1), v);
        }
        for (n, v) in i.i.iter().enumerate().filter(|(_, v)| !v.is_empty()) {
            kv(&format!("i{}", n + 1), v);
        }
        kv("replace_peers", "true");
        kv("public_key", &public);
        if !p.preshared_key.is_empty() {
            let psk = key_hex(&p.preshared_key).map_err(|e| format!("invalid Peer.PresharedKey: {e}"))?;
            kv("preshared_key", &psk);
        }
        kv("endpoint", &endpoint);
        if p.persistent_keepalive > 0 {
            kv("persistent_keepalive_interval", &p.persistent_keepalive.to_string());
        }
        for ip in &p.allowed_ips {
            kv("allowed_ip", ip);
        }
        Ok(out)
    }
}

fn interface_field(c: &mut Interface, key: &str, val: &str) -> Result<(), String> {
    match key {
        "privatekey" => c.private_key = val.into(),
        "address" => c.address = csv(val),
        "dns" => c.dns = csv(val),
        "mtu" => c.mtu = int(key, val)?,
        "jc" => c.jc = u16_int(key, val)?,
        "jmin" => c.jmin = u16_int(key, val)?,
        "jmax" => c.jmax = u16_int(key, val)?,
        "s1" | "s2" | "s3" | "s4" => c.s[slot(key)] = u16_int(key, val)?,
        "h1" | "h2" | "h3" | "h4" => c.h[slot(key)] = val.into(),
        "i1" | "i2" | "i3" | "i4" | "i5" => c.i[slot(key)] = val.into(),
        _ => {}
    }
    Ok(())
}

/// "s3" -> 2. Only for keys already matched above.
fn slot(key: &str) -> usize {
    usize::from(key.as_bytes()[1] - b'1')
}

fn peer_field(p: &mut Peer, key: &str, val: &str) -> Result<(), String> {
    match key {
        "publickey" => p.public_key = val.into(),
        "presharedkey" => p.preshared_key = val.into(),
        "allowedips" => p.allowed_ips = csv(val),
        "endpoint" => p.endpoint = val.into(),
        "persistentkeepalive" => p.persistent_keepalive = int(key, val)?,
        _ => {}
    }
    Ok(())
}

fn int(key: &str, val: &str) -> Result<i64, String> {
    val.parse().map_err(|_| format!("invalid integer for {key}: {val:?}"))
}

fn u16_int(key: &str, val: &str) -> Result<i64, String> {
    let v = int(key, val)?;
    if !(0..=u16::MAX as i64).contains(&v) {
        return Err(format!("{key} out of range (0..={}): {v}", u16::MAX));
    }
    Ok(v)
}

fn csv(val: &str) -> Vec<String> {
    val.split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
}

fn key_hex(b64: &str) -> Result<String, String> {
    // Go's StdEncoding accepts non-zero trailing bits.
    let engine = GeneralPurpose::new(&alphabet::STANDARD, GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true));
    let raw = engine.decode(b64.trim()).map_err(|e| e.to_string())?;
    if raw.len() != 32 {
        return Err("key must be 32 bytes".into());
    }
    Ok(raw.iter().map(|b| format!("{b:02x}")).collect())
}

/// Numeric ip:port, IPv4 preferred like net.ResolveUDPAddr.
pub fn resolve_endpoint(endpoint: &str) -> Result<String, String> {
    let bad = || format!("address {endpoint}: invalid host:port");
    let (host, port) = match endpoint.strip_prefix('[') {
        Some(rest) => rest.split_once("]:").ok_or_else(bad)?,
        None => endpoint.rsplit_once(':').filter(|(h, _)| !h.contains(':')).ok_or_else(bad)?,
    };
    if host.is_empty() {
        return Err(bad());
    }
    let port: u16 = port.parse().map_err(|_| bad())?;
    if host.parse::<IpAddr>().is_ok() {
        return Ok(endpoint.to_string());
    }
    let all: Vec<_> = (host, port).to_socket_addrs().map_err(|e| e.to_string())?.collect();
    all.iter().find(|a| a.is_ipv4()).or(all.first()).map(ToString::to_string).ok_or_else(bad)
}
