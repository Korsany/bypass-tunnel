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
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

fn decode_key32(b64: &str) -> Result<[u8; 32], String> {
    let engine = base64::engine::GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        base64::engine::GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true),
    );
    let bytes = engine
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

fn to_u16_field(name: &str, val: i64) -> Result<u16, String> {
    u16::try_from(val).map_err(|_| format!("bad {name}: {val} out of range 0..=65535"))
}

pub fn build_amnezia2_config(iface: &Interface) -> Result<Amnezia2Config, String> {
    let mut cfg = Amnezia2Config::default();
    if iface.jc < 0 {
        return Err(format!("bad jc: {} out of range 0..=65535", iface.jc));
    }
    if iface.jc > 0 {
        let jc = to_u16_field("jc", iface.jc)?;
        let jmin = to_u16_field("jmin", iface.jmin)?;
        let jmax = to_u16_field("jmax", iface.jmax)?;
        cfg.junk = JunkConfig::new(jc, jmin, jmax)
            .map_err(|e| format!("bad junk config: {e}"))?;
    }
    if iface.s.iter().any(|&v| v != 0) {
        cfg.paddings = PaddingConfig::new(
            to_u16_field("s1", iface.s[0])?,
            to_u16_field("s2", iface.s[1])?,
            to_u16_field("s3", iface.s[2])?,
            to_u16_field("s4", iface.s[3])?,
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

/// Collects queued pre-handshake packets (`I1..I5` + junk via `poll_outgoing_packet()`)
/// BEFORE `primary` and BEFORE every drained packet, matching `awgtun`'s contract and `amneziawg-go`.
fn drain_pre_then_primary(
    t: &mut Tunn,
    out: &mut [u8],
    primary: Option<Vec<u8>>,
) -> (Vec<Vec<u8>>, Option<String>) {
    let mut pkts = Vec::new();
    let mut err = None;
    while let Some(pre) = t.poll_outgoing_packet() {
        pkts.push(pre);
    }
    if let Some(p) = primary {
        pkts.push(p);
    }
    loop {
        match t.decapsulate(None, &[], out) {
            TunnResult::WriteToNetwork(d) => {
                let p = d.to_vec();
                while let Some(pre) = t.poll_outgoing_packet() {
                    pkts.push(pre);
                }
                pkts.push(p);
            }
            TunnResult::Err(e) => {
                err = Some(format!("drain:{e:?}"));
                break;
            }
            _ => break,
        }
    }
    (pkts, err)
}

pub struct AwgTunnel {
    profile: String,
    mtu: u16,
    local_ips: Vec<IpAddr>,
    running: Arc<AtomicBool>,
    keepalive_paused: Arc<(Mutex<bool>, Condvar)>,
    tunn: Arc<Mutex<Tunn>>,
    udp: UdpSocket,
    udp_tx: Arc<AtomicU64>,
    udp_rx: Arc<AtomicU64>,
    last_err: Arc<Mutex<String>>,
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
        let udp_tx = Arc::new(AtomicU64::new(0));
        let udp_rx = Arc::new(AtomicU64::new(0));
        let last_err = Arc::new(Mutex::new(String::new()));

        let rx_sock = udp.try_clone().map_err(|e| format!("udp clone: {e}"))?;
        let rx_run = running.clone();
        let rx_tunn = tunn.clone();
        let rx_cnt = udp_rx.clone();
        let tx_cnt_rx = udp_tx.clone();
        let rx_err = last_err.clone();
        let rx_thread = thread::spawn(move || {
            let mut in_buf = vec![0u8; 65535];
            let mut out_buf = vec![0u8; 65535];
            while rx_run.load(Ordering::Acquire) {
                match rx_sock.recv(&mut in_buf) {
                    Ok(n) if n > 0 => {
                        rx_cnt.fetch_add(1, Ordering::Relaxed);
                        let mut to_send = Vec::new();
                        let mut inbound_ip = None;
                        let mut drain_err = None;
                        {
                            let mut t = rx_tunn.lock().unwrap_or_else(|e| e.into_inner());
                            match t.decapsulate(None, &in_buf[..n], &mut out_buf) {
                                TunnResult::WriteToNetwork(d) => {
                                    let p = d.to_vec();
                                    let (pkts, err) = drain_pre_then_primary(&mut t, &mut out_buf, Some(p));
                                    to_send = pkts;
                                    drain_err = err;
                                }
                                TunnResult::WriteToTunnelV4(d, _)
                                | TunnResult::WriteToTunnelV6(d, _) => {
                                    inbound_ip = Some(d.to_vec());
                                }
                                TunnResult::Err(e) => {
                                    *rx_err.lock().unwrap_or_else(|e| e.into_inner()) = format!("decap:{e:?}");
                                }
                                _ => {}
                            }
                        }
                        if let Some(e) = drain_err {
                            *rx_err.lock().unwrap_or_else(|e| e.into_inner()) = e;
                        }
                        for pkt in to_send {
                            match rx_sock.send(&pkt) {
                                Ok(_) => { tx_cnt_rx.fetch_add(1, Ordering::Relaxed); }
                                Err(e) => { *rx_err.lock().unwrap_or_else(|e| e.into_inner()) = format!("rtx:{e}"); }
                            }
                        }
                        if let Some(ip_pkt) = inbound_ip {
                            on_inbound(ip_pkt);
                        }
                    }
                    Ok(_) => {}
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            || e.kind() == std::io::ErrorKind::TimedOut
                            || e.kind() == std::io::ErrorKind::Interrupted =>
                    {
                        continue;
                    }
                    Err(e) => {
                        *rx_err.lock().unwrap_or_else(|e| e.into_inner()) = format!("recv:{e}");
                        break;
                    }
                }
            }
        });

        let tm_sock = udp.try_clone().map_err(|e| format!("udp clone timer: {e}"))?;
        let tm_run = running.clone();
        let tm_paused = keepalive_paused.clone();
        let tm_tunn = tunn.clone();
        let tm_tx = udp_tx.clone();
        let tm_err = last_err.clone();
        let timer_thread = thread::spawn(move || {
            let mut out_buf = vec![0u8; 8192];
            let (lock, cv) = &*tm_paused;
            while tm_run.load(Ordering::Acquire) {
                let is_paused = {
                    let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                    let wait_dur = if *guard {
                        Duration::from_secs(1)
                    } else {
                        Duration::from_millis(250)
                    };
                    let (guard, _) = cv
                        .wait_timeout(guard, wait_dur)
                        .unwrap_or_else(|e| e.into_inner());
                    *guard
                };
                if !tm_run.load(Ordering::Acquire) {
                    break;
                }
                if is_paused {
                    let should_tick = {
                        let t = tm_tunn.lock().unwrap_or_else(|e| e.into_inner());
                        let (since, _, _, _, _) = t.stats();
                        since.map(|d| d.as_secs() > 120).unwrap_or(true)
                    };
                    if !should_tick {
                        continue;
                    }
                }
                let (to_send, timer_err) = {
                    let mut t = tm_tunn.lock().unwrap_or_else(|e| e.into_inner());
                    let mut err = None;
                    let primary = match t.update_timers(&mut out_buf) {
                        TunnResult::WriteToNetwork(d) => Some(d.to_vec()),
                        TunnResult::Err(e) => {
                            err = Some(format!("timer:{e:?}"));
                            None
                        }
                        _ => None,
                    };
                    let (pkts, drain_err) = drain_pre_then_primary(&mut t, &mut out_buf, primary);
                    (pkts, err.or(drain_err))
                };
                if let Some(e) = timer_err {
                    *tm_err.lock().unwrap_or_else(|e| e.into_inner()) = e;
                }
                for pkt in to_send {
                    match tm_sock.send(&pkt) {
                        Ok(_) => { tm_tx.fetch_add(1, Ordering::Relaxed); }
                        Err(e) => { *tm_err.lock().unwrap_or_else(|e| e.into_inner()) = format!("ttx:{e}"); }
                    }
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
            udp_tx,
            udp_rx,
            last_err,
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

    pub fn diag(&self) -> String {
        let tx = self.udp_tx.load(Ordering::Relaxed);
        let rx = self.udp_rx.load(Ordering::Relaxed);
        let err = self.last_err.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if err.is_empty() {
            format!("tx={tx} rx={rx}")
        } else {
            format!("tx={tx} rx={rx} {err}")
        }
    }

    pub fn initiate_handshake(&self, force: bool) -> Result<(), String> {
        let mut out = vec![0u8; 8192];
        let (pkts, drain_err) = {
            let mut t = self.tunn.lock().unwrap_or_else(|e| e.into_inner());
            let primary = match t.format_handshake_initiation(&mut out, force) {
                TunnResult::WriteToNetwork(d) => Some(d.to_vec()),
                TunnResult::Err(e) => return Err(format!("awg hs init: {e:?}")),
                _ => None,
            };
            drain_pre_then_primary(&mut t, &mut out, primary)
        };
        if let Some(e) = drain_err {
            *self.last_err.lock().unwrap_or_else(|e| e.into_inner()) = e;
        }
        for p in pkts {
            self.udp.send(&p).map_err(|e| {
                *self.last_err.lock().unwrap_or_else(|e| e.into_inner()) = format!("hssend:{e}");
                format!("awg hs send: {e}")
            })?;
            self.udp_tx.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }

    pub fn send_ip(&self, ip_packet: &[u8]) -> Result<(), String> {
        if !self.is_running() {
            return Err("AWG tunnel is stopped".into());
        }
        let mut out = vec![0u8; (ip_packet.len() + 1024).max(8192)];
        let (pkts, drain_err) = {
            let mut t = self.tunn.lock().unwrap_or_else(|e| e.into_inner());
            let primary = match t.encapsulate(ip_packet, &mut out) {
                TunnResult::WriteToNetwork(d) => Some(d.to_vec()),
                TunnResult::Err(e) => return Err(format!("awg encapsulate: {e:?}")),
                _ => None,
            };
            drain_pre_then_primary(&mut t, &mut out, primary)
        };
        if let Some(e) = drain_err {
            *self.last_err.lock().unwrap_or_else(|e| e.into_inner()) = e;
        }
        for p in pkts {
            self.udp.send(&p).map_err(|e| format!("awg send: {e}"))?;
            self.udp_tx.fetch_add(1, Ordering::Relaxed);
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
