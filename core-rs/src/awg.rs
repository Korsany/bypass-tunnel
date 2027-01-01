//! Userspace AmneziaWG (plain WG / 1.0 / 1.5 / 2.0) tunnel over `awgtun`.
//! Unlike Go `pkg/awg/tunnel.go`, this does NOT embed a second TCP/UDP stack:
//! it handles raw IP packets directly so `netstack` stays single-stack.

use crate::config::{AwgConfig, Interface};
use crate::net::{connect_udp_protected, ProtectFn};
use awgtun::amnezia::{Amnezia2Config, CpsChain, HeaderConfig, HeaderRange, JunkConfig, PaddingConfig};
use awgtun::noise::{Tunn, TunnResult};
use awgtun::x25519::{PublicKey, StaticSecret};
use base64::Engine;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

fn decode_key32(b64: &str) -> Result<[u8; 32], String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .map_err(|e| format!("bad base64 key: {e}"))?;
    bytes
        .try_into()
        .map_err(|_| "WG key must be 32 bytes".to_string())
}

fn parse_header_range(raw: &str, fallback: &str) -> Result<HeaderRange, String> {
    let s = raw.trim();
    let val = if s.is_empty() { fallback } else { s };
    HeaderRange::parse(val).map_err(|e| format!("bad header range {val:?}: {e}"))
}

pub fn build_amnezia2_config(iface: &Interface) -> Result<Amnezia2Config, String> {
    let mut cfg = Amnezia2Config::default();
    if iface.jc > 0 {
        let jmin = iface.jmin.max(0) as u16;
        let jmax = iface.jmax.max(iface.jmin) as u16;
        cfg.junk = JunkConfig::new(iface.jc as u16, jmin, jmax)
            .map_err(|e| format!("bad junk config: {e}"))?;
    }
    if iface.s.iter().any(|&v| v > 0) {
        cfg.paddings = PaddingConfig::new(
            iface.s[0].max(0) as u16,
            iface.s[1].max(0) as u16,
            iface.s[2].max(0) as u16,
            iface.s[3].max(0) as u16,
        )
        .map_err(|e| format!("bad padding config: {e}"))?;
    }
    if iface.h.iter().any(|s| !s.trim().is_empty()) {
        cfg.headers = HeaderConfig::new(
            parse_header_range(&iface.h[0], "1")?,
            parse_header_range(&iface.h[1], "2")?,
            parse_header_range(&iface.h[2], "3")?,
            parse_header_range(&iface.h[3], "4")?,
        )
        .map_err(|e| format!("bad header config: {e}"))?;
    }
    let parse_i = |raw: &str| -> Result<Option<CpsChain>, String> {
        let s = raw.trim();
        if s.is_empty() {
            Ok(None)
        } else {
            CpsChain::parse(s)
                .map(Some)
                .map_err(|e| format!("bad CPS chain {s:?}: {e}"))
        }
    };
    cfg.init_packets.i1 = parse_i(&iface.i[0])?;
    cfg.init_packets.i2 = parse_i(&iface.i[1])?;
    cfg.init_packets.i3 = parse_i(&iface.i[2])?;
    cfg.init_packets.i4 = parse_i(&iface.i[3])?;
    cfg.init_packets.i5 = parse_i(&iface.i[4])?;
    Ok(cfg)
}

pub type InboundIpCallback = Arc<dyn Fn(Vec<u8>) + Send + Sync>;

pub struct AwgTunnel {
    profile: String,
    mtu: u16,
    local_ips: Vec<IpAddr>,
    running: Arc<AtomicBool>,
    keepalive_paused: Arc<(Mutex<bool>, Condvar)>,
    tunn: Arc<Mutex<Tunn>>,
    udp: UdpSocket,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl AwgTunnel {
    pub fn start(
        cfg: &AwgConfig,
        endpoint: SocketAddr,
        protect: Option<ProtectFn>,
        on_inbound: InboundIpCallback,
    ) -> Result<Arc<Self>, String> {
        let priv_bytes = decode_key32(&cfg.interface.private_key)?;
        let pub_bytes = decode_key32(&cfg.peer.public_key)?;
        let psk = if cfg.peer.preshared_key.trim().is_empty() {
            None
        } else {
            Some(decode_key32(&cfg.peer.preshared_key)?)
        };
        let keepalive = if cfg.peer.persistent_keepalive > 0 {
            Some(cfg.peer.persistent_keepalive.min(u16::MAX as i64) as u16)
        } else {
            None
        };
        let amn = build_amnezia2_config(&cfg.interface)?;
        let mut tunn = Tunn::new_with_amnezia(
            StaticSecret::from(priv_bytes),
            PublicKey::from(pub_bytes),
            psk,
            keepalive,
            1,
            None,
            amn,
        )
        .map_err(|e| format!("awgtun init: {e}"))?;

        let mtu = if cfg.interface.mtu >= 576 && cfg.interface.mtu <= 9000 {
            cfg.interface.mtu as u16
        } else {
            1280
        };
        tunn.set_mtu(mtu as u32);

        let local_ips: Vec<IpAddr> = cfg
            .interface
            .address
            .iter()
            .filter_map(|raw| {
                let ip_part = raw.split('/').next().unwrap_or(raw).trim();
                ip_part.parse::<IpAddr>().ok()
            })
            .collect();
        if local_ips.is_empty() {
            return Err("AWG config missing valid Interface.Address".into());
        }

        let udp = connect_udp_protected(endpoint, Duration::from_millis(250), protect.as_ref())
            .map_err(|e| format!("awg udp connect {endpoint}: {e}"))?;

        let running = Arc::new(AtomicBool::new(true));
        let keepalive_paused = Arc::new((Mutex::new(false), Condvar::new()));
        let tunn = Arc::new(Mutex::new(tunn));

        let rx_sock = udp.try_clone().map_err(|e| format!("udp clone: {e}"))?;
        let rx_run = running.clone();
        let rx_tunn = tunn.clone();
        let rx_thread = thread::spawn(move || {
            let mut in_buf = vec![0u8; 65535];
            let mut out_buf = vec![0u8; 65535];
            while rx_run.load(Ordering::Acquire) {
                match rx_sock.recv(&mut in_buf) {
                    Ok(n) if n > 0 => {
                        let mut to_send = Vec::new();
                        let mut inbound_ip = None;
                        {
                            let mut t = rx_tunn.lock().unwrap_or_else(|e| e.into_inner());
                            match t.decapsulate(None, &in_buf[..n], &mut out_buf) {
                                TunnResult::WriteToNetwork(d) => {
                                    to_send.push(d.to_vec());
                                    while let TunnResult::WriteToNetwork(d2) =
                                        t.decapsulate(None, &[], &mut out_buf)
                                    {
                                        to_send.push(d2.to_vec());
                                    }
                                }
                                TunnResult::WriteToTunnelV4(d, _)
                                | TunnResult::WriteToTunnelV6(d, _) => {
                                    inbound_ip = Some(d.to_vec());
                                }
                                _ => {}
                            }
                        }
                        for pkt in to_send {
                            let _ = rx_sock.send(&pkt);
                        }
                        if let Some(ip_pkt) = inbound_ip {
                            on_inbound(ip_pkt);
                        }
                    }
                    Ok(_) => {}
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            || e.kind() == std::io::ErrorKind::TimedOut =>
                    {
                        continue;
                    }
                    Err(_) => break,
                }
            }
        });

        let tm_sock = udp.try_clone().map_err(|e| format!("udp clone timer: {e}"))?;
        let tm_run = running.clone();
        let tm_paused = keepalive_paused.clone();
        let tm_tunn = tunn.clone();
        let timer_thread = thread::spawn(move || {
            let mut out_buf = vec![0u8; 2048];
            let (lock, cv) = &*tm_paused;
            while tm_run.load(Ordering::Acquire) {
                let mut paused = lock.lock().unwrap_or_else(|e| e.into_inner());
                if *paused {
                    paused = cv.wait_while(paused, |p| *p && tm_run.load(Ordering::Acquire))
                        .unwrap_or_else(|e| e.into_inner());
                    drop(paused);
                    continue;
                }
                let (_g, _) = cv
                    .wait_timeout(paused, Duration::from_millis(250))
                    .unwrap_or_else(|e| e.into_inner());
                if !tm_run.load(Ordering::Acquire) {
                    break;
                }
                let mut to_send = Vec::new();
                {
                    let mut t = tm_tunn.lock().unwrap_or_else(|e| e.into_inner());
                    if let TunnResult::WriteToNetwork(d) = t.update_timers(&mut out_buf) {
                        to_send.push(d.to_vec());
                    }
                    while let TunnResult::WriteToNetwork(d) = t.decapsulate(None, &[], &mut out_buf)
                    {
                        to_send.push(d.to_vec());
                    }
                }
                for pkt in to_send {
                    let _ = tm_sock.send(&pkt);
                }
            }
        });

        Ok(Arc::new(Self {
            profile: cfg.name.clone(),
            mtu,
            local_ips,
            running,
            keepalive_paused,
            tunn,
            udp,
            threads: Mutex::new(vec![rx_thread, timer_thread]),
        }))
    }

    pub fn profile(&self) -> &str {
        &self.profile
    }

    pub fn mtu(&self) -> u16 {
        self.mtu
    }

    pub fn local_ips(&self) -> &[IpAddr] {
        &self.local_ips
    }

    pub fn local_ipv4(&self) -> Option<std::net::Ipv4Addr> {
        self.local_ips.iter().find_map(|ip| match ip {
            IpAddr::V4(v4) => Some(*v4),
            IpAddr::V6(_) => None,
        })
    }

    pub fn local_ipv6(&self) -> Option<std::net::Ipv6Addr> {
        self.local_ips.iter().find_map(|ip| match ip {
            IpAddr::V4(_) => None,
            IpAddr::V6(v6) => Some(*v6),
        })
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub fn initiate_handshake(&self) -> Result<(), String> {
        let mut out = vec![0u8; 2048];
        let mut pkts = Vec::new();
        {
            let mut t = self.tunn.lock().unwrap_or_else(|e| e.into_inner());
            if let TunnResult::WriteToNetwork(d) = t.format_handshake_initiation(&mut out, true) {
                pkts.push(d.to_vec());
            }
            while let TunnResult::WriteToNetwork(d) = t.decapsulate(None, &[], &mut out) {
                pkts.push(d.to_vec());
            }
        }
        for p in pkts {
            self.udp.send(&p).map_err(|e| format!("awg hs send: {e}"))?;
        }
        Ok(())
    }

    pub fn send_ip(&self, ip_packet: &[u8]) -> Result<(), String> {
        if !self.is_running() {
            return Err("AWG tunnel is stopped".into());
        }
        let mut out = vec![0u8; ip_packet.len() + 512];
        let mut pkts = Vec::new();
        {
            let mut t = self.tunn.lock().unwrap_or_else(|e| e.into_inner());
            match t.encapsulate(ip_packet, &mut out) {
                TunnResult::WriteToNetwork(d) => pkts.push(d.to_vec()),
                TunnResult::Err(e) => return Err(format!("awg encapsulate: {e:?}")),
                _ => {}
            }
            while let TunnResult::WriteToNetwork(d) = t.decapsulate(None, &[], &mut out) {
                pkts.push(d.to_vec());
            }
        }
        for p in pkts {
            self.udp.send(&p).map_err(|e| format!("awg send: {e}"))?;
        }
        Ok(())
    }

    pub fn last_handshake_age_sec(&self) -> i64 {
        if !self.is_running() {
            return -1;
        }
        let (since, _, _, _, _) = self.tunn.lock().unwrap_or_else(|e| e.into_inner()).stats();
        since.map(|d| d.as_secs() as i64).unwrap_or(-1)
    }

    pub fn set_keepalive_paused(&self, paused: bool) {
        let (lock, cv) = &*self.keepalive_paused;
        *lock.lock().unwrap_or_else(|e| e.into_inner()) = paused;
        cv.notify_all();
    }

    pub fn stats(&self) -> (i64, usize, usize, f32, Option<u32>) {
        let (since, tx, rx, loss, rtt) = self.tunn.lock().unwrap_or_else(|e| e.into_inner()).stats();
        (since.map(|d| d.as_secs() as i64).unwrap_or(-1), tx, rx, loss, rtt)
    }

    pub fn stop(&self) {
        if !self.running.swap(false, Ordering::AcqRel) {
            return;
        }
        let (_, cv) = &*self.keepalive_paused;
        cv.notify_all();
        let handles: Vec<_> = self
            .threads
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
            .collect();
        for h in handles {
            let _ = h.join();
        }
    }
}

impl Drop for AwgTunnel {
    fn drop(&mut self) {
        self.stop();
    }
}
