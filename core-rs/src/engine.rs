//! Global runtime facade mirroring Go `core/core.go`, `github_probe.go`, and `speedtest.go`.

use crate::awg::AwgTunnel;
use crate::config::{parse_conf, resolve_endpoint};
use crate::doh_client::{plain_then_doh, AiSwitcher, Resolver, ResolverConfig, GEOHIDE_PLAIN_SERVERS};
use crate::dpi::{
    auto_select_for_service, candidate_strategies, generate_strategies, presets_json,
    verify_preset, verify_preset_targets, CustomTarget, DpiEngine, GeneratorOptions,
};
use crate::http::tls_client_config;
use crate::net::ProtectFn;
use crate::netstack::{AppResolverFn, NetstackConfig, NetstackEngine};
use crate::netstack_helpers::{FlowLogger, ReverseDnsCache, Traffic};
use crate::probe::{auto_select_dpi_preset, probe_all};
use crate::router::{default_policy, parse_policy_json, Action, FlowCaps, Policy};
use crate::tgws::{TgwsConfig, TgwsProxy};
use crate::warpgen;
use rustls::pki_types::ServerName;
use rustls::ClientConnection;
use serde::Serialize;
use smoltcp::iface::{Config as IfaceConfig, Interface, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::tcp;
use smoltcp::time::Instant as SmolInstant;
use smoltcp::wire::{HardwareAddress, IpAddress, IpCidr, IpEndpoint, Ipv4Address};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

struct CoreState {
    policy: Arc<Policy>,
    awg: Option<Arc<AwgTunnel>>,
    doh: Option<Arc<Resolver>>,
    supercell_doh: Option<Arc<Resolver>>,
    ai_switcher: Option<Arc<AiSwitcher>>,
    dpi: Arc<DpiEngine>,
    tgws: Option<Arc<TgwsProxy>>,
    netstack: Option<Arc<NetstackEngine>>,
    logger: Arc<FlowLogger>,
    dns_cache: Arc<ReverseDnsCache>,
    traffic: Arc<Traffic>,
    ai_plain_first: bool,
    ai_preferred: String,
    last_ai_dns: String,
    ext_socks_addr: String,
    ext_socks_mode: String,
    github_route: Action,
    github_gen: u64,
    current_mode: String,
    speed_test_active: bool,
}

impl CoreState {
    fn new() -> Self {
        Self {
            policy: Arc::new(default_policy("smart")),
            awg: None,
            doh: None,
            supercell_doh: None,
            ai_switcher: None,
            dpi: Arc::new(DpiEngine::new()),
            tgws: None,
            netstack: None,
            logger: Arc::new(FlowLogger::new(250)),
            dns_cache: Arc::new(ReverseDnsCache::new()),
            traffic: Arc::new(Traffic::new()),
            ai_plain_first: true,
            ai_preferred: String::new(),
            last_ai_dns: String::new(),
            ext_socks_addr: String::new(),
            ext_socks_mode: "off".into(),
            github_route: Action::Empty,
            github_gen: 0,
            current_mode: String::new(),
            speed_test_active: false,
        }
    }
}

fn is_running_locked(st: &CoreState) -> bool {
    st.awg.as_ref().is_some_and(|a| a.is_running()) || st.netstack.is_some()
}

type AwgInterceptMap = Mutex<std::collections::HashMap<(SocketAddr, u16), std::sync::mpsc::SyncSender<Vec<u8>>>>;

fn awg_intercepts() -> &'static Arc<AwgInterceptMap> {
    static MAP: OnceLock<Arc<AwgInterceptMap>> = OnceLock::new();
    MAP.get_or_init(|| Arc::new(Mutex::new(std::collections::HashMap::new())))
}

fn next_intercept_port() -> u16 {
    static PORT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(61000);
    let raw = PORT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    61000 + (raw % 4000)
}

fn lifecycle() -> &'static Mutex<()> {
    static LC: OnceLock<Mutex<()>> = OnceLock::new();
    LC.get_or_init(|| Mutex::new(()))
}

fn state() -> &'static Mutex<CoreState> {
    static ST: OnceLock<Mutex<CoreState>> = OnceLock::new();
    ST.get_or_init(|| Mutex::new(CoreState::new()))
}

#[derive(Serialize)]
struct AwgMeta {
    name: String,
    endpoint: String,
    addresses: Vec<String>,
    dns: Vec<String>,
    mtu: i64,
    jc: i64,
    jmin: i64,
    jmax: i64,
    s1: i64,
    s2: i64,
    s3: i64,
    s4: i64,
    h1: String,
    h2: String,
    h3: String,
    h4: String,
    has_i1: bool,
    keepalive: i64,
}

pub fn parse_awg_config_json(name: &str, config_text: &str) -> Result<String, String> {
    let cfg = parse_conf(name, config_text.as_bytes())?;
    let meta = AwgMeta {
        name: cfg.name,
        endpoint: cfg.peer.endpoint,
        addresses: cfg.interface.address,
        dns: cfg.interface.dns,
        mtu: cfg.interface.mtu,
        jc: cfg.interface.jc,
        jmin: cfg.interface.jmin,
        jmax: cfg.interface.jmax,
        s1: cfg.interface.s[0],
        s2: cfg.interface.s[1],
        s3: cfg.interface.s[2],
        s4: cfg.interface.s[3],
        h1: cfg.interface.h[0].clone(),
        h2: cfg.interface.h[1].clone(),
        h3: cfg.interface.h[2].clone(),
        h4: cfg.interface.h[3].clone(),
        has_i1: !cfg.interface.i[0].trim().is_empty(),
        keepalive: cfg.peer.persistent_keepalive,
    };
    serde_json::to_string(&meta).map_err(|e| e.to_string())
}

pub fn resolve_ep(endpoint: &str) -> Result<String, String> {
    resolve_endpoint(endpoint)
}

pub fn start_doh(listen_addr: &str, endpoints_csv: &str, protect: Option<ProtectFn>) -> Result<String, String> {
    let _lc = lifecycle().lock().unwrap_or_else(|e| e.into_inner());
    let (old_doh, old_ai) = {
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        (st.doh.take(), st.ai_switcher.take())
    };
    if let Some(r) = old_doh {
        r.stop();
    }
    if let Some(sw) = old_ai {
        sw.stop();
    }

    let endpoints: Vec<String> = endpoints_csv
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let res = Resolver::new(ResolverConfig {
        endpoints,
        protect: protect.clone(),
        ..Default::default()
    })?;
    let bound = res.start_server(listen_addr)?;
    {
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        st.doh = Some(res);
        let sw = Arc::new(AiSwitcher::new(protect));
        if !st.ai_preferred.is_empty() {
            sw.set_preferred_provider(&st.ai_preferred);
        }
        st.ai_switcher = Some(sw);
        st.logger.add("sys", "core", "doh", &bound, "ok", "start_doh");
    }
    Ok(bound)
}

pub fn stop_doh() {
    let _lc = lifecycle().lock().unwrap_or_else(|e| e.into_inner());
    let old = state().lock().unwrap_or_else(|e| e.into_inner()).doh.take();
    if let Some(r) = old {
        r.stop();
    }
}

pub fn is_doh_running() -> bool {
    state()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .doh
        .as_ref()
        .is_some_and(|r| r.is_running())
}

pub fn start_tgws(listen_addr: &str, secret_hex: &str, cf_workers_csv: &str, protect: Option<ProtectFn>) -> Result<String, String> {
    let _lc = lifecycle().lock().unwrap_or_else(|e| e.into_inner());
    let old = state().lock().unwrap_or_else(|e| e.into_inner()).tgws.take();
    if let Some(p) = old {
        p.stop();
    }

    let cf_worker_domains: Vec<String> = cf_workers_csv
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let proxy = Arc::new(TgwsProxy::new(TgwsConfig {
        listen_addr: listen_addr.into(),
        secret_hex: secret_hex.into(),
        cf_worker_domains,
        test_dc: false,
        protect,
    })?);
    let link = proxy.start()?;
    {
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        st.logger.add("sys", "core", "tgws", listen_addr, "ok", "start_tgws");
        st.tgws = Some(proxy);
    }
    Ok(link)
}

pub fn stop_tgws() {
    let _lc = lifecycle().lock().unwrap_or_else(|e| e.into_inner());
    let old = state().lock().unwrap_or_else(|e| e.into_inner()).tgws.take();
    if let Some(p) = old {
        p.stop();
    }
}

pub fn start_dpi(listen_addr: &str, preset_or_args: &str, socket_dir: &str, protect: Option<ProtectFn>) -> Result<(), String> {
    let dpi = state().lock().unwrap_or_else(|e| e.into_inner()).dpi.clone();
    dpi.start(listen_addr, preset_or_args, socket_dir, protect)
}

pub fn stop_dpi() {
    let dpi = state().lock().unwrap_or_else(|e| e.into_inner()).dpi.clone();
    dpi.stop();
}

pub fn is_dpi_running() -> bool {
    state().lock().unwrap_or_else(|e| e.into_inner()).dpi.is_running()
}

pub fn dpi_active_preset() -> String {
    state().lock().unwrap_or_else(|e| e.into_inner()).dpi.active_preset()
}

pub fn dpi_presets_json() -> String {
    presets_json()
}

pub fn dpi_candidate_strategies_json(sni: &str) -> String {
    serde_json::to_string(&candidate_strategies(sni)).unwrap_or_else(|_| "[]".into())
}

pub fn verify_dpi_strategy_json(preset_or_args: &str, service_id: &str, listen_addr: &str, cache_dir: &str, protect: Option<ProtectFn>) -> String {
    let dpi = state().lock().unwrap_or_else(|e| e.into_inner()).dpi.clone();
    let res = verify_preset(&dpi, listen_addr, preset_or_args, cache_dir, service_id, protect);
    serde_json::to_string(&res).unwrap_or_else(|_| "{}".into())
}

pub fn dpi_generate_strategies_json(opts_json: &str) -> String {
    let opts: GeneratorOptions = serde_json::from_str(opts_json).unwrap_or_default();
    serde_json::to_string(&generate_strategies(&opts)).unwrap_or_else(|_| "[]".into())
}

pub fn verify_dpi_targets_json(
    preset_or_args: &str,
    targets_json: &str,
    listen_addr: &str,
    cache_dir: &str,
    timeout_ms: u64,
    protect: Option<ProtectFn>,
) -> String {
    let dpi = state().lock().unwrap_or_else(|e| e.into_inner()).dpi.clone();
    let targets: Vec<CustomTarget> = serde_json::from_str(targets_json).unwrap_or_default();
    let res = verify_preset_targets(
        &dpi,
        listen_addr,
        preset_or_args,
        cache_dir,
        "custom",
        &targets,
        timeout_ms,
        protect,
    );
    serde_json::to_string(&res).unwrap_or_else(|_| "{}".into())
}

pub fn auto_select_dpi_for_service_json(service_id: &str, listen_addr: &str, cache_dir: &str, protect: Option<ProtectFn>) -> String {
    let dpi = state().lock().unwrap_or_else(|e| e.into_inner()).dpi.clone();
    let res = auto_select_for_service(&dpi, listen_addr, cache_dir, service_id, protect);
    serde_json::to_string(&res).unwrap_or_else(|_| "{}".into())
}

pub fn auto_select_dpi_json(listen_addr: &str, socket_dir: &str, timeout_ms: i64, protect: Option<ProtectFn>) -> Result<String, String> {
    let dpi = state().lock().unwrap_or_else(|e| e.into_inner()).dpi.clone();
    let t = Duration::from_millis(timeout_ms.max(4000) as u64);
    let (best, reports) = auto_select_dpi_preset(&dpi, listen_addr, socket_dir, protect, &[], t)?;
    let out = serde_json::json!({ "best_preset": best, "reports": reports });
    Ok(out.to_string())
}

pub fn get_policy_json(mode: &str) -> Result<String, String> {
    default_policy(mode).to_json()
}

pub fn set_policy_json(raw: &str) -> Result<(), String> {
    let p = parse_policy_json(raw)?;
    state().lock().unwrap_or_else(|e| e.into_inner()).policy = Arc::new(p);
    Ok(())
}

pub fn probe_services_json(socks5_addr: &str, timeout_ms: i64, protect: Option<ProtectFn>) -> String {
    let t = Duration::from_millis(if timeout_ms <= 0 { 5000 } else { timeout_ms as u64 });
    let results = probe_all(&[], socks5_addr, t, protect);
    serde_json::to_string(&results).unwrap_or_else(|_| "[]".into())
}

pub fn generate_warp_config_json(profile_type: &str, dns_preset: &str, include_ipv6: bool, protect: Option<ProtectFn>) -> Result<String, String> {
    let (name, conf) = warpgen::generate(&warpgen::Options {
        profile_type: profile_type.into(),
        dns_preset: dns_preset.into(),
        include_ipv6,
        protect,
    })?;
    Ok(serde_json::json!({ "name": name, "config": conf }).to_string())
}

pub fn start_awg_netstack(name: &str, config_text: &str, resolved_endpoint: &str, protect: Option<ProtectFn>) -> Result<(), String> {
    let _lc = lifecycle().lock().unwrap_or_else(|e| e.into_inner());
    if state().lock().unwrap_or_else(|e| e.into_inner()).speed_test_active {
        return Err("идёт тест скорости AWG".into());
    }
    let cfg = parse_conf(name, config_text.as_bytes())?;
    let ep_str = if !resolved_endpoint.trim().is_empty() {
        resolved_endpoint.trim().to_string()
    } else {
        resolve_endpoint(&cfg.peer.endpoint)?
    };
    let endpoint: SocketAddr = ep_str
        .parse()
        .or_else(|_| ep_str.to_socket_addrs().ok().and_then(|mut it| it.next()).ok_or("resolve failed"))
        .map_err(|e| format!("bad AWG endpoint {ep_str}: {e}"))?;

    let intercepts = awg_intercepts().clone();
    let on_inbound = Arc::new(move |pkt: Vec<u8>| {
        if let Some((proto, src_ip, src_port, dst_port)) = parse_inbound_l4(&pkt) {
            if proto == 6 {
                let key = (SocketAddr::new(src_ip, src_port), dst_port);
                let tx_opt = intercepts
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&key)
                    .cloned();
                if let Some(tx) = tx_opt {
                    let _ = tx.try_send(pkt);
                    return;
                }
            }
        }
        let ns = state().lock().unwrap_or_else(|e| e.into_inner()).netstack.clone();
        if let Some(engine) = ns {
            engine.on_awg_inbound(pkt);
        }
    });
    let tunnel = AwgTunnel::start(&cfg, endpoint, protect, on_inbound)?;
    tunnel.initiate_handshake(false)?;

    let old = {
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        if st.speed_test_active {
            drop(st);
            tunnel.stop();
            return Err("идёт тест скорости AWG".into());
        }
        st.current_mode = "awg".into();
        st.logger.add("sys", "core", name, &ep_str, "awg", "start_awg");
        st.awg.replace(tunnel)
    };
    if let Some(o) = old {
        o.stop();
    }
    Ok(())
}

pub fn start_router(
    tun_fd: i32,
    mtu: i32,
    upstream_dns: &str,
    protect: Option<ProtectFn>,
    app_resolver: Option<AppResolverFn>,
) -> Result<(), String> {
    let _lc = lifecycle().lock().unwrap_or_else(|e| e.into_inner());
    if state().lock().unwrap_or_else(|e| e.into_inner()).speed_test_active {
        return Err("идёт тест скорости AWG".into());
    }

    let raw_dns = upstream_dns.trim();
    let upstream = if raw_dns.is_empty() {
        "1.1.1.1:53".to_string()
    } else if raw_dns.parse::<SocketAddr>().is_ok() {
        raw_dns.to_string()
    } else if let Ok(ip) = raw_dns.parse::<IpAddr>() {
        match ip {
            IpAddr::V4(v4) => format!("{v4}:53"),
            IpAddr::V6(v6) => format!("[{v6}]:53"),
        }
    } else if raw_dns.contains(':') {
        raw_dns.to_string()
    } else {
        format!("{raw_dns}:53")
    };

    let new_sc = Resolver::new(ResolverConfig {
        endpoints: vec!["https://dns.nullsproxy.com/dns-query".into()],
        timeout: Duration::from_secs(3),
        protect: protect.clone(),
        ..Default::default()
    })
    .ok();
    let new_ai = Arc::new(AiSwitcher::new(protect.clone()));
    let dns_cache = Arc::new(ReverseDnsCache::new());
    let traffic = Arc::new(Traffic::new());

    let (logger, old_sc, old_ai, old_ns) = {
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        if !st.ai_preferred.is_empty() {
            new_ai.set_preferred_provider(&st.ai_preferred);
        }
        st.dns_cache = dns_cache.clone();
        st.traffic = traffic.clone();
        let old_sc = match new_sc {
            Some(sc) => st.supercell_doh.replace(sc),
            None => st.supercell_doh.take(),
        };
        let old_ai = st.ai_switcher.replace(new_ai);
        let old_ns = st.netstack.take();
        (st.logger.clone(), old_sc, old_ai, old_ns)
    };
    if let Some(o) = old_ns {
        o.stop();
    }
    if let Some(o) = old_sc {
        o.stop();
    }
    if let Some(o) = old_ai {
        o.stop();
    }

    let protect_dns = protect.clone();
    let upstream_dns_c = upstream.clone();
    let resolve_dns: crate::netstack::DnsResolveFn = Arc::new(move |query, is_ai, is_sc| {
        let (doh_opt, sc_opt, ai_opt, plain_first, pref_id, awg_opt, ns_opt, logger_c) = {
            let st = state().lock().unwrap_or_else(|e| e.into_inner());
            (
                st.doh.clone(),
                st.supercell_doh.clone(),
                st.ai_switcher.clone(),
                st.ai_plain_first,
                st.ai_preferred.clone(),
                st.awg.clone(),
                st.netstack.clone(),
                st.logger.clone(),
            )
        };
        if is_sc {
            if let Some(sc) = sc_opt {
                return sc.resolve(query);
            }
            let sc = Resolver::new(ResolverConfig {
                endpoints: vec!["https://dns.nullsproxy.com/dns-query".into()],
                timeout: Duration::from_secs(3),
                protect: protect_dns.clone(),
                ..Default::default()
            })?;
            return sc.resolve(query);
        }
        if is_ai {
            let is_temp_ai = ai_opt.is_none();
            let sw = ai_opt.unwrap_or_else(|| Arc::new(AiSwitcher::new(protect_dns.clone())));
            let fallback = |q: &[u8]| -> Result<Vec<u8>, String> {
                let res = sw.resolve(q);
                if res.is_ok() {
                    let pid = sw.active_provider_id();
                    if !pid.is_empty() {
                        state().lock().unwrap_or_else(|e| e.into_inner()).last_ai_dns = format!("{pid} (DoH)");
                    }
                }
                res
            };
            let res = if plain_first && pref_id.is_empty() {
                if let (Some(awg), Some(ns)) = (awg_opt.as_ref(), ns_opt.as_ref()) {
                    plain_then_doh(
                        query,
                        GEOHIDE_PLAIN_SERVERS,
                        |addr, q| ns.udp_exchange_awg(awg, addr, q, Duration::from_millis(1500)),
                        fallback,
                        |domain, source, result| {
                            logger_c.add("dns", "", domain, source, "ai-answer", result);
                            if result.contains("rcode=0") {
                                let label = if source == "doh" {
                                    let pid = sw.active_provider_id();
                                    if pid.is_empty() { "doh".to_string() } else { format!("{pid} (DoH)") }
                                } else if source.starts_with("37.221.93.") {
                                    format!("GeoHide ({})", source.trim_end_matches(":53"))
                                } else {
                                    source.to_string()
                                };
                                state().lock().unwrap_or_else(|e| e.into_inner()).last_ai_dns = label;
                            }
                        },
                    )
                } else {
                    fallback(query)
                }
            } else {
                fallback(query)
            };
            if is_temp_ai {
                sw.stop();
            }
            return res;
        }
        if let Some(doh) = doh_opt {
            return doh.resolve(query);
        }
        let addr: SocketAddr = upstream_dns_c.parse().unwrap_or_else(|_| "1.1.1.1:53".parse().unwrap());
        let sock = crate::net::connect_udp_protected(addr, Duration::from_secs(2), protect_dns.as_ref())
            .map_err(|e| e.to_string())?;
        sock.send(query).map_err(|e| e.to_string())?;
        let mut buf = [0u8; 4096];
        let n = sock.recv(&mut buf).map_err(|e| e.to_string())?;
        Ok(buf[..n].to_vec())
    });

    let cfg = NetstackConfig {
        tun_fd,
        mtu: if mtu > 0 { mtu as usize } else { 1400 },
        upstream_dns: upstream,
        protect: protect.clone(),
        app_resolver,
        policy: Arc::new(|| state().lock().unwrap_or_else(|e| e.into_inner()).policy.clone()),
        caps: Arc::new(|| {
            let st = state().lock().unwrap_or_else(|e| e.into_inner());
            FlowCaps {
                awg_enabled: st.awg.as_ref().is_some_and(|a| a.is_running())
                    || (!st.ext_socks_addr.is_empty() && st.ext_socks_mode == "awg"),
                dpi_enabled: st.dpi.is_running(),
                doh_enabled: st.doh.as_ref().is_some_and(|d| d.is_running()),
                ai_dns_failed: false,
                supercell_dns_failed: false,
                github_route: st.github_route.clone(),
            }
        }),
        awg: Arc::new(|| state().lock().unwrap_or_else(|e| e.into_inner()).awg.clone()),
        dpi_addr: Arc::new(|| state().lock().unwrap_or_else(|e| e.into_inner()).dpi.listen_addr()),
        ext_socks: Arc::new(|| {
            let st = state().lock().unwrap_or_else(|e| e.into_inner());
            (st.ext_socks_addr.clone(), st.ext_socks_mode.clone())
        }),
        resolve_dns,
        logger,
        dns_cache,
        traffic,
    };

    let engine = match NetstackEngine::start(cfg) {
        Ok(e) => e,
        Err(err) => {
            let (sc_drop, ai_drop) = {
                let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
                (st.supercell_doh.take(), st.ai_switcher.take())
            };
            if let Some(o) = sc_drop {
                o.stop();
            }
            if let Some(o) = ai_drop {
                o.stop();
            }
            return Err(err);
        }
    };
    {
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        st.logger.add("sys", "core", "router", &format!("fd={tun_fd} mtu={mtu}"), "ok", "start_router");
        st.netstack = Some(engine);
    }
    drop(_lc);

    start_github_probe(protect);
    Ok(())
}

pub fn stop_all() {
    let _lc = lifecycle().lock().unwrap_or_else(|e| e.into_inner());
    let (ns, awg, doh, sc, ai, dpi, tgws) = {
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        st.github_gen += 1;
        st.github_route = Action::Empty;
        st.last_ai_dns.clear();
        st.current_mode.clear();
        st.dns_cache = Arc::new(ReverseDnsCache::new());
        st.traffic = Arc::new(Traffic::new());
        (
            st.netstack.take(),
            st.awg.take(),
            st.doh.take(),
            st.supercell_doh.take(),
            st.ai_switcher.take(),
            st.dpi.clone(),
            st.tgws.take(),
        )
    };
    if let Some(x) = ns { x.stop(); }
    if let Some(x) = awg { x.stop(); }
    if let Some(x) = doh { x.stop(); }
    if let Some(x) = sc { x.stop(); }
    if let Some(x) = ai { x.stop(); }
    dpi.stop();
    if let Some(x) = tgws { x.stop(); }
}

pub fn is_running() -> bool {
    let st = state().lock().unwrap_or_else(|e| e.into_inner());
    is_running_locked(&st)
}

pub fn is_awg_running() -> bool {
    state().lock().unwrap_or_else(|e| e.into_inner()).awg.as_ref().is_some_and(|a| a.is_running())
}

pub fn is_router_running() -> bool {
    state().lock().unwrap_or_else(|e| e.into_inner()).netstack.is_some()
}

pub fn awg_handshake_age_sec() -> i64 {
    state()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .awg
        .as_ref()
        .map(|a| a.last_handshake_age_sec())
        .unwrap_or(-1)
}

pub fn set_awg_keepalive_paused(paused: bool) {
    if let Some(a) = state().lock().unwrap_or_else(|e| e.into_inner()).awg.clone() {
        a.set_keepalive_paused(paused);
    }
}

pub fn check_awg_health(timeout_ms: i64) -> Result<(), String> {
    let awg = state()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .awg
        .clone()
        .ok_or("AWG tunnel not running")?;
    let init_age = awg.last_handshake_age_sec();
    if (0..=120).contains(&init_age) {
        state().lock().unwrap_or_else(|e| e.into_inner()).logger.add(
            "sys",
            "core",
            awg.profile(),
            "",
            "awg",
            &format!("handshake-ok age={init_age}s {}", awg.diag()),
        );
        return Ok(());
    }
    let need_refresh = init_age > 120;
    let timeout = Duration::from_millis(timeout_ms.max(1000) as u64);
    if need_refresh {
        let _ = awg.initiate_handshake(true);
    } else {
        let _ = awg.initiate_handshake(false);
    }
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if !awg.is_running() {
            return Err("AWG tunnel stopped".into());
        }
        let age = awg.last_handshake_age_sec();
        let ok = if need_refresh {
            age >= 0 && age < init_age
        } else {
            age >= 0
        };
        if ok {
            state().lock().unwrap_or_else(|e| e.into_inner()).logger.add(
                "sys",
                "core",
                awg.profile(),
                "",
                "awg",
                &format!("handshake-ok age={age}s {}", awg.diag()),
            );
            return Ok(());
        }
        thread::sleep(Duration::from_millis(120));
    }
    let diag = awg.diag();
    state().lock().unwrap_or_else(|e| e.into_inner()).logger.add(
        "sys",
        "core",
        awg.profile(),
        "",
        "err",
        &format!("handshake-timeout {diag}"),
    );
    Err(format!("no AWG handshake ({diag})"))
}

pub fn set_ai_config(plain_first: bool, preferred_provider_id: &str) {
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    st.ai_plain_first = plain_first;
    st.ai_preferred = preferred_provider_id.trim().to_string();
    st.last_ai_dns.clear();
    if let Some(ref sw) = st.ai_switcher {
        sw.set_preferred_provider(&st.ai_preferred);
    }
}

pub fn active_ai_dns_provider() -> String {
    let st = state().lock().unwrap_or_else(|e| e.into_inner());
    if !st.last_ai_dns.is_empty() {
        return st.last_ai_dns.clone();
    }
    st.ai_switcher
        .as_ref()
        .map(|s| s.active_provider_id().to_string())
        .unwrap_or_default()
}

pub fn clear_ai_dns_cache() {
    if let Some(sw) = state().lock().unwrap_or_else(|e| e.into_inner()).ai_switcher.clone() {
        sw.clear_cache();
    }
}

pub fn select_best_ai_dns_json(test_domain: &str, protect: Option<ProtectFn>) -> String {
    let (existing, pref) = {
        let st = state().lock().unwrap_or_else(|e| e.into_inner());
        (st.ai_switcher.clone(), st.ai_preferred.clone())
    };
    if let Some(sw) = existing {
        sw.select_best_provider_json(test_domain)
    } else {
        let sw = AiSwitcher::new(protect);
        if !pref.is_empty() {
            sw.set_preferred_provider(&pref);
        }
        let out = sw.select_best_provider_json(test_domain);
        sw.stop();
        out
    }
}

pub fn probe_ai_hosts_json(hosts_csv: &str, _timeout_ms: i64, protect: Option<ProtectFn>) -> String {
    let hosts: Vec<String> = hosts_csv
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let (existing, pref) = {
        let st = state().lock().unwrap_or_else(|e| e.into_inner());
        (st.ai_switcher.clone(), st.ai_preferred.clone())
    };
    if let Some(sw) = existing {
        sw.probe_ai_hosts_json(&hosts)
    } else {
        let sw = AiSwitcher::new(protect);
        if !pref.is_empty() {
            sw.set_preferred_provider(&pref);
        }
        let out = sw.probe_ai_hosts_json(&hosts);
        sw.stop();
        out
    }
}

pub fn set_external_socks(addr: &str, mode: &str) {
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    st.ext_socks_addr = addr.trim().to_string();
    let m = mode.trim().to_ascii_lowercase();
    st.ext_socks_mode = if m == "ai" || m == "awg" { m } else { "off".into() };
}

pub fn set_flow_log_enabled(enabled: bool) {
    state().lock().unwrap_or_else(|e| e.into_inner()).logger.set_enabled(enabled);
}

pub fn get_flow_log_json() -> String {
    state().lock().unwrap_or_else(|e| e.into_inner()).logger.json()
}

pub fn clear_flow_log() {
    state().lock().unwrap_or_else(|e| e.into_inner()).logger.clear();
}

pub fn traffic_json() -> String {
    state().lock().unwrap_or_else(|e| e.into_inner()).traffic.json()
}

fn parse_inbound_l4(pkt: &[u8]) -> Option<(u8, IpAddr, u16, u16)> {
    if pkt.is_empty() {
        return None;
    }
    match pkt[0] >> 4 {
        4 if pkt.len() >= 20 => {
            let ihl = ((pkt[0] & 0x0F) as usize) * 4;
            if ihl < 20 || pkt.len() < ihl + 4 {
                return None;
            }
            let frag = u16::from_be_bytes([pkt[6], pkt[7]]) & 0x1FFF;
            if frag != 0 {
                return None;
            }
            let proto = pkt[9];
            let src = IpAddr::V4(Ipv4Addr::new(pkt[12], pkt[13], pkt[14], pkt[15]));
            let sport = u16::from_be_bytes([pkt[ihl], pkt[ihl + 1]]);
            let dport = u16::from_be_bytes([pkt[ihl + 2], pkt[ihl + 3]]);
            Some((proto, src, sport, dport))
        }
        6 if pkt.len() >= 44 => {
            let proto = pkt[6];
            let mut s = [0u8; 16];
            s.copy_from_slice(&pkt[8..24]);
            let src = IpAddr::V6(std::net::Ipv6Addr::from(s));
            let sport = u16::from_be_bytes([pkt[40], pkt[41]]);
            let dport = u16::from_be_bytes([pkt[42], pkt[43]]);
            Some((proto, src, sport, dport))
        }
        _ => None,
    }
}

pub fn probe_awg_trace_json(timeout_ms: i64) -> String {
    let t0 = Instant::now();
    let timeout = Duration::from_millis(timeout_ms.max(2000) as u64);
    let awg = {
        let st = state().lock().unwrap_or_else(|e| e.into_inner());
        st.awg.clone()
    };
    let Some(awg) = awg else {
        return serde_json::json!({ "ok": false, "error": "AWG tunnel not running" }).to_string();
    };
    if !awg.is_running() {
        return serde_json::json!({ "ok": false, "error": "AWG tunnel not running" }).to_string();
    }
    let Some(local_v4) = awg.local_ipv4() else {
        return serde_json::json!({ "ok": false, "error": "AWG missing IPv4 address" }).to_string();
    };
    // Use well-known Cloudflare anycast IP so probe never leaks DNS or depends on ISP resolver.
    let dst_ip = Ipv4Addr::new(1, 1, 1, 1);
    let dst_sa = SocketAddr::new(IpAddr::V4(dst_ip), 443);
    let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(128);
    let port = {
        let mut map = awg_intercepts().lock().unwrap_or_else(|e| e.into_inner());
        let mut chosen = 0u16;
        for _ in 0..128 {
            let p = next_intercept_port();
            if !map.contains_key(&(dst_sa, p)) {
                map.insert((dst_sa, p), tx);
                chosen = p;
                break;
            }
        }
        if chosen == 0 {
            return serde_json::json!({ "ok": false, "error": "no free intercept port" }).to_string();
        }
        chosen
    };
    struct InterceptGuard {
        key: (SocketAddr, u16),
    }
    impl Drop for InterceptGuard {
        fn drop(&mut self) {
            awg_intercepts().lock().unwrap_or_else(|e| e.into_inner()).remove(&self.key);
        }
    }
    let _guard = InterceptGuard { key: (dst_sa, port) };
    let _ = awg.initiate_handshake(false);
    let mtu = awg.mtu() as usize;
    match oneshot_https_get_raw(&awg, local_v4, mtu, port, dst_ip, "cloudflare.com", "/cdn-cgi/trace", timeout, 4096, rx) {
        Ok(raw) => {
            let body = if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                &raw[pos + 4..]
            } else {
                &raw[..]
            };
            let text = String::from_utf8_lossy(body);
            let mut ip = "";
            let mut loc = "";
            for line in text.lines() {
                if let Some(v) = line.strip_prefix("ip=") {
                    ip = v.trim();
                }
                if let Some(v) = line.strip_prefix("loc=") {
                    loc = v.trim();
                }
            }
            let ms = t0.elapsed().as_millis() as i64;
            if !ip.is_empty() || !loc.is_empty() {
                serde_json::json!({
                    "ok": true,
                    "ip": ip,
                    "loc": loc.to_uppercase(),
                    "latency_ms": ms,
                })
                .to_string()
            } else {
                serde_json::json!({ "ok": false, "error": "empty trace response" }).to_string()
            }
        }
        Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
    }
}

struct SpeedTestGuard;
impl SpeedTestGuard {
    fn acquire() -> Result<Self, String> {
        let _lc = lifecycle()
            .try_lock()
            .map_err(|_| "ядро занято запуском/остановкой".to_string())?;
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        if is_running_locked(&st) {
            return Err("сначала выключи туннель".into());
        }
        if st.speed_test_active {
            return Err("тест скорости уже выполняется".into());
        }
        st.speed_test_active = true;
        Ok(Self)
    }
}
impl Drop for SpeedTestGuard {
    fn drop(&mut self) {
        state().lock().unwrap_or_else(|e| e.into_inner()).speed_test_active = false;
    }
}

pub fn speed_test_awg(name: &str, config_text: &str, resolved_endpoint: &str, protect: Option<ProtectFn>) -> Result<f64, String> {
    let _guard = SpeedTestGuard::acquire()?;
    let cfg = parse_conf(name, config_text.as_bytes())?;
    let ep_str = if !resolved_endpoint.trim().is_empty() {
        resolved_endpoint.trim().to_string()
    } else {
        resolve_endpoint(&cfg.peer.endpoint)?
    };
    let endpoint: SocketAddr = ep_str
        .parse()
        .or_else(|_| ep_str.to_socket_addrs().ok().and_then(|mut it| it.next()).ok_or("resolve failed"))
        .map_err(|e| format!("bad endpoint: {e}"))?;

    let speed_ip: Ipv4Addr = ("speed.cloudflare.com", 443)
        .to_socket_addrs()
        .map_err(|e| format!("не найден speed.cloudflare.com: {e}"))?
        .find_map(|a| match a.ip() { IpAddr::V4(v4) => Some(v4), _ => None })
        .ok_or("не найден IPv4 speed.cloudflare.com")?;

    let (rx_tx, rx_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let tunnel = AwgTunnel::start(&cfg, endpoint, protect, Arc::new(move |pkt| {
        let _ = rx_tx.send(pkt);
    }))?;
    let local_v4 = match tunnel.local_ipv4() {
        Some(ip) => ip,
        None => {
            tunnel.stop();
            return Err("AWG missing IPv4 address".into());
        }
    };
    let mtu = tunnel.mtu() as usize;

    let res = tunnel
        .initiate_handshake(false)
        .and_then(|()| {
            oneshot_https_download(
                &tunnel,
                local_v4,
                mtu,
                speed_ip,
                "speed.cloudflare.com",
                "/__down?bytes=3000000",
                Duration::from_secs(12),
                rx_rx,
            )
        });
    tunnel.stop();
    res
}

struct EphemeralDev {
    mtu: usize,
    rx: VecDeque<Vec<u8>>,
    tx: VecDeque<Vec<u8>>,
}
struct EphRx(Vec<u8>);
impl RxToken for EphRx {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R { f(&self.0) }
}
struct EphTx<'a>(&'a mut VecDeque<Vec<u8>>);
impl<'a> TxToken for EphTx<'a> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut buf = vec![0u8; len];
        let r = f(&mut buf);
        self.0.push_back(buf);
        r
    }
}
impl Device for EphemeralDev {
    type RxToken<'a> = EphRx where Self: 'a;
    type TxToken<'a> = EphTx<'a> where Self: 'a;
    fn receive(&mut self, _: SmolInstant) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        let p = self.rx.pop_front()?;
        Some((EphRx(p), EphTx(&mut self.tx)))
    }
    fn transmit(&mut self, _: SmolInstant) -> Option<Self::TxToken<'_>> {
        Some(EphTx(&mut self.tx))
    }
    fn capabilities(&self) -> DeviceCapabilities {
        let mut c = DeviceCapabilities::default();
        c.medium = Medium::Ip;
        c.max_transmission_unit = self.mtu;
        c
    }
}

fn oneshot_https_download(
    tunnel: &AwgTunnel,
    local_ip: Ipv4Addr,
    mtu: usize,
    dst_ip: Ipv4Addr,
    host: &str,
    path: &str,
    timeout: Duration,
    rx_rx: std::sync::mpsc::Receiver<Vec<u8>>,
) -> Result<f64, String> {
    let t0 = Instant::now();
    let mut dev = EphemeralDev { mtu, rx: VecDeque::new(), tx: VecDeque::new() };
    let mut icfg = IfaceConfig::new(HardwareAddress::Ip);
    icfg.random_seed = 0x5EED_0001;
    let mut iface = Interface::new(icfg, &mut dev, SmolInstant::from_millis(0));
    iface.update_ip_addrs(|a| {
        let _ = a.push(IpCidr::new(IpAddress::Ipv4(Ipv4Address::from(local_ip)), 32));
    });
    let _ = iface.routes_mut().add_default_ipv4_route(Ipv4Address::from(local_ip));

    let mut sockets = SocketSet::new(vec![]);
    let mut sock = tcp::Socket::new(
        tcp::SocketBuffer::new(vec![0u8; 256 * 1024]),
        tcp::SocketBuffer::new(vec![0u8; 64 * 1024]),
    );
    sock.set_congestion_control(tcp::CongestionControl::Reno);
    sock.set_reno_initial_window(10);
    sock.set_reno_appropriate_byte_counting(true);
    sock.set_loss_recovery(true);
    let h = sockets.add(sock);
    let dst = IpEndpoint::new(IpAddress::Ipv4(Ipv4Address::from(dst_ip)), 443);
    sockets.get_mut::<tcp::Socket>(h).connect(iface.context(), dst, 43210).map_err(|e| format!("tcp connect: {e:?}"))?;

    let sni = ServerName::try_from(host.to_string()).map_err(|e| e.to_string())?;
    let mut tls = ClientConnection::new(tls_client_config(), sni).map_err(|e| e.to_string())?;
    let req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    let mut req_sent = false;
    let mut got_bytes = 0usize;
    let mut started_rx: Option<Instant> = None;
    let mut buf = vec![0u8; 16 * 1024];
    let mut tls_buf = vec![0u8; 16 * 1024];
    let mut pending_tx: Vec<u8> = Vec::new();
    let mut pending_tx_off = 0usize;
    let mut tls_eof = false;

    while t0.elapsed() < timeout {
        if let Ok(p) = rx_rx.recv_timeout(Duration::from_millis(2)) {
            dev.rx.push_back(p);
            while let Ok(p2) = rx_rx.try_recv() {
                dev.rx.push_back(p2);
            }
        }
        let now = SmolInstant::from_micros(t0.elapsed().as_micros() as i64);
        iface.poll(now, &mut dev, &mut sockets);
        while let Some(out) = dev.tx.pop_front() {
            let _ = tunnel.send_ip(&out);
        }
        let s = sockets.get_mut::<tcp::Socket>(h);
        if s.state() == tcp::State::Established && !req_sent {
            req_sent = true;
            tls.writer().write_all(req.as_bytes()).map_err(|e| format!("tls write req: {e}"))?;
        }
        while pending_tx_off >= pending_tx.len() && tls.wants_write() {
            pending_tx.clear();
            pending_tx_off = 0;
            tls.write_tls(&mut pending_tx).map_err(|e| format!("tls write: {e}"))?;
            if pending_tx.is_empty() {
                break;
            }
        }
        while pending_tx_off < pending_tx.len() && s.can_send() {
            match s.send_slice(&pending_tx[pending_tx_off..]) {
                Ok(n) if n > 0 => pending_tx_off += n,
                _ => break,
            }
            if pending_tx_off >= pending_tx.len() {
                pending_tx.clear();
                pending_tx_off = 0;
                if tls.wants_write() {
                    tls.write_tls(&mut pending_tx).map_err(|e| format!("tls write: {e}"))?;
                }
            }
        }
        while s.can_recv() {
            match s.recv_slice(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let mut slice = &buf[..n];
                    while !slice.is_empty() {
                        match tls.read_tls(&mut slice) {
                            Ok(0) => break,
                            Ok(_) => {}
                            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                            Err(e) if e.to_string().contains("message buffer full") => {
                                tls.process_new_packets().map_err(|pe| format!("tls error: {pe}"))?;
                                drain_tls_reader(&mut tls, &mut tls_buf, &mut started_rx, &mut got_bytes, &mut tls_eof)?;
                                continue;
                            }
                            Err(e) => return Err(format!("tls read: {e}")),
                        }
                        tls.process_new_packets().map_err(|e| format!("tls error: {e}"))?;
                        drain_tls_reader(&mut tls, &mut tls_buf, &mut started_rx, &mut got_bytes, &mut tls_eof)?;
                    }
                }
                Err(_) => break,
            }
        }
        drain_tls_reader(&mut tls, &mut tls_buf, &mut started_rx, &mut got_bytes, &mut tls_eof)?;
        if matches!(s.state(), tcp::State::Closed | tcp::State::TimeWait) {
            break;
        }
        if s.state() == tcp::State::CloseWait && !s.can_recv() && tls_eof {
            break;
        }
    }
    if got_bytes < 64 * 1024 {
        return Err(format!("получено только {} КБ", got_bytes >> 10));
    }
    let dt = started_rx.map(|s| s.elapsed().as_secs_f64()).unwrap_or_else(|| t0.elapsed().as_secs_f64()).max(0.001);
    Ok((got_bytes as f64) * 8.0 / 1e6 / dt)
}

fn drain_tls_reader(
    tls: &mut ClientConnection,
    buf: &mut [u8],
    started_rx: &mut Option<Instant>,
    got_bytes: &mut usize,
    tls_eof: &mut bool,
) -> Result<(), String> {
    loop {
        match tls.reader().read(buf) {
            Ok(0) => {
                *tls_eof = true;
                return Ok(());
            }
            Ok(n) => {
                if started_rx.is_none() {
                    *started_rx = Some(Instant::now());
                }
                *got_bytes += n;
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                *tls_eof = true;
                return Ok(());
            }
            Err(e) => return Err(format!("tls body read: {e}")),
        }
    }
}

fn oneshot_https_get_raw(
    tunnel: &AwgTunnel,
    local_ip: Ipv4Addr,
    mtu: usize,
    local_port: u16,
    dst_ip: Ipv4Addr,
    host: &str,
    path: &str,
    timeout: Duration,
    max_bytes: usize,
    rx_rx: std::sync::mpsc::Receiver<Vec<u8>>,
) -> Result<Vec<u8>, String> {
    let t0 = Instant::now();
    let mut dev = EphemeralDev {
        mtu: if (576..=9000).contains(&mtu) { mtu } else { 1280 },
        rx: VecDeque::new(),
        tx: VecDeque::new(),
    };
    let mut icfg = IfaceConfig::new(HardwareAddress::Ip);
    icfg.random_seed = (t0.elapsed().as_nanos() as u64) ^ (local_port as u64) ^ 0x72A0_51F3;
    let mut iface = Interface::new(icfg, &mut dev, SmolInstant::from_millis(0));
    iface.update_ip_addrs(|a| {
        let _ = a.push(IpCidr::new(IpAddress::Ipv4(Ipv4Address::from(local_ip)), 32));
    });
    let _ = iface.routes_mut().add_default_ipv4_route(Ipv4Address::from(local_ip));

    let mut sockets = SocketSet::new(vec![]);
    let mut sock = tcp::Socket::new(
        tcp::SocketBuffer::new(vec![0u8; 64 * 1024]),
        tcp::SocketBuffer::new(vec![0u8; 16 * 1024]),
    );
    sock.set_congestion_control(tcp::CongestionControl::Reno);
    sock.set_reno_initial_window(10);
    sock.set_reno_appropriate_byte_counting(true);
    sock.set_loss_recovery(true);
    let h = sockets.add(sock);
    let dst = IpEndpoint::new(IpAddress::Ipv4(Ipv4Address::from(dst_ip)), 443);
    sockets
        .get_mut::<tcp::Socket>(h)
        .connect(iface.context(), dst, local_port)
        .map_err(|e| format!("tcp connect: {e:?}"))?;

    let sni = ServerName::try_from(host.to_string()).map_err(|e| e.to_string())?;
    let mut tls = ClientConnection::new(tls_client_config(), sni).map_err(|e| e.to_string())?;
    let req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: bypass-tunnel-trace\r\nConnection: close\r\n\r\n");
    let mut req_sent = false;
    let mut out_body = Vec::new();
    let mut buf = vec![0u8; 8192];
    let mut tls_buf = vec![0u8; 8192];
    let mut pending_tx: Vec<u8> = Vec::new();
    let mut pending_tx_off = 0usize;
    let mut tls_eof = false;

    while t0.elapsed() < timeout {
        if let Ok(p) = rx_rx.recv_timeout(Duration::from_millis(2)) {
            dev.rx.push_back(p);
            while let Ok(p2) = rx_rx.try_recv() {
                dev.rx.push_back(p2);
            }
        }
        let now = SmolInstant::from_micros(t0.elapsed().as_micros() as i64);
        iface.poll(now, &mut dev, &mut sockets);
        while let Some(out) = dev.tx.pop_front() {
            let _ = tunnel.send_ip(&out);
        }
        let s = sockets.get_mut::<tcp::Socket>(h);
        if s.state() == tcp::State::Established && !req_sent {
            req_sent = true;
            tls.writer().write_all(req.as_bytes()).map_err(|e| format!("tls write req: {e}"))?;
        }
        while pending_tx_off >= pending_tx.len() && tls.wants_write() {
            pending_tx.clear();
            pending_tx_off = 0;
            tls.write_tls(&mut pending_tx).map_err(|e| format!("tls write: {e}"))?;
            if pending_tx.is_empty() {
                break;
            }
        }
        while pending_tx_off < pending_tx.len() && s.can_send() {
            match s.send_slice(&pending_tx[pending_tx_off..]) {
                Ok(n) if n > 0 => pending_tx_off += n,
                _ => break,
            }
            if pending_tx_off >= pending_tx.len() {
                pending_tx.clear();
                pending_tx_off = 0;
                if tls.wants_write() {
                    tls.write_tls(&mut pending_tx).map_err(|e| format!("tls write: {e}"))?;
                }
            }
        }
        while s.can_recv() {
            match s.recv_slice(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let mut slice = &buf[..n];
                    while !slice.is_empty() {
                        match tls.read_tls(&mut slice) {
                            Ok(0) => break,
                            Ok(_) => {}
                            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                            Err(e) if e.to_string().contains("message buffer full") => {
                                tls.process_new_packets().map_err(|pe| format!("tls error: {pe}"))?;
                                drain_tls_vec(&mut tls, &mut tls_buf, &mut out_body, max_bytes, &mut tls_eof)?;
                                continue;
                            }
                            Err(e) => return Err(format!("tls read: {e}")),
                        }
                        tls.process_new_packets().map_err(|e| format!("tls error: {e}"))?;
                        drain_tls_vec(&mut tls, &mut tls_buf, &mut out_body, max_bytes, &mut tls_eof)?;
                    }
                }
                Err(_) => break,
            }
        }
        drain_tls_vec(&mut tls, &mut tls_buf, &mut out_body, max_bytes, &mut tls_eof)?;
        if out_body.len() >= max_bytes || tls_eof {
            break;
        }
        if matches!(s.state(), tcp::State::Closed | tcp::State::TimeWait) {
            break;
        }
        if s.state() == tcp::State::CloseWait && !s.can_recv() && tls_eof {
            break;
        }
    }
    if out_body.is_empty() {
        return Err("trace timeout".into());
    }
    Ok(out_body)
}

fn drain_tls_vec(
    tls: &mut ClientConnection,
    buf: &mut [u8],
    out: &mut Vec<u8>,
    max_bytes: usize,
    tls_eof: &mut bool,
) -> Result<(), String> {
    loop {
        match tls.reader().read(buf) {
            Ok(0) => {
                *tls_eof = true;
                return Ok(());
            }
            Ok(n) => {
                let room = max_bytes.saturating_sub(out.len());
                if room > 0 {
                    out.extend_from_slice(&buf[..n.min(room)]);
                }
                if out.len() >= max_bytes {
                    return Ok(());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                *tls_eof = true;
                return Ok(());
            }
            Err(e) => return Err(format!("tls body read: {e}")),
        }
    }
}

fn start_github_probe(protect: Option<ProtectFn>) {
    let my_gen = {
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        st.github_gen += 1;
        st.github_route = Action::Empty;
        st.github_gen
    };
    thread::spawn(move || {
        if state().lock().unwrap_or_else(|e| e.into_inner()).github_gen != my_gen {
            return;
        }
        let res = crate::http::request(
            "HEAD",
            "https://github.com/robots.txt",
            None,
            &[("User-Agent", "bypass-tunnel-probe")],
            &[],
            Duration::from_secs(3),
            0,
            protect.as_ref(),
        );
        let chosen = if res.is_ok_and(|r| (200..400).contains(&r.status)) {
            Action::Direct
        } else {
            Action::Awg
        };
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        if st.github_gen == my_gen {
            st.github_route = chosen;
        }
    });
}
