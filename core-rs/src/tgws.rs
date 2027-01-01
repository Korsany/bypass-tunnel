//! Port of core/pkg/tgws (obfuscated.go, ws.go, pool.go, proxy.go).
//! Local MTProto-over-WebSocket proxy using rustls + ring and single-thread poll() bridging.

use crate::http::tls_client_config;
use crate::net::{connect_tcp_host_protected, connect_tcp_protected, ProtectFn};
use aes::cipher::{KeyIvInit, StreamCipher};
use aes::Aes256;
use base64::Engine;
use rustls::pki_types::ServerName;
use rustls::{ClientConnection, StreamOwned};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

type Aes256Ctr = ctr::Ctr128BE<Aes256>;

const HANDSHAKE_LEN: usize = 64;
const SKIP_LEN: usize = 8;
const PREKEY_LEN: usize = 32;
const IV_LEN: usize = 16;
const PROTO_TAG_POS: usize = 56;
const DC_IDX_POS: usize = 60;

const PROTO_ABRIDGED: [u8; 4] = [0xef, 0xef, 0xef, 0xef];
const PROTO_INTERMEDIATE: [u8; 4] = [0xee, 0xee, 0xee, 0xee];
const PROTO_SECURE: [u8; 4] = [0xdd, 0xdd, 0xdd, 0xdd];

const WS_OP_CONT: u8 = 0x0;
const WS_OP_BINARY: u8 = 0x2;
const WS_OP_CLOSE: u8 = 0x8;
const WS_OP_PING: u8 = 0x9;
const WS_OP_PONG: u8 = 0xA;
const WS_MAX_MSG_LEN: usize = 16 * 1024 * 1024;

const POOL_PER_KEY: usize = 2;
const POOL_MAX_AGE: Duration = Duration::from_secs(75);

const DIRECT_WS_TIMEOUT: Duration = Duration::from_millis(2200);
const CF_WORKER_TIMEOUT: Duration = Duration::from_millis(4000);
const DIRECT_TCP_TIMEOUT: Duration = Duration::from_millis(3000);
const HAPPY_EYEBALLS_WAIT: Duration = Duration::from_millis(450);
const DIRECT_COOLDOWN: Duration = Duration::from_secs(300);
const WORKER_DNS_TTL: Duration = Duration::from_secs(300);

const BRIDGE_WRITE_TIMEOUT: Duration = Duration::from_secs(15);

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
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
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

fn dc_default_ip(dc_id: i32, test_dc: bool) -> Option<&'static str> {
    if test_dc {
        return match dc_id {
            1 => Some("149.154.175.10"),
            2 => Some("149.154.167.40"),
            3 => Some("149.154.175.117"),
            _ => None,
        };
    }
    match dc_id {
        1 => Some("149.154.175.50"),
        2 => Some("149.154.167.51"),
        3 => Some("149.154.175.100"),
        4 => Some("149.154.167.91"),
        5 => Some("149.154.171.5"),
        203 => Some("91.105.192.100"),
        _ => None,
    }
}

fn dc_ws_ip(dc_id: i32, test_dc: bool) -> Option<&'static str> {
    if test_dc {
        return dc_default_ip(dc_id, true);
    }
    match dc_id {
        2 | 4 => Some("149.154.167.220"),
        _ => dc_default_ip(dc_id, false),
    }
}

fn has_dc_redirect(dc_id: i32) -> bool {
    matches!(dc_id, 2 | 4)
}

fn ws_domains(mut dc_id: i32, is_media: bool) -> Vec<String> {
    if dc_id == 203 {
        dc_id = 2;
    }
    if !is_media {
        vec![format!("kws{dc_id}.web.telegram.org")]
    } else {
        vec![
            format!("kws{dc_id}-1.web.telegram.org"),
            format!("kws{dc_id}.web.telegram.org"),
        ]
    }
}

struct ClientHandshake {
    dc_id: i32,
    dc_idx: i16,
    is_media: bool,
    proto_tag: [u8; 4],
    client_dec: Aes256Ctr,
    client_enc: Aes256Ctr,
}

struct RelayHandshake {
    init_packet: [u8; HANDSHAKE_LEN],
    relay_enc: Aes256Ctr,
    relay_dec: Aes256Ctr,
}

fn sha256_two(a: &[u8], b: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(a);
    h.update(b);
    h.finalize().into()
}

fn parse_client_handshake(handshake: &[u8], secret: &[u8]) -> Result<ClientHandshake, String> {
    if handshake.len() != HANDSHAKE_LEN {
        return Err("invalid handshake length".into());
    }
    let prekey_and_iv = &handshake[SKIP_LEN..SKIP_LEN + PREKEY_LEN + IV_LEN];
    let dec_key = sha256_two(&prekey_and_iv[..PREKEY_LEN], secret);
    let mut dec_stream =
        Aes256Ctr::new_from_slices(&dec_key, &prekey_and_iv[PREKEY_LEN..]).map_err(|e| e.to_string())?;

    let mut decrypted = [0u8; HANDSHAKE_LEN];
    decrypted.copy_from_slice(handshake);
    dec_stream.apply_keystream(&mut decrypted);

    let tag: [u8; 4] = decrypted[PROTO_TAG_POS..PROTO_TAG_POS + 4].try_into().unwrap();
    if tag != PROTO_ABRIDGED && tag != PROTO_INTERMEDIATE && tag != PROTO_SECURE {
        return Err("unsupported MTProto transport tag or bad secret".into());
    }
    let dc_idx = i16::from_le_bytes([decrypted[DC_IDX_POS], decrypted[DC_IDX_POS + 1]]);
    let is_media = dc_idx < 0;
    let dc_id = (dc_idx as i32).abs();
    if dc_id == 0 {
        return Err("invalid DC id 0".into());
    }

    let rev: Vec<u8> = prekey_and_iv.iter().rev().copied().collect();
    let enc_key = sha256_two(&rev[..PREKEY_LEN], secret);
    let enc_stream = Aes256Ctr::new_from_slices(&enc_key, &rev[PREKEY_LEN..]).map_err(|e| e.to_string())?;

    Ok(ClientHandshake {
        dc_id,
        dc_idx,
        is_media,
        proto_tag: tag,
        client_dec: dec_stream,
        client_enc: enc_stream,
    })
}

fn generate_relay_handshake(proto_tag: [u8; 4], dc_idx: i16) -> Result<RelayHandshake, String> {
    let mut rnd = [0u8; HANDSHAKE_LEN];
    loop {
        fill_random(&mut rnd)?;
        if rnd[0] == 0xef || &rnd[4..8] == [0, 0, 0, 0] {
            continue;
        }
        let p4 = &rnd[..4];
        if p4 == b"HEAD"
            || p4 == b"POST"
            || p4 == b"GET "
            || p4 == b"OPTI"
            || p4 == [0xee; 4]
            || p4 == [0xdd; 4]
            || p4 == [0x16, 0x03, 0x01, 0x02]
        {
            continue;
        }
        break;
    }

    let prekey_and_iv = &rnd[SKIP_LEN..SKIP_LEN + PREKEY_LEN + IV_LEN];
    let mut enc_stream = Aes256Ctr::new_from_slices(&prekey_and_iv[..PREKEY_LEN], &prekey_and_iv[PREKEY_LEN..])
        .map_err(|e| e.to_string())?;

    let mut keystream = rnd;
    enc_stream.apply_keystream(&mut keystream);

    let mut tail_plain = [0u8; 8];
    tail_plain[..4].copy_from_slice(&proto_tag);
    tail_plain[4..6].copy_from_slice(&dc_idx.to_le_bytes());
    fill_random(&mut tail_plain[6..8])?;

    let mut init_packet = rnd;
    for i in 0..8 {
        let ks_byte = keystream[PROTO_TAG_POS + i] ^ rnd[PROTO_TAG_POS + i];
        init_packet[PROTO_TAG_POS + i] = tail_plain[i] ^ ks_byte;
    }

    let rev: Vec<u8> = prekey_and_iv.iter().rev().copied().collect();
    let dec_stream = Aes256Ctr::new_from_slices(&rev[..PREKEY_LEN], &rev[PREKEY_LEN..])
        .map_err(|e| e.to_string())?;

    Ok(RelayHandshake {
        init_packet,
        relay_enc: enc_stream,
        relay_dec: dec_stream,
    })
}

fn tune_tcp(s: &TcpStream) {
    let _ = s.set_nodelay(true);
    let fd = s.as_raw_fd();
    let buf: libc::c_int = 256 * 1024;
    unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_RCVBUF,
            &buf as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_SNDBUF,
            &buf as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
    }
}

struct WsConn {
    tls: StreamOwned<ClientConnection, TcpStream>,
    rx_buf: Vec<u8>,
    frag: Vec<u8>,
    pending_pongs: Vec<Vec<u8>>,
    closed: bool,
}

impl WsConn {
    fn dial(
        target_host: &str,
        domain: &str,
        path: &str,
        timeout: Duration,
        protect: Option<&ProtectFn>,
    ) -> Result<Self, String> {
        let tcp = match target_host.parse::<IpAddr>() {
            Ok(ip) => connect_tcp_protected(SocketAddr::new(ip, 443), timeout, protect),
            Err(_) => connect_tcp_host_protected(target_host, 443, timeout, protect),
        }
        .map_err(|e| format!("ws tcp {target_host}: {e}"))?;
        tune_tcp(&tcp);
        let _ = tcp.set_read_timeout(Some(timeout));
        let _ = tcp.set_write_timeout(Some(timeout));

        let sni = ServerName::try_from(domain.to_string()).map_err(|e| e.to_string())?;
        let conn = ClientConnection::new(tls_client_config(), sni).map_err(|e| e.to_string())?;
        let mut tls = StreamOwned::new(conn, tcp);

        let mut key_bytes = [0u8; 16];
        fill_random(&mut key_bytes)?;
        let ws_key = base64::engine::general_purpose::STANDARD.encode(key_bytes);

        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: {domain}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {ws_key}\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Protocol: binary\r\n\r\n"
        );
        tls.write_all(req.as_bytes()).map_err(|e| format!("ws upgrade write: {e}"))?;
        tls.flush().map_err(|e| format!("ws upgrade flush: {e}"))?;

        let mut buf = Vec::with_capacity(1024);
        let mut tmp = [0u8; 1024];
        let header_end = loop {
            let n = match tls.read(&mut tmp) {
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(format!("ws upgrade read: {e}")),
            };
            if n == 0 {
                return Err("EOF during WS upgrade".into());
            }
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
            if buf.len() > 16 * 1024 {
                return Err("WS upgrade headers too large".into());
            }
        };
        let status_line = String::from_utf8_lossy(&buf[..header_end])
            .lines()
            .next()
            .unwrap_or("")
            .to_string();
        if status_line.split_whitespace().nth(1) != Some("101") {
            return Err(format!("unexpected WS status: {status_line}"));
        }
        // Clear handshake timeouts so idle connections are not killed after 2.2s/4.0s.
        let _ = tls.sock.set_read_timeout(None);
        let _ = tls.sock.set_write_timeout(None);
        let leftover = buf[header_end + 4..].to_vec();
        Ok(Self {
            tls,
            rx_buf: leftover,
            frag: Vec::new(),
            pending_pongs: Vec::new(),
            closed: false,
        })
    }

    fn write_frame(&mut self, opcode: u8, payload: &[u8]) -> io::Result<()> {
        if self.closed {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "ws closed"));
        }
        if opcode >= 0x08 && payload.len() > 125 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "WS control frame payload exceeds 125 bytes",
            ));
        }
        let mut mask = [0u8; 4];
        fill_random(&mut mask).map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;
        let n = payload.len();
        let mut frame = Vec::with_capacity(14 + n);
        frame.push(0x80 | opcode);
        if n < 126 {
            frame.push(0x80 | (n as u8));
        } else if n <= 65535 {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(n as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(n as u64).to_be_bytes());
        }
        frame.extend_from_slice(&mask);
        let off = frame.len();
        frame.resize(off + n, 0);
        for i in 0..n {
            frame[off + i] = payload[i] ^ mask[i & 3];
        }
        self.tls.write_all(&frame)?;
        loop {
            match self.tls.flush() {
                Ok(()) => return Ok(()),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
    }

    fn write_binary(&mut self, payload: &[u8]) -> io::Result<()> {
        self.write_frame(WS_OP_BINARY, payload)
    }

    fn flush_pongs(&mut self) -> io::Result<()> {
        if self.pending_pongs.is_empty() {
            return Ok(());
        }
        let pongs = std::mem::take(&mut self.pending_pongs);
        let _ = self.tls.sock.set_nonblocking(false);
        let _ = self.tls.sock.set_write_timeout(Some(BRIDGE_WRITE_TIMEOUT));
        let mut res = Ok(());
        for payload in pongs {
            if let Err(e) = self.write_frame(WS_OP_PONG, &payload) {
                res = Err(e);
                break;
            }
        }
        let _ = self.tls.sock.set_nonblocking(true);
        res
    }

    fn try_pop_frame(&mut self) -> Result<Option<Vec<u8>>, io::Error> {
        loop {
            if self.rx_buf.len() < 2 {
                return Ok(None);
            }
            let fin = self.rx_buf[0] & 0x80 != 0;
            let op = self.rx_buf[0] & 0x0F;
            let masked = self.rx_buf[1] & 0x80 != 0;
            let mut plen = (self.rx_buf[1] & 0x7F) as usize;
            let mut idx = 2;
            if plen == 126 {
                if self.rx_buf.len() < 4 {
                    return Ok(None);
                }
                plen = u16::from_be_bytes([self.rx_buf[2], self.rx_buf[3]]) as usize;
                idx = 4;
            } else if plen == 127 {
                if self.rx_buf.len() < 10 {
                    return Ok(None);
                }
                let p64 = u64::from_be_bytes(self.rx_buf[2..10].try_into().unwrap());
                if p64 > WS_MAX_MSG_LEN as u64 {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "WS frame too large"));
                }
                plen = p64 as usize;
                idx = 10;
            }
            if plen > WS_MAX_MSG_LEN {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "WS frame too large"));
            }
            let mask = if masked {
                if self.rx_buf.len() < idx + 4 {
                    return Ok(None);
                }
                let m: [u8; 4] = self.rx_buf[idx..idx + 4].try_into().unwrap();
                idx += 4;
                Some(m)
            } else {
                None
            };
            if self.rx_buf.len() < idx + plen {
                return Ok(None);
            }
            let mut data = self.rx_buf[idx..idx + plen].to_vec();
            self.rx_buf.drain(..idx + plen);
            if let Some(m) = mask {
                for (i, b) in data.iter_mut().enumerate() {
                    *b ^= m[i & 3];
                }
            }
            match op {
                WS_OP_PING => {
                    if data.len() > 125 {
                        return Err(io::Error::new(io::ErrorKind::InvalidData, "WS ping too large"));
                    }
                    if self.pending_pongs.len() >= 64 {
                        self.pending_pongs.remove(0);
                    }
                    self.pending_pongs.push(data);
                }
                WS_OP_PONG => continue,
                WS_OP_CLOSE => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "ws close")),
                WS_OP_BINARY | WS_OP_CONT => {
                    if fin && self.frag.is_empty() {
                        return Ok(Some(data));
                    }
                    self.frag.extend_from_slice(&data);
                    if self.frag.len() > WS_MAX_MSG_LEN {
                        return Err(io::Error::new(io::ErrorKind::InvalidData, "WS frag too large"));
                    }
                    if fin {
                        let msg = std::mem::take(&mut self.frag);
                        return Ok(Some(msg));
                    }
                }
                _ => continue,
            }
        }
    }

    fn close(&mut self) {
        self.closed = true;
        let _ = self.tls.sock.shutdown(std::net::Shutdown::Both);
    }
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
struct DcKey {
    dc_id: i32,
    is_media: bool,
}

struct PooledWs {
    conn: WsConn,
    created: Instant,
}

struct PoolState {
    idle: HashMap<DcKey, Vec<PooledWs>>,
    refilling: HashMap<DcKey, bool>,
    closed: bool,
}

struct WsPool {
    state: Mutex<PoolState>,
}

impl WsPool {
    fn new() -> Self {
        Self {
            state: Mutex::new(PoolState {
                idle: HashMap::new(),
                refilling: HashMap::new(),
                closed: false,
            }),
        }
    }

    fn get<F>(self: &Arc<Self>, key: DcKey, dial: F) -> Option<WsConn>
    where
        F: Fn() -> Result<WsConn, String> + Send + 'static,
    {
        let now = Instant::now();
        let (got, need_refill) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.closed {
                return None;
            }
            let mut found = None;
            if let Some(bucket) = st.idle.get_mut(&key) {
                while !bucket.is_empty() {
                    let mut item = bucket.remove(0);
                    if now.duration_since(item.created) < POOL_MAX_AGE && !item.conn.closed {
                        found = Some(item.conn);
                        break;
                    }
                    item.conn.close();
                }
            }
            let len = st.idle.get(&key).map(|v| v.len()).unwrap_or(0);
            let refill = len < POOL_PER_KEY && !st.refilling.get(&key).copied().unwrap_or(false);
            if refill {
                st.refilling.insert(key, true);
            }
            (found, refill)
        };
        if need_refill {
            let me = self.clone();
            thread::spawn(move || me.refill(key, dial));
        }
        got
    }

    fn warmup<F>(self: &Arc<Self>, key: DcKey, dial: F)
    where
        F: Fn() -> Result<WsConn, String> + Send + 'static,
    {
        let go = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let len = st.idle.get(&key).map(|v| v.len()).unwrap_or(0);
            if st.closed || st.refilling.get(&key).copied().unwrap_or(false) || len >= POOL_PER_KEY {
                false
            } else {
                st.refilling.insert(key, true);
                true
            }
        };
        if go {
            let me = self.clone();
            thread::spawn(move || me.refill(key, dial));
        }
    }

    fn refill<F>(&self, key: DcKey, dial: F)
    where
        F: Fn() -> Result<WsConn, String>,
    {
        struct RefillGuard<'a> {
            pool: &'a WsPool,
            key: DcKey,
        }
        impl Drop for RefillGuard<'_> {
            fn drop(&mut self) {
                self.pool
                    .state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .refilling
                    .remove(&self.key);
            }
        }
        let _guard = RefillGuard { pool: self, key };
        for _ in 0..POOL_PER_KEY {
            {
                let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                let len = st.idle.get(&key).map(|v| v.len()).unwrap_or(0);
                if st.closed || len >= POOL_PER_KEY {
                    break;
                }
            }
            let Ok(mut ws) = dial() else { break };
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let len = st.idle.get(&key).map(|v| v.len()).unwrap_or(0);
            if st.closed || len >= POOL_PER_KEY {
                drop(st);
                ws.close();
                break;
            }
            st.idle.entry(key).or_default().push(PooledWs { conn: ws, created: Instant::now() });
        }
    }

    fn reopen(&self) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.closed = false;
    }

    fn close_all(&self) {
        let all = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.closed = true;
            std::mem::take(&mut st.idle)
        };
        for (_, bucket) in all {
            for mut item in bucket {
                item.conn.close();
            }
        }
    }
}

#[derive(Clone, Default)]
pub struct TgwsConfig {
    pub listen_addr: String,
    pub secret_hex: String,
    pub cf_worker_domains: Vec<String>,
    pub test_dc: bool,
    pub protect: Option<ProtectFn>,
}

struct SharedProxy {
    secret: Vec<u8>,
    secret_hex: String,
    cf_workers: Vec<String>,
    test_dc: bool,
    protect: Option<ProtectFn>,
    pool: Arc<WsPool>,
    direct_blocked_to: Mutex<HashMap<DcKey, Instant>>,
    worker_ip_cache: Mutex<HashMap<String, (String, Instant)>>,
}

impl SharedProxy {
    fn is_direct_blocked(&self, key: DcKey) -> bool {
        self.direct_blocked_to
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .is_some_and(|until| Instant::now() < *until)
    }

    fn mark_direct_blocked(&self, key: DcKey) {
        self.direct_blocked_to
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, Instant::now() + DIRECT_COOLDOWN);
    }

    fn resolve_worker_host(&self, domain: &str) -> String {
        let now = Instant::now();
        if let Some((ip, exp)) = self
            .worker_ip_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(domain)
            .cloned()
        {
            if now < exp {
                return ip;
            }
        }
        if let Ok(addrs) = (domain, 443).to_socket_addrs() {
            for a in addrs {
                if let IpAddr::V4(v4) = a.ip() {
                    let ip = v4.to_string();
                    self.worker_ip_cache
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(domain.into(), (ip.clone(), now + WORKER_DNS_TTL));
                    return ip;
                }
            }
        }
        domain.to_string()
    }

    fn dial_telegram_ws(&self, dc_id: i32, is_media: bool) -> Result<WsConn, String> {
        let ip = dc_ws_ip(dc_id, self.test_dc).ok_or_else(|| format!("unknown DC {dc_id}"))?;
        let path = if self.test_dc { "/apiws_test" } else { "/apiws" };
        let mut last_err = String::from("no WS domains");
        for domain in ws_domains(dc_id, is_media) {
            match WsConn::dial(ip, &domain, path, DIRECT_WS_TIMEOUT, self.protect.as_ref()) {
                Ok(ws) => return Ok(ws),
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    }

    fn dial_cf_worker(&self, dc_id: i32) -> Result<WsConn, String> {
        if self.cf_workers.is_empty() || self.test_dc {
            return Err("no CF worker domains configured".into());
        }
        let dst = dc_default_ip(dc_id, false).ok_or_else(|| format!("unknown DC {dc_id}"))?;
        let path = format!("/apiws?dst={dst}&dc={dc_id}");
        let mut last_err = String::from("no valid CF worker domain");
        for domain in &self.cf_workers {
            let host = self.resolve_worker_host(domain);
            match WsConn::dial(&host, domain, &path, CF_WORKER_TIMEOUT, self.protect.as_ref()) {
                Ok(ws) => return Ok(ws),
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    }

    fn connect_ws(self: &Arc<Self>, dc_id: i32, is_media: bool) -> Result<WsConn, String> {
        let key = DcKey { dc_id, is_media };
        let has_workers = !self.cf_workers.is_empty() && !self.test_dc;
        if has_workers && (!has_dc_redirect(dc_id) || self.is_direct_blocked(key)) {
            if let Ok(ws) = self.dial_cf_worker(dc_id) {
                return Ok(ws);
            }
            return self.dial_telegram_ws(dc_id, is_media);
        }
        if !has_workers {
            return self.dial_telegram_ws(dc_id, is_media);
        }

        // Happy-Eyeballs race: try direct kws first; start CF Worker after 450ms or failure.
        let (tx, rx) = mpsc::channel::<(bool, Result<WsConn, String>)>();
        let me_d = self.clone();
        let tx_d = tx.clone();
        thread::spawn(move || {
            let _ = tx_d.send((true, me_d.dial_telegram_ws(dc_id, is_media)));
        });

        let mut worker_started = false;
        let mut pending = 1usize;
        let mut last_err = String::from("WS connect failed");
        let start = Instant::now();
        while pending > 0 {
            let recv = if !worker_started {
                let left = HAPPY_EYEBALLS_WAIT.saturating_sub(start.elapsed());
                rx.recv_timeout(left).ok()
            } else {
                rx.recv().ok()
            };
            match recv {
                Some((is_direct, Ok(ws))) => {
                    if !is_direct {
                        self.mark_direct_blocked(key);
                    }
                    return Ok(ws);
                }
                Some((is_direct, Err(e))) => {
                    pending -= 1;
                    last_err = e;
                    if is_direct {
                        self.mark_direct_blocked(key);
                        if !worker_started {
                            worker_started = true;
                            pending += 1;
                            let me_w = self.clone();
                            let tx_w = tx.clone();
                            thread::spawn(move || {
                                let _ = tx_w.send((false, me_w.dial_cf_worker(dc_id)));
                            });
                        }
                    }
                }
                None if !worker_started => {
                    worker_started = true;
                    pending += 1;
                    let me_w = self.clone();
                    let tx_w = tx.clone();
                    thread::spawn(move || {
                        let _ = tx_w.send((false, me_w.dial_cf_worker(dc_id)));
                    });
                }
                None => break,
            }
        }
        Err(last_err)
    }

    fn handle_client(self: &Arc<Self>, mut client: TcpStream) {
        tune_tcp(&client);
        let _ = client.set_read_timeout(Some(Duration::from_secs(10)));
        let mut init_buf = [0u8; HANDSHAKE_LEN];
        if client.read_exact(&mut init_buf).is_err() {
            return;
        }
        let _ = client.set_read_timeout(None);
        let Ok(ch) = parse_client_handshake(&init_buf, &self.secret) else {
            return;
        };

        let key = DcKey { dc_id: ch.dc_id, is_media: ch.is_media };
        let me_dial = self.clone();
        let ws = self
            .pool
            .get(key, move || me_dial.connect_ws(ch.dc_id, ch.is_media))
            .or_else(|| self.connect_ws(ch.dc_id, ch.is_media).ok());

        if let Some(mut ws) = ws {
            if let Ok(rh) = generate_relay_handshake(ch.proto_tag, ch.dc_idx) {
                if ws.write_binary(&rh.init_packet).is_ok() {
                    bridge_client_ws(client, ws, ch, rh);
                    return;
                }
            }
            ws.close();
            if let Ok(mut fresh) = self.connect_ws(ch.dc_id, ch.is_media) {
                if let Ok(rh2) = generate_relay_handshake(ch.proto_tag, ch.dc_idx) {
                    if fresh.write_binary(&rh2.init_packet).is_ok() {
                        bridge_client_ws(client, fresh, ch, rh2);
                        return;
                    }
                }
                fresh.close();
            }
        }

        // Direct protected TCP fallback to Telegram DC:443.
        let Some(ip_s) = dc_default_ip(ch.dc_id, self.test_dc) else { return };
        let Ok(addr) = format!("{ip_s}:443").parse() else { return };
        let Ok(mut upstream) = connect_tcp_protected(addr, DIRECT_TCP_TIMEOUT, self.protect.as_ref()) else {
            return;
        };
        tune_tcp(&upstream);
        let Ok(mut rh) = generate_relay_handshake(ch.proto_tag, ch.dc_idx) else { return };
        let _ = upstream.set_write_timeout(Some(BRIDGE_WRITE_TIMEOUT));
        if upstream.write_all(&rh.init_packet).is_err() {
            return;
        }
        let _ = client.set_read_timeout(None);
        let _ = client.set_write_timeout(Some(BRIDGE_WRITE_TIMEOUT));
        let _ = upstream.set_read_timeout(None);
        let _ = upstream.set_write_timeout(Some(BRIDGE_WRITE_TIMEOUT));
        bridge_client_tcp(client, upstream, ch, &mut rh);
    }
}

/// Single-thread non-blocking poll() bridge between Telegram client TCP and rustls WsConn.
fn bridge_client_ws(mut client: TcpStream, mut ws: WsConn, mut ch: ClientHandshake, mut rh: RelayHandshake) {
    let _ = client.set_read_timeout(None);
    let _ = client.set_write_timeout(Some(BRIDGE_WRITE_TIMEOUT));
    let _ = ws.tls.sock.set_read_timeout(None);
    let _ = ws.tls.sock.set_write_timeout(Some(BRIDGE_WRITE_TIMEOUT));
    let _ = client.set_nonblocking(true);
    let _ = ws.tls.sock.set_nonblocking(true);
    let mut cbuf = [0u8; 32 * 1024];
    let mut wbuf = [0u8; 32 * 1024];

    'bridge: loop {
        // Drain any frames already sitting in rx_buf / rustls before blocking in poll().
        let mut need_immediate_poll = false;
        loop {
            match ws.try_pop_frame() {
                Ok(Some(mut msg)) => {
                    if ws.flush_pongs().is_err() {
                        break 'bridge;
                    }
                    if !msg.is_empty() {
                        rh.relay_dec.apply_keystream(&mut msg);
                        ch.client_enc.apply_keystream(&mut msg);
                        let _ = client.set_nonblocking(false);
                        let _ = client.set_write_timeout(Some(BRIDGE_WRITE_TIMEOUT));
                        let ok = client.write_all(&msg).is_ok();
                        let _ = client.set_nonblocking(true);
                        if !ok {
                            break 'bridge;
                        }
                    }
                }
                Ok(None) => {
                    if ws.flush_pongs().is_err() {
                        break 'bridge;
                    }
                    break;
                }
                Err(_) => break 'bridge,
            }
        }
        // Check if rustls still holds unread plaintext records internally.
        if let Ok(io_state) = ws.tls.conn.process_new_packets() {
            if io_state.plaintext_bytes_to_read() > 0 {
                need_immediate_poll = true;
            }
        }

        let mut fds = [
            libc::pollfd { fd: client.as_raw_fd(), events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: ws.tls.sock.as_raw_fd(), events: libc::POLLIN, revents: 0 },
        ];
        let timeout_ms = if need_immediate_poll { 0 } else { 1000 };
        let pr = unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout_ms) };
        if pr < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            break 'bridge;
        }
        // client -> WS
        if (fds[0].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR)) != 0 {
            match client.read(&mut cbuf) {
                Ok(0) => break 'bridge,
                Ok(n) => {
                    let chunk = &mut cbuf[..n];
                    ch.client_dec.apply_keystream(chunk);
                    rh.relay_enc.apply_keystream(chunk);
                    let _ = ws.tls.sock.set_nonblocking(false);
                    let _ = ws.tls.sock.set_write_timeout(Some(BRIDGE_WRITE_TIMEOUT));
                    let ok = ws.write_binary(chunk).is_ok();
                    let _ = ws.tls.sock.set_nonblocking(true);
                    if !ok {
                        break 'bridge;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => break 'bridge,
            }
        }
        // WS -> client (also drain when rustls had buffered plaintext)
        if need_immediate_poll || (fds[1].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR)) != 0 {
            loop {
                match ws.tls.read(&mut wbuf) {
                    Ok(0) => break 'bridge,
                    Ok(n) => ws.rx_buf.extend_from_slice(&wbuf[..n]),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(_) => break 'bridge,
                }
            }
        }
    }
    ws.close();
    let _ = client.shutdown(std::net::Shutdown::Both);
}

fn bridge_client_tcp(client: TcpStream, upstream: TcpStream, ch: ClientHandshake, rh: &mut RelayHandshake) {
    let _ = client.set_read_timeout(None);
    let _ = client.set_write_timeout(Some(BRIDGE_WRITE_TIMEOUT));
    let _ = upstream.set_read_timeout(None);
    let _ = upstream.set_write_timeout(Some(BRIDGE_WRITE_TIMEOUT));

    let Ok(mut c_r) = client.try_clone() else { return };
    let mut c_w = client;
    let Ok(mut u_r) = upstream.try_clone() else { return };
    let mut u_w = upstream;

    let mut enc_c2u = ch.client_dec;
    let mut enc_u2c = ch.client_enc;
    let mut rel_enc = rh.relay_enc.clone();
    let mut rel_dec = rh.relay_dec.clone();

    let t1 = thread::spawn(move || {
        let mut buf = [0u8; 32 * 1024];
        let mut had_err = false;
        loop {
            match c_r.read(&mut buf) {
                Ok(0) => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    had_err = true;
                    break;
                }
                Ok(n) => {
                    let chunk = &mut buf[..n];
                    enc_c2u.apply_keystream(chunk);
                    rel_enc.apply_keystream(chunk);
                    if u_w.write_all(chunk).is_err() {
                        had_err = true;
                        break;
                    }
                }
            }
        }
        if had_err {
            let _ = c_r.shutdown(std::net::Shutdown::Both);
            let _ = u_w.shutdown(std::net::Shutdown::Both);
        } else {
            let _ = u_w.shutdown(std::net::Shutdown::Write);
        }
    });
    let mut buf = [0u8; 32 * 1024];
    let mut had_err = false;
    loop {
        match u_r.read(&mut buf) {
            Ok(0) => break,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => {
                had_err = true;
                break;
            }
            Ok(n) => {
                let chunk = &mut buf[..n];
                rel_dec.apply_keystream(chunk);
                enc_u2c.apply_keystream(chunk);
                if c_w.write_all(chunk).is_err() {
                    had_err = true;
                    break;
                }
            }
        }
    }
    if had_err {
        let _ = u_r.shutdown(std::net::Shutdown::Both);
        let _ = c_w.shutdown(std::net::Shutdown::Both);
    } else {
        let _ = c_w.shutdown(std::net::Shutdown::Write);
    }
    let _ = t1.join();
}

pub struct TgwsProxy {
    shared: Arc<SharedProxy>,
    running: Arc<AtomicBool>,
    op_lock: Mutex<()>,
    listen: Mutex<String>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl TgwsProxy {
    pub fn new(cfg: TgwsConfig) -> Result<Self, String> {
        let secret = if cfg.secret_hex.trim().is_empty() {
            let mut s = vec![0u8; 16];
            fill_random(&mut s)?;
            s
        } else {
            let s = hex::decode(cfg.secret_hex.trim()).map_err(|e| format!("bad secret hex: {e}"))?;
            if s.len() != 16 {
                return Err("secret must be 16-byte hex string".into());
            }
            s
        };
        let secret_hex = hex::encode(&secret);
        let cf_workers: Vec<String> = cfg
            .cf_worker_domains
            .into_iter()
            .map(|raw| {
                let s = raw
                    .trim()
                    .trim_start_matches("https://")
                    .trim_start_matches("http://");
                let s = s.split(['/', '?', '#']).next().unwrap_or(s);
                let s = if let Some(r) = s.strip_prefix('[') {
                    r.split(']').next().unwrap_or(r)
                } else if let Some((h, port)) = s.rsplit_once(':') {
                    if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) {
                        h
                    } else {
                        s
                    }
                } else {
                    s
                };
                s.trim().to_string()
            })
            .filter(|s| !s.is_empty())
            .collect();
        let listen = if cfg.listen_addr.trim().is_empty() {
            "127.0.0.1:1443".into()
        } else {
            cfg.listen_addr.trim().into()
        };
        Ok(Self {
            shared: Arc::new(SharedProxy {
                secret,
                secret_hex,
                cf_workers,
                test_dc: cfg.test_dc,
                protect: cfg.protect,
                pool: Arc::new(WsPool::new()),
                direct_blocked_to: Mutex::new(HashMap::new()),
                worker_ip_cache: Mutex::new(HashMap::new()),
            }),
            running: Arc::new(AtomicBool::new(false)),
            op_lock: Mutex::new(()),
            listen: Mutex::new(listen),
            thread: Mutex::new(None),
        })
    }

    pub fn start(&self) -> Result<String, String> {
        let _op = self.op_lock.lock().unwrap_or_else(|e| e.into_inner());
        if self.running.load(Ordering::Acquire) {
            return Ok(self.proxy_link());
        }
        let addr = self.listen.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let ln = TcpListener::bind(&addr).map_err(|e| format!("tgws bind {addr}: {e}"))?;
        let actual = ln.local_addr().map_err(|e| e.to_string())?.to_string();
        ln.set_nonblocking(true).map_err(|e| e.to_string())?;
        *self.listen.lock().unwrap_or_else(|e| e.into_inner()) = actual;
        self.shared.pool.reopen();
        self.running.store(true, Ordering::Release);

        if !self.shared.test_dc {
            for dc_id in [2, 4] {
                let s = self.shared.clone();
                self.shared.pool.warmup(DcKey { dc_id, is_media: false }, move || s.connect_ws(dc_id, false));
            }
        }

        let run = self.running.clone();
        let shared = self.shared.clone();
        let handle = thread::spawn(move || {
            while run.load(Ordering::Acquire) {
                match ln.accept() {
                    Ok((stream, _)) => {
                        let s = shared.clone();
                        thread::spawn(move || s.handle_client(stream));
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::Interrupted => {
                        thread::sleep(Duration::from_millis(50));
                    }
                    Err(_) => break,
                }
            }
        });
        *self.thread.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
        Ok(self.proxy_link())
    }

    pub fn stop(&self) {
        let _op = self.op_lock.lock().unwrap_or_else(|e| e.into_inner());
        if !self.running.swap(false, Ordering::AcqRel) {
            return;
        }
        self.shared.pool.close_all();
        if let Some(h) = self.thread.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = h.join();
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub fn proxy_link(&self) -> String {
        if !self.is_running() {
            return String::new();
        }
        let listen = self.listen.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let (host, port) = listen.rsplit_once(':').unwrap_or(("127.0.0.1", "1443"));
        let host = if host.is_empty() || host == "0.0.0.0" || host == "::" {
            "127.0.0.1"
        } else {
            host.trim_matches(|c| c == '[' || c == ']')
        };
        format!("tg://proxy?server={host}&port={port}&secret={}", self.shared.secret_hex)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obfuscated_handshake_roundtrip() {
        let secret = [0x11u8; 16];
        let mut init = [0u8; HANDSHAKE_LEN];
        init[0] = 0x42;
        init[SKIP_LEN..SKIP_LEN + PREKEY_LEN + IV_LEN].copy_from_slice(&[0x55u8; PREKEY_LEN + IV_LEN]);
        let prekey_and_iv = &init[SKIP_LEN..SKIP_LEN + PREKEY_LEN + IV_LEN];
        let key = sha256_two(&prekey_and_iv[..PREKEY_LEN], &secret);
        let mut ks = init;
        Aes256Ctr::new_from_slices(&key, &prekey_and_iv[PREKEY_LEN..])
            .unwrap()
            .apply_keystream(&mut ks);
        let mut plain = [0u8; 8];
        plain[..4].copy_from_slice(&PROTO_ABRIDGED);
        plain[4..6].copy_from_slice(&(-4i16).to_le_bytes());
        for i in 0..8 {
            init[PROTO_TAG_POS + i] = plain[i] ^ (ks[PROTO_TAG_POS + i] ^ init[PROTO_TAG_POS + i]);
        }
        let ch = parse_client_handshake(&init, &secret).unwrap();
        assert_eq!(ch.dc_id, 4);
        assert!(ch.is_media);
        assert_eq!(ch.proto_tag, PROTO_ABRIDGED);

        let rh = generate_relay_handshake(ch.proto_tag, ch.dc_idx).unwrap();
        assert_eq!(rh.init_packet.len(), HANDSHAKE_LEN);
    }
}
