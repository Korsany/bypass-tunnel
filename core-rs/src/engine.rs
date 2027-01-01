//! Global runtime facade mirroring Go `core/core.go`, `github_probe.go`, and `speedtest.go`.

use crate::awg::AwgTunnel;
use crate::config::{parse_conf, resolve_endpoint};
use crate::doh_client::{plain_then_doh, AiSwitcher, Resolver, ResolverConfig, GEOHIDE_PLAIN_SERVERS};
use crate::dpi::{auto_select_for_service, candidate_strategies, presets_json, verify_preset, DpiEngine};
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
    policy: Policy,
    awg: Option<Arc<AwgTunnel>>,
    doh: Option<Arc<Resolver>>,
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
}

impl CoreState {
    fn new() -> Self {
        Self {
            policy: default_policy("smart"),
            awg: None,
            doh: None,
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
        }
    }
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
    let old = {
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        let old = st.doh.replace(res);
        if st.ai_switcher.is_none() {
            let sw = Arc::new(AiSwitcher::new(protect));
            if !st.ai_preferred.is_empty() {
                sw.set_preferred_provider(&st.ai_preferred);
            }
            st.ai_switcher = Some(sw);
        }
        st.logger.add("sys", "core", "doh", &bound, "ok", "start_doh");
        old
    };
    if let Some(r) = old {
        r.stop();
    }
    Ok(bound)
}

pub fn stop_doh() {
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
    let old = {
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        st.logger.add("sys", "core", "tgws", listen_addr, "ok", "start_tgws");
        st.tgws.replace(proxy)
    };
    if let Some(p) = old {
        p.stop();
    }
    Ok(link)
}

pub fn stop_tgws() {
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
    state().lock().unwrap_or_else(|e| e.into_inner()).policy = p;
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

    let on_inbound = Arc::new(|pkt: Vec<u8>| {
        let ns = state().lock().unwrap_or_else(|e| e.into_inner()).netstack.clone();
        if let Some(engine) = ns {
            engine.on_awg_inbound(pkt);
        }
    });
    let tunnel = AwgTunnel::start(&cfg, endpoint, protect, on_inbound)?;
    tunnel.initiate_handshake(false)?;

    let old = {
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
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
    let (logger, dns_cache, traffic) = {
        let st = state().lock().unwrap_or_else(|e| e.into_inner());
        (st.logger.clone(), st.dns_cache.clone(), st.traffic.clone())
    };
    let upstream = if upstream_dns.trim().is_empty() {
        "1.1.1.1:53".to_string()
    } else if upstream_dns.contains(':') {
        upstream_dns.trim().to_string()
    } else {
        format!("{}:53", upstream_dns.trim())
    };

    let protect_dns = protect.clone();
    let upstream_dns_c = upstream.clone();
    let resolve_dns: crate::netstack::DnsResolveFn = Arc::new(move |query, is_ai, is_sc| {
        let (doh_opt, ai_opt, plain_first, pref_id, awg_opt, ns_opt, logger_c) = {
            let st = state().lock().unwrap_or_else(|e| e.into_inner());
            (
                st.doh.clone(),
                st.ai_switcher.clone(),
                st.ai_plain_first,
                st.ai_preferred.clone(),
                st.awg.clone(),
                st.netstack.clone(),
                st.logger.clone(),
            )
        };
        if is_sc {
            let sc = Resolver::new(ResolverConfig {
                endpoints: vec!["https://dns.nullsproxy.com/dns-query".into()],
                timeout: Duration::from_secs(3),
                protect: protect_dns.clone(),
                ..Default::default()
            })?;
            return sc.resolve(query);
        }
        if is_ai {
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
            if plain_first && pref_id.is_empty() {
                if let (Some(awg), Some(ns)) = (awg_opt.as_ref(), ns_opt.as_ref()) {
                    return plain_then_doh(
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
                    );
                }
            }
            return fallback(query);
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
                awg_enabled: st.awg.as_ref().is_some_and(|a| a.is_running()),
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

    let engine = NetstackEngine::start(cfg)?;
    let old = {
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        st.logger.add("sys", "core", "router", &format!("fd={tun_fd} mtu={mtu}"), "ok", "start_router");
        st.netstack.replace(engine)
    };
    if let Some(o) = old {
        o.stop();
    }

    start_github_probe(protect);
    Ok(())
}

pub fn stop_all() {
    let (ns, awg, doh, ai, dpi, tgws) = {
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        st.github_gen += 1;
        st.github_route = Action::Empty;
        st.last_ai_dns.clear();
        st.current_mode.clear();
        (
            st.netstack.take(),
            st.awg.take(),
            st.doh.take(),
            st.ai_switcher.take(),
            st.dpi.clone(),
            st.tgws.take(),
        )
    };
    if let Some(x) = ns { x.stop(); }
    if let Some(x) = awg { x.stop(); }
    if let Some(x) = doh { x.stop(); }
    if let Some(x) = ai { x.stop(); }
    dpi.stop();
    if let Some(x) = tgws { x.stop(); }
}

pub fn is_running() -> bool {
    let st = state().lock().unwrap_or_else(|e| e.into_inner());
    st.awg.as_ref().is_some_and(|a| a.is_running())
        || st.dpi.is_running()
        || st.netstack.is_some()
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
    let timeout = Duration::from_millis(timeout_ms.max(1000) as u64);
    if awg.last_handshake_age_sec() < 0 {
        let _ = awg.initiate_handshake(false);
    }
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let age = awg.last_handshake_age_sec();
        if age >= 0 {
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
    let sw = {
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        if st.ai_switcher.is_none() {
            st.ai_switcher = Some(Arc::new(AiSwitcher::new(protect)));
        }
        st.ai_switcher.clone().unwrap()
    };
    sw.select_best_provider_json(test_domain)
}

pub fn probe_ai_hosts_json(hosts_csv: &str, _timeout_ms: i64, protect: Option<ProtectFn>) -> String {
    let hosts: Vec<String> = hosts_csv
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let sw = {
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        if st.ai_switcher.is_none() {
            st.ai_switcher = Some(Arc::new(AiSwitcher::new(protect)));
        }
        st.ai_switcher.clone().unwrap()
    };
    sw.probe_ai_hosts_json(&hosts)
}

pub fn set_external_socks(addr: &str, mode: &str) {
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    st.ext_socks_addr = addr.trim().to_string();
    st.ext_socks_mode = mode.trim().to_ascii_lowercase();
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

pub fn probe_awg_trace_json(timeout_ms: i64) -> String {
    let timeout = Duration::from_millis(timeout_ms.max(2000) as u64);
    let headers = [("User-Agent", "bypass-tunnel-trace")];
    match crate::http::request("GET", "https://www.cloudflare.com/cdn-cgi/trace", None, &headers, &[], timeout, 4096, None) {
        Ok(resp) if resp.status == 200 => {
            let text = String::from_utf8_lossy(&resp.body);
            let mut ip = "";
            let mut loc = "";
            for line in text.lines() {
                if let Some(v) = line.strip_prefix("ip=") { ip = v.trim(); }
                if let Some(v) = line.strip_prefix("loc=") { loc = v.trim(); }
            }
            serde_json::json!({ "ok": !ip.is_empty() || !loc.is_empty(), "ip": ip, "loc": loc.to_uppercase() }).to_string()
        }
        Ok(r) => serde_json::json!({ "ok": false, "error": format!("HTTP {}", r.status) }).to_string(),
        Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
    }
}

pub fn speed_test_awg(name: &str, config_text: &str, resolved_endpoint: &str, protect: Option<ProtectFn>) -> Result<f64, String> {
    if is_running() {
        return Err("сначала выключи туннель".into());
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
    let local_v4 = tunnel.local_ipv4().ok_or("AWG missing IPv4 address")?;
    let mtu = tunnel.mtu() as usize;

    let res = oneshot_https_download(&tunnel, local_v4, mtu, speed_ip, "speed.cloudflare.com", "/__down?bytes=3000000", Duration::from_secs(12), rx_rx);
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
            let _ = tls.writer().write_all(req.as_bytes());
        }
        while tls.wants_write() && s.can_send() {
            let mut out = Vec::new();
            if tls.write_tls(&mut out).is_ok() && !out.is_empty() {
                let _ = s.send_slice(&out);
            } else {
                break;
            }
        }
        while s.can_recv() {
            if let Ok(n) = s.recv_slice(&mut buf) {
                if n == 0 { break; }
                let mut slice = &buf[..n];
                let _ = tls.read_tls(&mut slice);
                let _ = tls.process_new_packets();
            } else {
                break;
            }
        }
        loop {
            match tls.reader().read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if started_rx.is_none() {
                        started_rx = Some(Instant::now());
                    }
                    got_bytes += n;
                }
                Err(_) => break,
            }
        }
        if matches!(s.state(), tcp::State::Closed | tcp::State::CloseWait | tcp::State::TimeWait) {
            break;
        }
    }
    if got_bytes < 64 * 1024 {
        return Err(format!("получено только {} КБ", got_bytes >> 10));
    }
    let dt = started_rx.map(|s| s.elapsed().as_secs_f64()).unwrap_or_else(|| t0.elapsed().as_secs_f64()).max(0.001);
    Ok((got_bytes as f64) * 8.0 / 1e6 / dt)
}

fn start_github_probe(protect: Option<ProtectFn>) {
    let my_gen = {
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        st.github_gen += 1;
        st.github_route = Action::Empty;
        st.github_gen
    };
    thread::spawn(move || {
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
