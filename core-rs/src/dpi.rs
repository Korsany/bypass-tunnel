//! Port of core/pkg/dpi (presets.go, strategies.go, protect.go, engine.go, autoselect.go).
//! Links the existing C ciadpi bridge compiled by `build.rs`.

use crate::doh_client::{Resolver, ResolverConfig};
use crate::http::{parse_url, tls_client_config};
use crate::net::ProtectFn;
use rustls::pki_types::ServerName;
use rustls::{ClientConnection, StreamOwned};
use serde::Serialize;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, CString};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

extern "C" {
    fn ciadpi_run_args(argc: c_int, argv: *mut *mut c_char) -> c_int;
    fn ciadpi_request_stop();
}

#[derive(Debug, Clone, Serialize)]
pub struct Preset {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub args: &'static str,
}

pub const DEFAULT_PRESETS: &[Preset] = &[
    Preset {
        id: "auto_chain",
        title: "Авто: цепочка стратегий (рекомендуемый)",
        description: "При сбое соединения ciadpi сам переходит к следующей стратегии и запоминает рабочую",
        args: "-T3 -W1.2:1 -d1 -d3+s -s6+s -s9+s -s12+s -s15+s -s20+s -r1+s -A torst,ssl_err -q1 -r1+s -A torst,ssl_err -o1 -r-5+se -A torst,ssl_err -r1+s -d1 -A torst,ssl_err -f-1 -n www.gosuslugi.ru -Qr -r6 -t4 -A torst,ssl_err -f-1 -n www.google.com -Qr -r6 -t6 -A torst,ssl_err -f-1 -n www.google.com -Qr -r1+s -t8",
    },
    Preset { id: "yt_multisplit", title: "YouTube multi-split + Disorder + TLSRec", description: "Дробная сегментация SNI + disorder + tlsrec (без fake)", args: "-d1 -d3+s -s6+s -s9+s -s12+s -s15+s -s20+s -r1+s -a1" },
    Preset { id: "fake_ttl4_s1", title: "Fake TTL 4 + Split 1", description: "Fake TLS с SNI www.google.com, TTL=4 и split по 1 байту", args: "-s1 -f-1 -n www.google.com -Qr -t4 -a1" },
    Preset { id: "fake_ttl4_r6", title: "Fake TTL 4 + TLSRec 6", description: "Fake TLS (-Qr) с TTL=4 и -r6 — быстрый обход YT и Discord", args: "-f-1 -Qr -r6 -t4 -a1" },
    Preset { id: "fake_ttl4_plain", title: "Fake TTL 4 (Google SNI)", description: "Fake TLS с SNI www.google.com и TTL=4 без split", args: "-f-1 -n www.google.com -Qr -t4 -a1" },
    Preset { id: "fake_ttl5_r6", title: "Fake TTL 5 + TLSRec 6", description: "Fake TLS (-Qr) с TTL=5 и -r6 (если ТСПУ дальше 4 хопов)", args: "-f-1 -n www.google.com -Qr -r6 -t5 -a1" },
    Preset { id: "fake_ttl3_r6", title: "Fake TTL 3 + TLSRec 6 (мобильные)", description: "Fake TLS (-Qr) с TTL=3 и -r6 (для коротких маршрутов)", args: "-f-1 -n www.google.com -Qr -r6 -t3 -a1" },
    Preset { id: "fake_ttl6_r6", title: "Fake TTL 6 + TLSRec 6 (домашние)", description: "Fake TLS (-Qr) с TTL=6 и -r6", args: "-f-1 -n www.google.com -Qr -r6 -t6 -a1" },
    Preset { id: "fake_ttl2_r6", title: "Fake TTL 2 + TLSRec 6 (близкий ТСПУ)", description: "Fake TLS (-Qr) с TTL=2 и -r6", args: "-f-1 -n www.google.com -Qr -r6 -t2 -a1" },
    Preset { id: "fake_ttl4_r1s", title: "Fake TTL 4 + TLSRec SNI", description: "Fake TLS (-Qr) с TTL=4 и разрезом записи по SNI (-r1+s)", args: "-f-1 -Qr -r1+s -t4 -a1" },
    Preset { id: "fake_ttl4_m2", title: "Fake TTL 4 + TLS minor 2", description: "Fake TLS с SNI www.google.com, TTL=4 и -m2", args: "-f-1 -n www.google.com -Qr -m2 -t4 -a1" },
    Preset { id: "fake_ttl4_s1s_r1s", title: "Fake TTL 4 + Split/TLSRec SNI", description: "Fake TLS с SNI www.google.com, TTL=4, -s1+s и -r1+s", args: "-s1+s -f-1 -n www.google.com -Qr -r1+s -t4 -a1" },
    Preset { id: "fake_ttl5_plain", title: "Fake TTL 5 (Google SNI)", description: "Fake TLS с SNI www.google.com и TTL=5", args: "-f-1 -n www.google.com -Qr -t5 -a1" },
    Preset { id: "fake_ttl7_r6", title: "Fake TTL 7 + TLSRec 6", description: "Fake TLS (-Qr) с TTL=7 и -r6", args: "-f-1 -n www.google.com -Qr -r6 -t7 -a1" },
    Preset { id: "disorder_tls", title: "Disorder + TLSRec (без fake)", description: "Disorder по SNI + TLS record split — если режутся фейки", args: "-d1 -d3:5:3+s -r1+s -a1" },
    Preset { id: "oob_tls", title: "OOB + TLSRec (без fake)", description: "Out-Of-Band + TLS record split по SNI", args: "-o1 -r1+s -a1" },
    Preset { id: "disoob_tls", title: "DisOOB + TLSRec (без fake)", description: "Обратный порядок + OOB + TLS record split по SNI", args: "-q1 -r1+s -a1" },
    Preset { id: "auto_fast_t1", title: "Авто-цепочка T1 (OOB → Fake TTL 4)", description: "Быстрое переключение (-T1 -At,r,s,c) с OOB на Fake TTL=4", args: "-T1 -W2:1 -o1 -At,r,s,c -f-1 -n www.google.com -Qr -r6 -t4 -a1" },
    Preset { id: "direct", title: "Direct (без обхода)", description: "Чистый SOCKS5 без модификации пакетов (для проверки)", args: "" },
];

pub fn lookup_preset(id: &str) -> Option<&'static Preset> {
    let mapped = match id {
        "general_alt12" | "byedpi_auto_chain1" | "byedpi_fake_ttl4" => "fake_ttl4_r6",
        "general_alt11" | "byedpi_auto_split_tls" => "fake_ttl4_s1",
        "general_alt10" | "byedpi_auto_fake_sni" => "fake_ttl4_plain",
        "general_alt8" | "byedpi_auto_md5" => "fake_ttl5_r6",
        "general_alt6" | "byedpi_disorder_tls" | "byedpi_disorder_ladder" => "disorder_tls",
        "general_alt2" | "byedpi_auto_oob" => "fake_ttl6_r6",
        "general" | "byedpi_oob_tlsrec" | "byedpi_simple_oob" => "oob_tls",
        "auto_fallback" | "byedpi_classic_torst" => "auto_fast_t1",
        "byedpi_auto_disoob" | "byedpi_q_o_fake" => "disoob_tls",
        "byedpi_auto_dis_sni" => "fake_ttl4_s1s_r1s",
        "byedpi_dropsack_dis" => "fake_ttl4_r1s",
        "byedpi_fake_ttl8" => "fake_ttl7_r6",
        other => other,
    };
    DEFAULT_PRESETS.iter().find(|p| p.id == mapped)
}

pub fn presets_json() -> String {
    serde_json::to_string(DEFAULT_PRESETS).unwrap_or_else(|_| "[]".into())
}

const CANDIDATE_TEMPLATES: &[&str] = &[
    "-s1 -f-1 -n {sni} -Qr -t4 -a1",
    "-f-1 -n {sni} -Qr -r6 -t4 -a1",
    "-f-1 -n {sni} -Qr -r6 -t3 -a1",
    "-f-1 -n {sni} -Qr -r6 -t5 -a1",
    "-f-1 -n {sni} -Qr -r6 -t6 -a1",
    "-f-1 -n {sni} -Qr -r6 -t2 -a1",
    "-f-1 -n {sni} -Qr -r6 -t7 -a1",
    "-s1 -f-1 -n {sni} -Qr -t8 -a1",
    "-s1+s -f-1 -n {sni} -Qr -r1+s -t4 -a1",
    "-f-1 -n {sni} -Qr -m2 -t4 -a1",
    "-d1 -s1+s -r1+s -f-1 -n {sni} -Qr -t8 -a1",
    "-f-1 -n {sni} -Qr -d1 -a1",
    "-f-1 -n {sni} -Qr -r1+s -a1",
    "-f-1 -n {sni} -Qr -t5 -a1",
    "-f64+se -n {sni} -t5 -a1",
    "-o1 -r-5+se -a1",
    "-o1 -r1+s -a1",
    "-o1 -r1+s -s1+s -d3+s -a1",
    "-o1+s -d3+s -a1",
    "-q1 -r1+s -a1",
    "-q1 -r25+s -a1",
    "-d1 -d3:5:3+s -r1+s -a1",
    "-d1 -d3+s -s6+s -s9+s -s12+s -s15+s -s20+s -r1+s -a1",
    "-d1 -s1+s -s3+s -s6+s -s9+s -s12+s -s15+s -s20+s -s30+s -a1",
    "-d1 -s3+s -a1",
    "-s4+s -r9+s -a1",
    "-d1+s -r6 -a1",
    "-r1+s -d1 -a1",
    "-T3 -W1.2:1 -o1 -r-5+se -A torst,ssl_err -s1 -f-1 -n {sni} -Qr -t4 -A torst,ssl_err -f-1 -n {sni} -Qr -r6 -t6 -A torst,ssl_err -d1 -d3+s -s6+s -s9+s -s12+s -s15+s -s20+s -r1+s",
    "-T2 -W1.2:1 -o1 -A torst,ssl_err -q1 -A torst,ssl_err -f-1 -n {sni} -Qr -r1+s -t4",
];

pub fn candidate_strategies(sni: &str) -> Vec<String> {
    let sni = sni.trim();
    let sni = if sni.is_empty() { "www.gosuslugi.ru" } else { sni };
    CANDIDATE_TEMPLATES.iter().map(|t| t.replace("{sni}", sni)).collect()
}

#[derive(Debug, Clone, serde::Deserialize, Serialize)]
#[serde(default)]
pub struct GeneratorOptions {
    pub sni: String,
    pub timeout_ms: u64,
    pub max_checks: usize,
    pub stop_on_100: bool,
    pub use_fake: bool,
    pub use_split: bool,
    pub use_disorder: bool,
    pub use_oob: bool,
    pub use_tlsrec: bool,
    pub use_chains: bool,
}

impl Default for GeneratorOptions {
    fn default() -> Self {
        Self {
            sni: "www.gosuslugi.ru".into(),
            timeout_ms: 5000,
            max_checks: 20,
            stop_on_100: true,
            use_fake: true,
            use_split: true,
            use_disorder: true,
            use_oob: true,
            use_tlsrec: true,
            use_chains: true,
        }
    }
}

fn strategy_uses_token(args: &str, prefixes: &[&str]) -> bool {
    args.split_whitespace()
        .any(|tok| prefixes.iter().any(|p| tok.starts_with(p)))
}

pub fn generate_strategies(opts: &GeneratorOptions) -> Vec<String> {
    let sni = opts.sni.trim();
    let sni = if sni.is_empty() { "www.gosuslugi.ru" } else { sni };
    let max_checks = opts.max_checks.clamp(1, 100);

    // Extra focused templates so single-method toggles still produce useful candidates.
    const EXTRA_TEMPLATES: &[&str] = &[
        "-s1 -a1",
        "-s1+s -a1",
        "-s2+s -s5+s -a1",
        "-d1 -a1",
        "-d1+s -a1",
        "-o1 -a1",
        "-o1+s -a1",
        "-r1+s -a1",
        "-r6 -a1",
        "-f-1 -n {sni} -Qr -t3 -a1",
        "-f-1 -n {sni} -Qr -t6 -a1",
        "-f-1 -n {sni} -Qr -t7 -a1",
        "-f-1 -n {sni} -Qr -t8 -a1",
        "-T2 -W1.2:1 -f-1 -n {sni} -Qr -t4 -A torst,ssl_err -f-1 -n {sni} -Qr -t6",
        "-T2 -W1.2:1 -d1 -d3+s -A torst,ssl_err -s1+s -r1+s",
    ];

    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for tmpl in CANDIDATE_TEMPLATES.iter().chain(EXTRA_TEMPLATES.iter()) {
        let has_chain = strategy_uses_token(tmpl, &["-A", "-T"]);
        let has_fake = strategy_uses_token(tmpl, &["-f", "-t"]);
        let has_split = strategy_uses_token(tmpl, &["-s"]);
        let has_disorder = strategy_uses_token(tmpl, &["-d", "-q"]);
        let has_oob = strategy_uses_token(tmpl, &["-o", "-q"]);
        let has_tlsrec = strategy_uses_token(tmpl, &["-r"]);

        if has_chain && !opts.use_chains {
            continue;
        }
        if has_fake && !opts.use_fake {
            continue;
        }
        if has_split && !opts.use_split {
            continue;
        }
        if has_disorder && !opts.use_disorder {
            continue;
        }
        if has_oob && !opts.use_oob {
            continue;
        }
        if has_tlsrec && !opts.use_tlsrec {
            continue;
        }
        if !(has_chain || has_fake || has_split || has_disorder || has_oob || has_tlsrec) {
            continue;
        }
        let s = tmpl.replace("{sni}", sni);
        if seen.insert(s.clone()) {
            out.push(s);
            if out.len() >= max_checks {
                break;
            }
        }
    }
    out
}

#[repr(C)]
struct AlignedCmsgBuf {
    _align: [libc::cmsghdr; 0],
    buf: [u8; 256],
}

struct ProtectServer {
    path: PathBuf,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl ProtectServer {
    fn start(socket_dir: &str, protect: ProtectFn) -> Result<Self, String> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = if socket_dir.is_empty() {
            std::env::temp_dir()
        } else {
            PathBuf::from(socket_dir)
        };
        let pid = std::process::id();
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("ciadpi_protect_{pid}_{seq}.sock"));
        if path.as_os_str().as_bytes().len() >= 108 {
            return Err(format!("protect socket path too long (>= 108 bytes): {}", path.display()));
        }
        let _ = std::fs::remove_file(&path);
        let ln = UnixListener::bind(&path).map_err(|e| format!("bind protect sock: {e}"))?;
        ln.set_nonblocking(true).map_err(|e| e.to_string())?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_t = stop.clone();
        let handle = thread::spawn(move || {
            while !stop_t.load(Ordering::Acquire) {
                let mut pfd = libc::pollfd {
                    fd: ln.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                };
                let pr = unsafe { libc::poll(&mut pfd, 1, 5_000) }; // Drop wakes it by connecting
                if pr < 0 {
                    if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    break;
                }
                if pr == 0 || stop_t.load(Ordering::Acquire) {
                    continue;
                }
                match ln.accept() {
                    Ok((stream, _)) => {
                        if stop_t.load(Ordering::Acquire) {
                            break;
                        }
                        handle_protect_conn(stream, &protect);
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::Interrupted => {
                        continue;
                    }
                    Err(_) => break,
                }
            }
        });
        Ok(Self { path, stop, handle: Some(handle) })
    }

    fn path_str(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }
}

impl Drop for ProtectServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Wake poll()/accept() immediately.
        let _ = UnixStream::connect(&self.path);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

fn handle_protect_conn(mut stream: UnixStream, protect: &ProtectFn) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));

    let mut data = [0u8; 16];
    let mut cmsg_buf = AlignedCmsgBuf {
        _align: [],
        buf: [0u8; 256],
    };
    let mut iov = libc::iovec {
        iov_base: data.as_mut_ptr() as *mut libc::c_void,
        iov_len: data.len(),
    };
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = cmsg_buf.buf.as_mut_ptr() as *mut libc::c_void;
    msg.msg_controllen = cmsg_buf.buf.len() as _;

    let n = loop {
        let r = unsafe { libc::recvmsg(stream.as_raw_fd(), &mut msg, 0) };
        if r < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        break r;
    };
    if n <= 0 {
        return;
    }

    let mut got_fd = false;
    let mut ack = b'1';
    let fd_size = std::mem::size_of::<c_int>();
    let min_cmsg_len = unsafe { libc::CMSG_LEN(fd_size as _) as usize };
    let hdr_len = unsafe { libc::CMSG_LEN(0) as usize };
    let ctrl_end = cmsg_buf.buf.as_ptr() as usize + (msg.msg_controllen as usize).min(cmsg_buf.buf.len());
    unsafe {
        let mut cmsg = libc::CMSG_FIRSTHDR(&msg);
        while !cmsg.is_null() {
            if (*cmsg).cmsg_level == libc::SOL_SOCKET && (*cmsg).cmsg_type == libc::SCM_RIGHTS {
                let cmsg_len = (*cmsg).cmsg_len as usize;
                if cmsg_len >= min_cmsg_len {
                    let data_ptr = libc::CMSG_DATA(cmsg) as *const u8;
                    let max_bytes = ctrl_end.saturating_sub(data_ptr as usize);
                    let data_len = cmsg_len.saturating_sub(hdr_len).min(max_bytes);
                    let count = data_len / fd_size;
                    for i in 0..count {
                        let fd = std::ptr::read_unaligned(data_ptr.add(i * fd_size) as *const c_int);
                        if fd >= 0 {
                            got_fd = true;
                            if !protect(fd) {
                                ack = b'0';
                            }
                            libc::close(fd);
                        }
                    }
                }
            }
            cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
        }
    }
    if !got_fd {
        return;
    }
    let _ = stream.write_all(&[ack]);
}

#[derive(Default)]
struct EngineState {
    running: bool,
    gen: u64,
    stop_requested: bool,
    in_flight: bool,
    listen_addr: String,
    active_preset: String,
    active_raw_args: String,
    last_err: Option<String>,
    protect_srv: Option<ProtectServer>,
    thread: Option<JoinHandle<()>>,
}

pub struct DpiEngine {
    state: Arc<Mutex<EngineState>>,
    done_cv: Arc<Condvar>,
    cgo_lock: Arc<Mutex<()>>,
}

impl Default for DpiEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl DpiEngine {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(EngineState::default())),
            done_cv: Arc::new(Condvar::new()),
            cgo_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn is_running(&self) -> bool {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).running
    }

    pub fn listen_addr(&self) -> String {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).listen_addr.clone()
    }

    pub fn active_preset(&self) -> String {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).active_preset.clone()
    }

    pub fn start(
        &self,
        listen_addr: &str,
        preset_or_args: &str,
        socket_dir: &str,
        protect: Option<ProtectFn>,
    ) -> Result<(), String> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.running {
            return Err("ciadpi is already running".into());
        }
        if st.in_flight {
            return Err("previous ciadpi instance is still stopping".into());
        }
        let addr = if listen_addr.trim().is_empty() { "127.0.0.1:1080" } else { listen_addr.trim() };
        let (host, port) = addr.rsplit_once(':').ok_or_else(|| format!("bad listen addr: {addr}"))?;
        let port_num: u16 = port.trim().parse().map_err(|_| format!("bad listen port: {port}"))?;
        if port_num == 0 {
            return Err("ephemeral port :0 is not supported by ciadpi".into());
        }
        let port = port_num.to_string();
        let host = if host.is_empty() { "127.0.0.1" } else { host.trim_matches(|c| c == '[' || c == ']') };

        let trimmed = preset_or_args.trim();
        let (raw_args, preset_name) = if trimmed.is_empty() {
            (DEFAULT_PRESETS[0].args, DEFAULT_PRESETS[0].id.to_string())
        } else if let Some(p) = lookup_preset(trimmed) {
            (p.args, p.id.to_string())
        } else {
            (trimmed, "custom".to_string())
        };

        let protect_srv = match protect {
            Some(p) => Some(ProtectServer::start(socket_dir, p)?),
            None => None,
        };

        let mut args = vec!["ciadpi".to_string(), "-i".into(), host.into(), "-p".into(), port.clone()];
        if let Some(ref ps) = protect_srv {
            args.push("-P".into());
            args.push(ps.path_str());
        }
        for tok in raw_args.split_whitespace() {
            args.push(tok.to_string());
        }

        let c_strings: Vec<CString> = args
            .into_iter()
            .map(|a| CString::new(a).map_err(|e| e.to_string()))
            .collect::<Result<_, _>>()?;

        let bound_addr = if host.contains(':') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };
        st.gen = st.gen.wrapping_add(1);
        let my_gen = st.gen;
        st.running = true;
        st.stop_requested = false;
        st.in_flight = true;
        st.listen_addr = bound_addr.clone();
        st.active_preset = preset_name;
        st.active_raw_args = raw_args.to_string();
        st.last_err = None;
        st.protect_srv = protect_srv;

        let st_bg = self.state.clone();
        let cv_bg = self.done_cv.clone();
        let lock_bg = self.cgo_lock.clone();
        let handle = thread::spawn(move || {
            let _guard = lock_bg.lock().unwrap_or_else(|e| e.into_inner());
            let should_run = {
                let s = st_bg.lock().unwrap_or_else(|e| e.into_inner());
                s.gen == my_gen && !s.stop_requested
            };
            let rc = if should_run {
                let mut ptrs: Vec<*mut c_char> = c_strings.iter().map(|s| s.as_ptr() as *mut c_char).collect();
                ptrs.push(std::ptr::null_mut());
                let argc = (ptrs.len() - 1) as c_int;
                unsafe { ciadpi_run_args(argc, ptrs.as_mut_ptr()) }
            } else {
                0
            };
            drop(c_strings);
            let old_ps = {
                let mut s = st_bg.lock().unwrap_or_else(|e| e.into_inner());
                s.in_flight = false;
                let ps = if s.gen == my_gen {
                    s.running = false;
                    if rc != 0 && should_run {
                        s.last_err = Some(format!("ciadpi exited with status {rc}"));
                    }
                    s.protect_srv.take()
                } else {
                    None
                };
                cv_bg.notify_all();
                ps
            };
            drop(old_ps);
        });
        st.thread = Some(handle);
        drop(st);

        // Wait briefly until ciadpi accepts TCP connections or exits early.
        let deadline = Instant::now() + Duration::from_millis(600);
        while Instant::now() < deadline {
            {
                let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if !s.running || s.stop_requested || s.gen != my_gen {
                    return Err(s.last_err.clone().unwrap_or_else(|| "ciadpi exited during startup".into()));
                }
            }
            if let Ok(sock_addr) = bound_addr.parse::<SocketAddr>() {
                if TcpStream::connect_timeout(&sock_addr, Duration::from_millis(80)).is_ok() {
                    let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    if s.running && !s.stop_requested && s.gen == my_gen {
                        return Ok(());
                    }
                    return Err(s.last_err.clone().unwrap_or_else(|| "ciadpi exited during startup".into()));
                }
            }
            thread::sleep(Duration::from_millis(15));
        }
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.running && !s.stop_requested && s.gen == my_gen {
            Ok(())
        } else {
            Err(s.last_err.clone().unwrap_or_else(|| "ciadpi exited during startup".into()))
        }
    }

    pub fn stop(&self) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let my_gen = st.gen;
        st.stop_requested = true;
        if st.running || st.in_flight {
            unsafe { ciadpi_request_stop() };
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while st.in_flight && st.gen == my_gen {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let wait = (deadline - now).min(Duration::from_millis(100));
            let (guard, _) = self
                .done_cv
                .wait_timeout(st, wait)
                .unwrap_or_else(|e| e.into_inner());
            st = guard;
            if st.in_flight && st.gen == my_gen {
                unsafe { ciadpi_request_stop() };
            }
        }
        let finished = !st.in_flight;
        let handle = st.thread.take();
        st.running = false;
        st.active_preset.clear();
        st.active_raw_args.clear();
        st.listen_addr.clear();
        let old_ps = if finished {
            st.protect_srv.take()
        } else {
            None
        };
        drop(st);
        drop(old_ps);
        if finished {
            if let Some(h) = handle {
                let _ = h.join();
            }
        } else {
            // Do not block forever on a stuck C thread; detach handle.
            drop(handle);
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TargetResult {
    pub label: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "is_zero_u16")]
    pub status: u16,
    pub bytes: u64,
    pub latency_ms: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
}

fn is_zero_u16(v: &u16) -> bool {
    *v == 0
}

#[derive(Debug, Clone, Serialize)]
pub struct ProbeResult {
    pub preset: String,
    pub service: String,
    pub ok: bool,
    pub passed: usize,
    pub total: usize,
    pub bytes: u64,
    pub latency_ms: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<TargetResult>,
}

struct ProbeTarget {
    label: &'static str,
    url: &'static str,
    min_bytes: u64,
    any_status: bool,
}

#[cfg(test)]
impl ProbeTarget {
    fn passes(&self, status: u16, n: u64) -> bool {
        if self.any_status {
            status > 0
        } else {
            (200..400).contains(&status) && n >= self.min_bytes
        }
    }
}

fn targets_for_service(service_id: &str) -> Vec<ProbeTarget> {
    let yt = vec![
        ProbeTarget { label: "youtube", url: "https://www.youtube.com/", min_bytes: 16 * 1024, any_status: false },
        ProbeTarget { label: "ytimg", url: "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg", min_bytes: 8 * 1024, any_status: false },
        ProbeTarget { label: "googlevideo", url: "https://redirector.googlevideo.com/report_mapping?di=no", min_bytes: 16, any_status: false },
        ProbeTarget { label: "youtubei", url: "https://youtubei.googleapis.com/generate_204", min_bytes: 0, any_status: true },
    ];
    let dc = vec![
        ProbeTarget { label: "discord", url: "https://discord.com/api/v9/experiments", min_bytes: 100, any_status: false },
        ProbeTarget { label: "dc-cdn", url: "https://cdn.discordapp.com/embed/avatars/0.png", min_bytes: 500, any_status: false },
    ];
    match service_id {
        "discord" => dc,
        "all" | "both" => {
            let mut v = yt;
            v.extend(dc);
            v
        }
        _ => yt,
    }
}

fn probe_timeout(preset: &str) -> Duration {
    let args = lookup_preset(preset).map(|p| p.args).unwrap_or(preset);
    if args.contains(" -A") {
        Duration::from_secs(10)
    } else {
        Duration::from_secs(5)
    }
}

fn format_host_header(host: &str, port: u16, https: bool) -> String {
    let h = host.trim_matches(|c| c == '[' || c == ']');
    let formatted = if h.contains(':') { format!("[{h}]") } else { h.to_string() };
    let default_port = if https { 443 } else { 80 };
    if port != default_port {
        format!("{formatted}:{port}")
    } else {
        formatted
    }
}

fn remaining_timeout(deadline: Instant) -> Result<Duration, String> {
    let now = Instant::now();
    if now >= deadline {
        return Err("timeout".into());
    }
    Ok(deadline - now)
}

fn set_tcp_deadlines(tcp: &TcpStream, deadline: Instant) -> Result<(), String> {
    let rem = remaining_timeout(deadline)?;
    let _ = tcp.set_read_timeout(Some(rem));
    let _ = tcp.set_write_timeout(Some(rem));
    Ok(())
}

fn write_all_tcp_deadline(tcp: &mut TcpStream, data: &[u8], deadline: Instant) -> Result<(), String> {
    let mut written = 0;
    while written < data.len() {
        set_tcp_deadlines(tcp, deadline)?;
        match tcp.write(&data[written..]) {
            Ok(0) => return Err("write zero bytes".into()),
            Ok(n) => written += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

fn read_exact_tcp_deadline(tcp: &mut TcpStream, mut buf: &mut [u8], deadline: Instant) -> Result<(), String> {
    while !buf.is_empty() {
        set_tcp_deadlines(tcp, deadline)?;
        match tcp.read(buf) {
            Ok(0) => return Err("unexpected EOF".into()),
            Ok(n) => buf = &mut buf[n..],
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

fn resolve_probe_ipv4(host: &str, protect: Option<&ProtectFn>, deadline: Instant) -> Option<Ipv4Addr> {
    let clean_host = host.trim_matches(|c| c == '[' || c == ']');
    if let Ok(ip) = clean_host.parse::<Ipv4Addr>() {
        return Some(ip);
    }
    if clean_host.parse::<std::net::Ipv6Addr>().is_ok() {
        return None;
    }
    static CACHE: OnceLock<Mutex<HashMap<String, (Ipv4Addr, Instant)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let now = Instant::now();
    {
        let mut map = cache.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, (_, exp)| now < *exp);
        if let Some((ip, _)) = map.get(clean_host) {
            return Some(*ip);
        }
    }
    let rem = remaining_timeout(deadline).ok()?;
    let dns_timeout = rem.min(Duration::from_secs(2));
    if let Ok(res) = Resolver::new(ResolverConfig {
        timeout: dns_timeout,
        protect: protect.cloned(),
        ..Default::default()
    }) {
        if let Ok(ip_s) = res.lookup_ipv4(clean_host) {
            if let Ok(ip) = ip_s.parse::<Ipv4Addr>() {
                let mut map = cache.lock().unwrap_or_else(|e| e.into_inner());
                let ins_now = Instant::now();
                map.retain(|_, (_, exp)| ins_now < *exp);
                map.insert(clean_host.into(), (ip, ins_now + Duration::from_secs(300)));
                return Some(ip);
            }
        }
    }
    let rem_fb = remaining_timeout(deadline).ok()?;
    let fb_timeout = rem_fb.min(Duration::from_secs(2));
    let host_owned = clean_host.to_string();
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let found = (host_owned.as_str(), 443)
            .to_socket_addrs()
            .ok()
            .and_then(|addrs| {
                addrs.into_iter().find_map(|a| match a.ip() {
                    IpAddr::V4(v4) => Some(v4),
                    _ => None,
                })
            });
        let _ = tx.send(found);
    });
    if let Ok(Some(v4)) = rx.recv_timeout(fb_timeout) {
        let mut map = cache.lock().unwrap_or_else(|e| e.into_inner());
        let ins_now = Instant::now();
        map.retain(|_, (_, exp)| ins_now < *exp);
        map.insert(clean_host.into(), (v4, ins_now + Duration::from_secs(120)));
        return Some(v4);
    }
    None
}

fn dial_socks5_ipv4(proxy_addr: &str, host: &str, port: u16, deadline: Instant, protect: Option<&ProtectFn>) -> Result<TcpStream, String> {
    let clean_host = host.trim_matches(|c| c == '[' || c == ']');
    let ip = resolve_probe_ipv4(clean_host, protect, deadline);
    let paddr = proxy_addr.parse::<SocketAddr>().map_err(|e| format!("bad proxy addr: {e}"))?;
    let conn_timeout = remaining_timeout(deadline)?.min(Duration::from_secs(3));
    let mut s = TcpStream::connect_timeout(&paddr, conn_timeout).map_err(|e| format!("socks connect: {e}"))?;
    set_tcp_deadlines(&s, deadline)?;

    write_all_tcp_deadline(&mut s, &[0x05, 0x01, 0x00], deadline)?;
    let mut greet = [0u8; 2];
    read_exact_tcp_deadline(&mut s, &mut greet, deadline)?;
    if greet != [0x05, 0x00] {
        return Err("socks5 auth rejected".into());
    }

    let mut req = Vec::with_capacity(4 + 1 + clean_host.len() + 2);
    req.extend_from_slice(&[0x05, 0x01, 0x00]);
    if let Some(v4) = ip {
        req.push(0x01);
        req.extend_from_slice(&v4.octets());
    } else if let Ok(v6) = clean_host.parse::<std::net::Ipv6Addr>() {
        req.push(0x04);
        req.extend_from_slice(&v6.octets());
    } else {
        if clean_host.is_empty() || clean_host.len() > 255 {
            return Err("socks5 bad host".into());
        }
        req.push(0x03);
        req.push(clean_host.len() as u8);
        req.extend_from_slice(clean_host.as_bytes());
    }
    req.extend_from_slice(&port.to_be_bytes());
    write_all_tcp_deadline(&mut s, &req, deadline)?;

    let mut resp = [0u8; 4];
    read_exact_tcp_deadline(&mut s, &mut resp, deadline)?;
    if resp[0] != 0x05 || resp[1] != 0x00 {
        return Err(format!("socks5 code {}", resp[1]));
    }
    match resp[3] {
        0x01 => {
            let mut skip = [0u8; 6];
            read_exact_tcp_deadline(&mut s, &mut skip, deadline)?;
        }
        0x04 => {
            let mut skip = [0u8; 18];
            read_exact_tcp_deadline(&mut s, &mut skip, deadline)?;
        }
        0x03 => {
            let mut lb = [0u8; 1];
            read_exact_tcp_deadline(&mut s, &mut lb, deadline)?;
            let mut skip = vec![0u8; lb[0] as usize + 2];
            read_exact_tcp_deadline(&mut s, &mut skip, deadline)?;
        }
        other => return Err(format!("socks5 bad atyp {other}")),
    }
    Ok(s)
}

fn fetch_via_socks5(proxy_addr: &str, url: &str, timeout: Duration, protect: Option<&ProtectFn>) -> Result<(u16, u64), String> {
    const MAX_HEADERS: usize = 64 * 1024;
    const MAX_BODY: usize = 64 * 1024;

    let deadline = Instant::now() + timeout;
    let parsed = parse_url(url)?;
    let tcp = dial_socks5_ipv4(proxy_addr, &parsed.host, parsed.port, deadline, protect)?;
    let sni = ServerName::try_from(parsed.host.clone()).map_err(|e| e.to_string())?;
    let conn = ClientConnection::new(tls_client_config(), sni).map_err(|e| e.to_string())?;
    let mut tls = StreamOwned::new(conn, tcp);

    let host_hdr = format_host_header(&parsed.host, parsed.port, parsed.https);
    let req = format!(
        "GET {} HTTP/1.1\r\nHost: {host_hdr}\r\nUser-Agent: Mozilla/5.0 (Linux; Android 14) BypassTunnel/1.5.1\r\nConnection: close\r\n\r\n",
        parsed.path
    );
    let req_bytes = req.as_bytes();
    let mut written = 0;
    while written < req_bytes.len() {
        set_tcp_deadlines(&tls.sock, deadline)?;
        match tls.write(&req_bytes[written..]) {
            Ok(0) => return Err("write zero bytes".into()),
            Ok(n) => written += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    loop {
        set_tcp_deadlines(&tls.sock, deadline)?;
        match tls.flush() {
            Ok(()) => break,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.to_string()),
        }
    }

    let mut raw = Vec::with_capacity(8192);
    let mut buf = [0u8; 4096];
    let mut header_end: Option<usize> = None;
    loop {
        if let Some(he) = header_end {
            if raw.len().saturating_sub(he + 4) >= MAX_BODY {
                break;
            }
        } else if raw.len() > MAX_HEADERS {
            return Err("HTTP headers too large".into());
        }
        set_tcp_deadlines(&tls.sock, deadline)?;
        match tls.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if header_end.is_none() {
                    if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        if pos > MAX_HEADERS {
                            return Err("HTTP headers too large".into());
                        }
                        header_end = Some(pos);
                    } else if raw.len() > MAX_HEADERS {
                        return Err("HTTP headers too large".into());
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                if header_end.is_some() {
                    break;
                }
                return Err(e.to_string());
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    let Some(he) = header_end else {
        return Err("no HTTP headers".into());
    };
    let status_line = String::from_utf8_lossy(&raw[..he]).lines().next().unwrap_or("").to_string();
    if !status_line.starts_with("HTTP/") {
        return Err("invalid HTTP status line".into());
    }
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .filter(|&c| c >= 100 && c < 600)
        .ok_or_else(|| format!("invalid HTTP status: {status_line}"))?;
    let body_bytes = (raw.len().saturating_sub(he + 4)).min(MAX_BODY) as u64;
    Ok((status, body_bytes))
}

#[derive(Debug, Clone, serde::Deserialize, Serialize)]
pub struct CustomTarget {
    pub label: String,
    pub url: String,
    #[serde(default)]
    pub min_bytes: u64,
    #[serde(default)]
    pub any_status: bool,
}

impl CustomTarget {
    fn passes(&self, status: u16, n: u64) -> bool {
        if self.any_status {
            status > 0
        } else {
            (200..400).contains(&status) && n >= self.min_bytes
        }
    }
}

pub fn default_custom_targets(service_id: &str) -> Vec<CustomTarget> {
    targets_for_service(service_id)
        .into_iter()
        .map(|t| CustomTarget {
            label: t.label.into(),
            url: t.url.into(),
            min_bytes: t.min_bytes,
            any_status: t.any_status,
        })
        .collect()
}

pub fn verify_preset_targets(
    eng: &DpiEngine,
    listen_addr: &str,
    preset_name: &str,
    cache_dir: &str,
    service_id: &str,
    targets: &[CustomTarget],
    timeout_override_ms: u64,
    protect: Option<ProtectFn>,
) -> ProbeResult {
    let mut res = ProbeResult {
        preset: preset_name.into(),
        service: service_id.into(),
        ok: false,
        passed: 0,
        total: targets.len(),
        bytes: 0,
        latency_ms: 0,
        error: String::new(),
        targets: Vec::new(),
    };
    if targets.is_empty() {
        res.error = "no probe targets".into();
        return res;
    }
    eng.stop();
    if let Err(e) = eng.start(listen_addr, preset_name, cache_dir, protect.clone()) {
        res.error = e;
        return res;
    }
    let bound = {
        let b = eng.listen_addr();
        if b.is_empty() { listen_addr.to_string() } else { b }
    };
    let timeout = if timeout_override_ms > 0 {
        Duration::from_millis(timeout_override_ms.clamp(1500, 20000))
    } else {
        probe_timeout(preset_name)
    };
    let t0 = Instant::now();

    let target_results: Vec<TargetResult> = thread::scope(|scope| {
        let handles: Vec<_> = targets
            .iter()
            .map(|t| {
                let bound_ref = &bound;
                let p_ref = protect.as_ref();
                scope.spawn(move || {
                    let ts = Instant::now();
                    match fetch_via_socks5(bound_ref, &t.url, timeout, p_ref) {
                        Ok((status, bytes)) => {
                            let ok = t.passes(status, bytes);
                            TargetResult {
                                label: t.label.clone(),
                                ok,
                                status,
                                bytes,
                                latency_ms: ts.elapsed().as_millis() as u64,
                                error: if ok {
                                    String::new()
                                } else {
                                    format!("http {status} ({bytes}B < {}B)", t.min_bytes)
                                },
                            }
                        }
                        Err(e) => TargetResult {
                            label: t.label.clone(),
                            ok: false,
                            status: 0,
                            bytes: 0,
                            latency_ms: ts.elapsed().as_millis() as u64,
                            error: e,
                        },
                    }
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });

    for tr in &target_results {
        res.bytes += tr.bytes;
        if tr.ok {
            res.passed += 1;
        } else if res.error.is_empty() {
            res.error = format!("{}: {}", tr.label, tr.error);
        }
    }
    res.latency_ms = t0.elapsed().as_millis() as u64;
    res.ok = res.passed == res.total;
    if res.ok {
        res.error.clear();
    }
    res.targets = target_results;
    res
}

pub fn verify_preset(
    eng: &DpiEngine,
    listen_addr: &str,
    preset_name: &str,
    cache_dir: &str,
    service_id: &str,
    protect: Option<ProtectFn>,
) -> ProbeResult {
    let targets = default_custom_targets(service_id);
    verify_preset_targets(eng, listen_addr, preset_name, cache_dir, service_id, &targets, 0, protect)
}

pub fn auto_select_for_service(
    eng: &DpiEngine,
    listen_addr: &str,
    cache_dir: &str,
    service_id: &str,
    protect: Option<ProtectFn>,
) -> ProbeResult {
    let was_running = eng.is_running();
    let prev_addr = eng.listen_addr();
    let prev_preset = eng.active_preset();
    let prev_raw_args = eng.state.lock().unwrap_or_else(|e| e.into_inner()).active_raw_args.clone();
    let restore_preset = if prev_preset == "custom" {
        prev_raw_args.as_str()
    } else {
        prev_preset.as_str()
    };

    let mut best: Option<ProbeResult> = None;
    for p in DEFAULT_PRESETS {
        if p.id == "direct" {
            continue;
        }
        let r = verify_preset(eng, listen_addr, p.id, cache_dir, service_id, protect.clone());
        if r.ok {
            eng.stop();
            if was_running {
                let a = if prev_addr.is_empty() { listen_addr } else { &prev_addr };
                let _ = eng.start(a, restore_preset, cache_dir, protect);
            }
            return r;
        }
        let better = match &best {
            None => true,
            Some(b) => {
                r.passed > b.passed
                    || (r.passed == b.passed && r.bytes > b.bytes)
                    || (r.passed == b.passed && r.bytes == b.bytes && r.latency_ms < b.latency_ms)
            }
        };
        if better {
            best = Some(r);
        }
    }
    eng.stop();
    if was_running {
        let a = if prev_addr.is_empty() { listen_addr } else { &prev_addr };
        let _ = eng.start(a, restore_preset, cache_dir, protect);
    }
    let mut out = best.unwrap_or(ProbeResult {
        preset: String::new(),
        service: service_id.into(),
        ok: false,
        passed: 0,
        total: 0,
        bytes: 0,
        latency_ms: 0,
        error: "no presets tested".into(),
        targets: Vec::new(),
    });
    out.ok = false;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_target_any_status_matches_go() {
        let t = ProbeTarget { label: "youtubei", url: "", min_bytes: 0, any_status: true };
        assert!(t.passes(204, 0));
        assert!(t.passes(404, 0));
        assert!(!t.passes(0, 0));
        let t2 = ProbeTarget { label: "yt", url: "", min_bytes: 16 * 1024, any_status: false };
        assert!(t2.passes(200, 16 * 1024));
        assert!(!t2.passes(200, 100));
    }

    #[test]
    fn presets_and_aliases() {
        assert_eq!(lookup_preset("general_alt12").unwrap().id, "fake_ttl4_r6");
        assert!(presets_json().contains("auto_chain"));
        let cands = candidate_strategies("www.gosuslugi.ru");
        assert!(cands[0].contains("www.gosuslugi.ru"));
    }
}
