// No console window on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod daemon;
mod game;
mod ipc;
mod puzzle;
mod system;
mod tray;
mod updater;

use slint::{ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

slint::include_modules!();

fn collect_settings(app: &App) -> ipc::Settings {
    ipc::Settings {
        routing_mode: app.get_routing_mode().to_string(),
        filter_mode: app.get_filter_mode().to_string(),
        blacklist_domains: app.get_blacklist_domains().to_string(),
        whitelist_domains: app.get_whitelist_domains().to_string(),
        enable_tun: app.get_enable_tun(),
        enable_awg: app.get_enable_awg(),
        awg_auto_select: app.get_awg_auto_select(),
        awg_check_loc: app.get_awg_check_loc(),
        auto_pause_conflicts: app.get_auto_pause_conflicts(),
        enable_doh: app.get_enable_doh(),
        doh_endpoints: app.get_doh_endpoints().to_string(),
        enable_supercell_dns: app.get_enable_supercell_dns(),
        enable_ai: app.get_enable_ai(),
        ai_svc_chatgpt: app.get_ai_svc_chatgpt(),
        ai_svc_claude: app.get_ai_svc_claude(),
        ai_svc_gemini: app.get_ai_svc_gemini(),
        ai_svc_others: app.get_ai_svc_others(),
        ai_svc_apps: app.get_ai_svc_apps(),
        ai_custom_domains: app.get_ai_custom_domains().to_string(),
        ai_dns_mode: app.get_ai_dns_mode().to_string(),
        ai_dns_provider: app.get_ai_dns_provider().to_string(),
        ai_plain_first: app.get_ai_plain_first(),
        ai_quic_drop: app.get_ai_quic_drop(),
        ai_fallback_awg: app.get_ai_fallback_awg(),
        ai_route_awg: app.get_ai_route_awg(),
        enable_dpi: app.get_enable_dpi(),
        dpi_addr: app.get_dpi_addr().to_string(),
        dpi_preset_or_args: app.get_dpi_preset().to_string(),
        dpi_network_cache: Default::default(),
        dpi_yt_domains: app.get_dpi_yt_domains().to_string(),
        dpi_dc_domains: app.get_dpi_dc_domains().to_string(),
        dpi_extra_domains: app.get_dpi_extra_domains().to_string(),
        enable_tgws: app.get_enable_tgws(),
        tgws_addr: app.get_tgws_addr().to_string(),
        tgws_cf_workers: app.get_tgws_cf_workers().to_string(),
        ext_socks_addr: app.get_ext_socks_addr().to_string(),
        ext_socks_mode: app.get_ext_socks_mode().to_string(),
        selected_profile: app.get_selected_profile().to_string(),
        flow_log_enabled: app.get_flow_log_enabled(),
    }
}

fn apply_settings(app: &App, s: &ipc::Settings) {
    app.set_routing_mode(s.routing_mode.clone().into());
    app.set_filter_mode(s.filter_mode.clone().into());
    app.set_blacklist_domains(s.blacklist_domains.clone().into());
    app.set_whitelist_domains(s.whitelist_domains.clone().into());
    app.set_enable_tun(s.enable_tun);
    app.set_enable_awg(s.enable_awg);
    app.set_awg_auto_select(s.awg_auto_select);
    app.set_awg_check_loc(s.awg_check_loc);
    app.set_auto_pause_conflicts(s.auto_pause_conflicts);
    app.set_enable_doh(s.enable_doh);
    app.set_doh_endpoints(s.doh_endpoints.clone().into());
    app.set_enable_supercell_dns(s.enable_supercell_dns);
    app.set_enable_ai(s.enable_ai);
    app.set_ai_svc_chatgpt(s.ai_svc_chatgpt);
    app.set_ai_svc_claude(s.ai_svc_claude);
    app.set_ai_svc_gemini(s.ai_svc_gemini);
    app.set_ai_svc_others(s.ai_svc_others);
    app.set_ai_svc_apps(s.ai_svc_apps);
    app.set_ai_custom_domains(s.ai_custom_domains.clone().into());
    app.set_ai_dns_mode(s.ai_dns_mode.clone().into());
    app.set_ai_dns_provider(s.ai_dns_provider.clone().into());
    app.set_ai_plain_first(s.ai_plain_first);
    app.set_ai_quic_drop(s.ai_quic_drop);
    app.set_ai_fallback_awg(s.ai_fallback_awg);
    app.set_ai_route_awg(s.ai_route_awg);
    app.set_enable_dpi(s.enable_dpi);
    app.set_dpi_addr(s.dpi_addr.clone().into());
    app.set_dpi_preset(s.dpi_preset_or_args.clone().into());
    app.set_dpi_yt_domains(s.dpi_yt_domains.clone().into());
    app.set_dpi_dc_domains(s.dpi_dc_domains.clone().into());
    app.set_dpi_extra_domains(s.dpi_extra_domains.clone().into());
    app.set_enable_tgws(s.enable_tgws);
    app.set_tgws_addr(s.tgws_addr.clone().into());
    app.set_tgws_cf_workers(s.tgws_cf_workers.clone().into());
    app.set_ext_socks_addr(s.ext_socks_addr.clone().into());
    app.set_ext_socks_mode(if s.ext_socks_mode.is_empty() { "off".into() } else { s.ext_socks_mode.clone().into() });
    app.set_selected_profile(s.selected_profile.clone().into());
    app.set_flow_log_enabled(s.flow_log_enabled);
}

fn apply_profiles(app: &App, profiles: Vec<ipc::ProfileMeta>) {
    let items: Vec<ProfileItem> = profiles
        .into_iter()
        .map(|p| ProfileItem {
            name: p.name.into(),
            endpoint: p.endpoint.into(),
            awg_version: if p.awg_version.is_empty() { "wg".into() } else { p.awg_version.into() },
            mtu: p.mtu,
            ping_ms: p.ping_ms,
        })
        .collect();
    app.set_profiles(ModelRc::new(VecModel::from(items)));
}

fn apply_paused(app: &App, paused: &[String]) {
    app.set_paused_count(paused.len() as i32);
    app.set_paused_text(paused.join("\n").into());
}

fn apply_conflicts_response(app: &App, resp: ipc::Response, empty_msg: &str, non_empty_msg: &str) {
    apply_status(app, &resp.status);
    let paused = if !resp.paused_services.is_empty() || resp.status.paused_services.is_empty() {
        &resp.paused_services
    } else {
        &resp.status.paused_services
    };
    apply_paused(app, paused);
    let text = if !resp.ok {
        format!("Ошибка: {}", resp.error)
    } else if !resp.message.is_empty() {
        resp.message
    } else if resp.conflicts.is_empty() {
        empty_msg.into()
    } else {
        non_empty_msg.into()
    };
    app.set_scan_text(text.into());
    let items: Vec<ConflictItem> = resp
        .conflicts
        .into_iter()
        .map(|c| ConflictItem { id: c.id.into(), name: c.name.into(), details: c.details.join("\n").into() })
        .collect();
    app.set_conflicts(ModelRc::new(VecModel::from(items)));
}

fn apply_status(app: &App, s: &ipc::Status) {
    app.set_running(s.running);
    app.set_elevated(s.elevated);
    if !s.version.is_empty() {
        app.set_app_version(s.version.clone().into());
    }
    app.set_tgws_link(s.tgws_link.clone().into());
    app.set_active_ai_dns(if s.ai_dns.is_empty() { "авто".into() } else { s.ai_dns.clone().into() });
    app.set_active_dpi_preset(s.dpi_preset.clone().into());
    if !s.net_key.is_empty() {
        app.set_net_key(s.net_key.clone().into());
    }
    apply_paused(app, &s.paused_services);
    if !s.engine_info.is_empty() {
        app.set_engine_info(s.engine_info.clone().into());
    }
    if s.running {
        app.set_status_text("Подключено".into());
        let mut active = Vec::new();
        if s.tun { active.push("TUN"); }
        if s.awg { active.push("AWG"); }
        if s.doh { active.push("DoH"); }
        if s.dpi { active.push("DPI"); }
        if s.tgws { active.push("Telegram"); }
        let mut detail = active.join(" · ");
        if !s.profile_name.is_empty() {
            let loc = if s.exit_loc.is_empty() { String::new() } else { format!(" · {}", s.exit_loc) };
            detail = format!("{detail}  ({}{}{})", s.profile_name, loc, if s.endpoint.is_empty() { String::new() } else { format!(" · {}", s.endpoint) });
        }
        app.set_status_detail(detail.into());
    } else {
        app.set_status_text("Отключено".into());
        app.set_status_detail(
            if s.elevated {
                "Демон работает с правами root — доступен TUN и все модули".into()
            } else {
                "Обычный режим (DPI и Telegram без пароля). Для TUN нажми «Запустить root»".into()
            }
        );
    }
    tray::update(s.running, s.elevated, &app.get_status_detail());
}

fn apply_response(app: &App, res: Result<ipc::Response, String>, update_settings: bool) {
    app.set_busy(false);
    match res {
        Ok(r) => {
            apply_status(app, &r.status);
            if update_settings {
                if let Some(ref s) = r.settings {
                    apply_settings(app, s);
                }
            }
            if !r.profiles.is_empty() || r.message.contains("удалён") || r.message.contains("Импортировано") || r.message.contains("Создан") {
                apply_profiles(app, r.profiles);
            }
            if r.ok {
                app.set_error_text("".into());
                if !r.message.is_empty() {
                    app.set_toast_text(r.message.into());
                }
            } else {
                app.set_toast_text("".into());
                app.set_error_text(format!("Ошибка: {}", r.error).into());
            }
        }
        Err(e) => {
            app.set_toast_text("".into());
            app.set_error_text(e.into());
        }
    }
}

fn spawn_call<F>(app: &App, req: ipc::Request, on_done: F)
where
    F: FnOnce(&App, Result<ipc::Response, String>) + Send + 'static,
{
    app.set_busy(true);
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let res = ipc::call(req);
        let _ = weak.upgrade_in_event_loop(move |app| {
            on_done(&app, res);
        });
    });
}

fn format_probe(v: &serde_json::Value) -> String {
    let Some(arr) = v.as_array() else {
        return v.to_string();
    };
    let mut lines = Vec::new();
    for item in arr {
        let id = item.get("id").and_then(|x| x.as_str()).unwrap_or("?");
        let ok = item.get("ok").and_then(|x| x.as_bool()).unwrap_or(false);
        let code = item.get("status_code").and_then(|x| x.as_i64()).unwrap_or(0);
        let ms = item.get("latency_ms").and_then(|x| x.as_i64()).unwrap_or(0);
        let kb = item.get("bytes").and_then(|x| x.as_i64()).unwrap_or(0) / 1024;
        let mark = if ok { "OK  " } else { "FAIL" };
        let err = item.get("error").and_then(|x| x.as_str()).unwrap_or("");
        if ok {
            lines.push(format!("{mark} {id:<14} HTTP {code}  {kb:>3}KB  {ms:>4}ms"));
        } else {
            lines.push(format!("{mark} {id:<14} {err}"));
        }
    }
    lines.join("\n")
}

fn format_flow_log(v: &serde_json::Value) -> String {
    let Some(arr) = v.as_array() else {
        return "Лог пуст.".into();
    };
    if arr.is_empty() {
        return "Лог пуст. Включи запись и открой сайт/приложение.".into();
    }
    let mut lines = Vec::new();
    for item in arr.iter().take(120) {
        let ts = item.get("ts").and_then(|x| x.as_str()).unwrap_or("");
        let proto = item.get("proto").and_then(|x| x.as_str()).unwrap_or("");
        let domain = item.get("domain").and_then(|x| x.as_str()).unwrap_or("");
        let dst = item.get("dst").and_then(|x| x.as_str()).unwrap_or("");
        let route = item.get("route").and_then(|x| x.as_str()).unwrap_or("");
        let reason = item.get("reason").and_then(|x| x.as_str()).unwrap_or("");
        let host = if !domain.is_empty() { domain } else { dst };
        lines.push(format!("{ts}  [{proto:<4}] {route:<12} {host}  ({reason})"));
    }
    lines.join("\n")
}

fn format_dpi_auto(service: &str, r: &ipc::Response) -> String {
    let Some(ref data) = r.data else {
        return r.error.clone();
    };
    if service == "all" {
        let mut lines = Vec::new();
        if let Some(winner) = data.get("winner").and_then(|x| x.as_str()) {
            if !winner.is_empty() {
                lines.push(format!("Применено: {winner}"));
            }
        }
        if let Some(reports) = data.get("reports").and_then(|x| x.as_array()) {
            for rep in reports {
                let id = rep.get("preset_id").and_then(|x| x.as_str()).unwrap_or("?");
                let passed = rep.get("passed").and_then(|x| x.as_i64()).unwrap_or(0);
                let total = rep.get("total").and_then(|x| x.as_i64()).unwrap_or(0);
                let kb = rep.get("bytes").and_then(|x| x.as_i64()).unwrap_or(0) / 1024;
                let ms = rep.get("avg_latency_ms").and_then(|x| x.as_i64()).unwrap_or(0);
                lines.push(format!("{id:<18} {passed}/{total}  {kb:>3}KB  {ms:>4}ms"));
            }
        }
        return lines.join("\n");
    }
    let ok = data.get("ok").and_then(|x| x.as_bool()).unwrap_or(false);
    let preset = data.get("preset").and_then(|x| x.as_str()).unwrap_or("");
    let passed = data.get("passed").and_then(|x| x.as_i64()).unwrap_or(0);
    let total = data.get("total").and_then(|x| x.as_i64()).unwrap_or(0);
    let kb = data.get("bytes").and_then(|x| x.as_i64()).unwrap_or(0) / 1024;
    let ms = data.get("latency_ms").and_then(|x| x.as_i64()).unwrap_or(0);
    if ok {
        format!("{service}: {preset} ({passed}/{total}, {kb}KB, {ms}ms) — применено")
    } else {
        let err = data.get("error").and_then(|x| x.as_str()).unwrap_or("не найдено");
        format!("{service}: {passed}/{total} ({preset}) — {err}")
    }
}

fn format_ai_probe(v: &serde_json::Value) -> String {
    let mut lines = Vec::new();
    if let Some(active) = v.get("active").and_then(|x| x.as_str()) {
        lines.push(format!("Активный: {}", if active.is_empty() { "не найден" } else { active }));
    }
    if let Some(arr) = v.get("results").and_then(|x| x.as_array()) {
        for r in arr {
            let id = r.get("id").and_then(|x| x.as_str()).unwrap_or("?");
            let ok = r.get("ok").and_then(|x| x.as_bool()).unwrap_or(false);
            let ms = r.get("latency_ms").and_then(|x| x.as_i64()).unwrap_or(0);
            let sub = r.get("substituted").and_then(|x| x.as_bool()).unwrap_or(false);
            let tag = if sub { "подмена" } else { "прямо  " };
            let err = r.get("error").and_then(|x| x.as_str()).unwrap_or("");
            if ok {
                lines.push(format!("OK   {id:<12} {tag} {ms:>4}ms"));
            } else {
                lines.push(format!("FAIL {id:<12} {tag} {ms:>4}ms  {err}"));
            }
        }
    }
    lines.join("\n")
}

fn format_ai_hosts_probe(v: &serde_json::Value) -> String {
    let mut lines = Vec::new();
    if let Some(arr) = v.get("results").and_then(|x| x.as_array()) {
        for r in arr {
            let host = r.get("host").and_then(|x| x.as_str()).unwrap_or("?");
            let short = host
                .trim_end_matches(".googleapis.com")
                .trim_end_matches(".clients6.google.com");
            let ok = r.get("ok").and_then(|x| x.as_bool()).unwrap_or(false);
            let blocked = r.get("region_blocked").and_then(|x| x.as_bool()).unwrap_or(false);
            let sub = r.get("substituted").and_then(|x| x.as_bool()).unwrap_or(false);
            let prov = r.get("provider").and_then(|x| x.as_str()).unwrap_or("-");
            let ms = r.get("latency_ms").and_then(|x| x.as_i64()).unwrap_or(0);
            let err = r.get("error").and_then(|x| x.as_str()).unwrap_or("");
            let mark = if blocked { "GEO " } else if ok { "OK  " } else { "FAIL" };
            let tag = if sub { "подмена" } else { "прямо  " };
            if err.is_empty() {
                lines.push(format!("{mark} {short:<28} {prov:<10} {tag} {ms:>4}ms"));
            } else {
                lines.push(format!("{mark} {short:<28} {prov:<10} {tag} {ms:>4}ms  {err}"));
            }
        }
    }
    lines.join("\n")
}

fn apply_update_data(app: &App, d: &serde_json::Value) {
    let avail = d.get("available").and_then(|x| x.as_bool()).unwrap_or(false);
    let latest = d.get("latest").and_then(|x| x.as_str()).unwrap_or("");
    let current = d.get("current").and_then(|x| x.as_str()).unwrap_or("");
    let url = d.get("url").and_then(|x| x.as_str()).unwrap_or("");
    let asset_url = d.get("asset_url").and_then(|x| x.as_str()).unwrap_or("");
    updater::set_expected(d.get("asset_sha256").and_then(|x| x.as_str()).unwrap_or(""));
    app.set_update_available(avail);
    app.set_update_url(url.into());
    app.set_update_asset_url(asset_url.into());
    if avail {
        app.set_update_text(format!("Доступна v{latest} (установлена v{current})").into());
    } else if !current.is_empty() {
        app.set_update_text(format!("Актуальная версия: v{current}").into());
    }
}

fn main() -> Result<(), slint::PlatformError> {
    updater::cleanup_old_binary();
    let app = App::new()?;

    // Auto-start bypassd (and immediately elevate on Linux via pkexec if not root yet).
    app.set_busy(true);
    app.set_status_detail("Запускаю фоновый движок bypassd…".into());
    {
        let weak = app.as_weak();
        std::thread::spawn(move || {
            #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
            let mut elev_note: Option<String> = None;
            #[cfg(target_os = "linux")]
            let status_res = {
                let live = ipc::call(ipc::Request { cmd: "status".into(), ..Default::default() });
                match live {
                    Ok(r) if r.status.elevated => Ok(r),
                    _ => {
                        if daemon::service_installed() && daemon::wait_existing(std::time::Duration::from_millis(1500)) {
                            ipc::call(ipc::Request { cmd: "status".into(), ..Default::default() })
                        } else {
                            let _ = weak.upgrade_in_event_loop(|app| {
                                app.set_status_detail("Однократная настройка службы bypassd…".into());
                            });
                            match daemon::restart_elevated() {
                                Ok(()) => ipc::call(ipc::Request { cmd: "status".into(), ..Default::default() }),
                                Err(e) => {
                                    elev_note = Some(e);
                                    daemon::ensure_running().and_then(|_| {
                                        ipc::call(ipc::Request { cmd: "status".into(), ..Default::default() })
                                    })
                                }
                            }
                        }
                    }
                }
            };
            #[cfg(not(target_os = "linux"))]
            let status_res = daemon::ensure_running()
                .and_then(|_| ipc::call(ipc::Request { cmd: "status".into(), ..Default::default() }));
            let presets_res = ipc::call(ipc::Request { cmd: "dpi_presets".into(), ..Default::default() });
            let weak_upd = weak.clone();
            let _ = weak.upgrade_in_event_loop(move |app| {
                apply_response(&app, status_res, true);
                if let Some(msg) = elev_note {
                    app.set_toast_text(msg.into());
                }
                if let Ok(pr) = presets_res {
                    if let Some(val) = pr.data {
                        if let Ok(list) = serde_json::from_value::<Vec<ipc::DpiPreset>>(val) {
                            let items: Vec<PresetItem> = list
                                .into_iter()
                                .map(|p| PresetItem {
                                    id: p.id.into(),
                                    title: p.title.into(),
                                    description: p.description.into(),
                                    args: p.args.into(),
                                })
                                .collect();
                            app.set_dpi_presets(ModelRc::new(VecModel::from(items)));
                        }
                    }
                }
            });
            // Non-blocking background update check (never stalls startup).
            if let Ok(upd) = ipc::call(ipc::Request { cmd: "check_update".into(), ..Default::default() }) {
                if upd.ok {
                    if let Some(d) = upd.data {
                        let _ = weak_upd.upgrade_in_event_loop(move |app| {
                            apply_update_data(&app, &d);
                        });
                    }
                }
            }
        });
    }

    // Toggle connect / disconnect (auto-elevates via pkexec when TUN is requested on Linux)
    {
        let weak = app.as_weak();
        app.on_toggle_tunnel(move || {
            let Some(app) = weak.upgrade() else { return };
            if app.get_running() {
                return spawn_call(&app, ipc::Request { cmd: "down".into(), ..Default::default() }, |app, r| {
                    apply_response(app, r, false);
                });
            }
            let s = collect_settings(&app);
            let need_root = s.enable_tun && !app.get_elevated() && !cfg!(windows);
            app.set_busy(true);
            app.set_status_text("Подключение…".into());
            let weak_cb = app.as_weak();
            std::thread::spawn(move || {
                if need_root {
                    if let Err(e) = daemon::restart_elevated() {
                        let _ = weak_cb.upgrade_in_event_loop(move |app| {
                            app.set_busy(false);
                            app.set_status_text("Отключено".into());
                            app.set_error_text(e.clone().into());
                            app.set_toast_text(e.into());
                        });
                        return;
                    }
                }
                let res = ipc::call(ipc::Request {
                    cmd: "up".into(),
                    tun: s.enable_tun,
                    dpi: s.enable_dpi,
                    tgws: s.enable_tgws,
                    settings: Some(s),
                    ..Default::default()
                });
                let _ = weak_cb.upgrade_in_event_loop(move |app| {
                    apply_response(&app, res, true);
                });
            });
        });
    }

    // Cycle routing mode on hero badge
    {
        let weak = app.as_weak();
        app.on_cycle_mode(move || {
            let Some(app) = weak.upgrade() else { return };
            let next = match app.get_routing_mode().as_str() {
                "smart" => "awg_all",
                "awg_all" => "dpi_only",
                _ => "smart",
            };
            app.set_routing_mode(next.into());
            let s = collect_settings(&app);
            spawn_call(&app, ipc::Request { cmd: "save_settings".into(), settings: Some(s), ..Default::default() }, |app, r| {
                apply_response(app, r, false);
            });
        });
    }

    // Save settings
    {
        let weak = app.as_weak();
        app.on_save_settings(move || {
            let Some(app) = weak.upgrade() else { return };
            let s = collect_settings(&app);
            spawn_call(&app, ipc::Request { cmd: "save_settings".into(), settings: Some(s), ..Default::default() }, |app, r| {
                apply_response(app, r, false);
            });
        });
    }

    // Refresh status
    {
        let weak = app.as_weak();
        app.on_refresh_status(move || {
            let Some(app) = weak.upgrade() else { return };
            spawn_call(&app, ipc::Request { cmd: "status".into(), ..Default::default() }, |app, r| {
                apply_response(app, r, true);
            });
        });
    }

    // Manual elevate daemon (pkexec)
    {
        let weak = app.as_weak();
        app.on_elevate_daemon(move || {
            let Some(app) = weak.upgrade() else { return };
            app.set_busy(true);
            app.set_toast_text("Запрос прав root через pkexec…".into());
            let weak_cb = app.as_weak();
            std::thread::spawn(move || {
                let res = daemon::restart_elevated()
                    .and_then(|_| ipc::call(ipc::Request { cmd: "status".into(), ..Default::default() }));
                let _ = weak_cb.upgrade_in_event_loop(move |app| {
                    apply_response(&app, res, true);
                    if app.get_elevated() {
                        app.set_toast_text("bypassd запущен от root — TUN доступен".into());
                    }
                });
            });
        });
    }

    // Probe services
    {
        let weak = app.as_weak();
        app.on_run_probe(move || {
            let Some(app) = weak.upgrade() else { return };
            app.set_probe_text("Проверка связи…".into());
            spawn_call(&app, ipc::Request { cmd: "probe".into(), ..Default::default() }, |app, r| {
                app.set_busy(false);
                match r {
                    Ok(resp) if resp.ok => {
                        if let Some(d) = resp.data {
                            app.set_probe_text(format_probe(&d).into());
                        }
                        app.set_toast_text("Проверка завершена".into());
                    }
                    Ok(resp) => app.set_probe_text(format!("Ошибка: {}", resp.error).into()),
                    Err(e) => app.set_probe_text(e.into()),
                }
            });
        });
    }

    // Import profile (.conf / .zip via native zenity picker)
    {
        let weak = app.as_weak();
        app.on_import_profile(move || {
            let Some(app) = weak.upgrade() else { return };
            app.set_busy(true);
            let weak_cb = app.as_weak();
            std::thread::spawn(move || {
                let picked = system::pick_open_file("Импорт профиля AmneziaWG", "AmneziaWG | *.conf *.zip");
                let Some(path) = picked else {
                    let _ = weak_cb.upgrade_in_event_loop(|app| app.set_busy(false));
                    return;
                };
                let res = ipc::call(ipc::Request { cmd: "profile_import".into(), path, ..Default::default() });
                let _ = weak_cb.upgrade_in_event_loop(move |app| apply_response(&app, res, true));
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_import_base_awg(move || {
            let Some(app) = weak.upgrade() else { return };
            spawn_call(&app, ipc::Request { cmd: "import_base_awg".into(), ..Default::default() }, |app, r| {
                apply_response(app, r, true);
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_ping_profiles(move || {
            let Some(app) = weak.upgrade() else { return };
            app.set_toast_text("Измеряю пинг профилей…".into());
            spawn_call(&app, ipc::Request { cmd: "profiles_ping".into(), force: true, ..Default::default() }, |app, r| {
                apply_response(app, r, false);
            });
        });
    }

    // Select / Edit / Export / Save / Delete profile
    {
        let weak = app.as_weak();
        app.on_select_profile(move |name| {
            let Some(app) = weak.upgrade() else { return };
            spawn_call(&app, ipc::Request { cmd: "profile_select".into(), name: name.to_string(), ..Default::default() }, |app, r| {
                apply_response(app, r, true);
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_export_profile(move |name| {
            let Some(app) = weak.upgrade() else { return };
            let n = name.to_string();
            let default_file = format!("{n}.conf");
            app.set_busy(true);
            let weak_cb = app.as_weak();
            std::thread::spawn(move || {
                let picked = system::pick_save_file("Экспорт профиля AmneziaWG", &default_file);
                let Some(path) = picked else {
                    let _ = weak_cb.upgrade_in_event_loop(|app| app.set_busy(false));
                    return;
                };
                let res = ipc::call(ipc::Request { cmd: "profile_export".into(), name: n, path, ..Default::default() });
                let _ = weak_cb.upgrade_in_event_loop(move |app| apply_response(&app, res, false));
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_edit_profile(move |name| {
            let Some(app) = weak.upgrade() else { return };
            let n = name.to_string();
            spawn_call(&app, ipc::Request { cmd: "profile_read".into(), name: n.clone(), ..Default::default() }, move |app, r| {
                app.set_busy(false);
                match r {
                    Ok(resp) if resp.ok => {
                        app.set_edit_profile_name(n.into());
                        app.set_edit_profile_conf(resp.text.into());
                    }
                    Ok(resp) => app.set_toast_text(format!("Ошибка: {}", resp.error).into()),
                    Err(e) => app.set_toast_text(e.into()),
                }
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_save_profile(move || {
            let Some(app) = weak.upgrade() else { return };
            let req = ipc::Request {
                cmd: "profile_save".into(),
                name: app.get_edit_profile_name().to_string(),
                text: app.get_edit_profile_conf().to_string(),
                ..Default::default()
            };
            spawn_call(&app, req, |app, r| apply_response(app, r, true));
        });
    }
    {
        let weak = app.as_weak();
        app.on_delete_profile(move |name| {
            let Some(app) = weak.upgrade() else { return };
            spawn_call(&app, ipc::Request { cmd: "profile_delete".into(), name: name.to_string(), ..Default::default() }, |app, r| {
                apply_response(app, r, true);
            });
        });
    }

    // WARP generator
    {
        let weak = app.as_weak();
        app.on_generate_warp(move || {
            let Some(app) = weak.upgrade() else { return };
            app.set_warp_log("Генерирую ключи Cloudflare WARP…".into());
            let req = ipc::Request {
                cmd: "warp_generate".into(),
                warp_type: app.get_warp_type().to_string(),
                warp_dns: app.get_warp_dns().to_string(),
                warp_ipv6: app.get_warp_ipv6(),
                ..Default::default()
            };
            spawn_call(&app, req, |app, r| {
                match &r {
                    Ok(resp) if resp.ok => app.set_warp_log(resp.message.clone().into()),
                    Ok(resp) => app.set_warp_log(format!("Ошибка: {}", resp.error).into()),
                    Err(e) => app.set_warp_log(e.clone().into()),
                }
                apply_response(app, r, true);
            });
        });
    }

    // DPI auto-select
    {
        let weak = app.as_weak();
        app.on_dpi_autoselect(move |svc| {
            let Some(app) = weak.upgrade() else { return };
            let svc_s = svc.to_string();
            app.set_dpi_auto_log(format!("Автоподбор ({svc_s})… проверяю реальные потоки…").into());
            spawn_call(&app, ipc::Request { cmd: "dpi_autoselect".into(), service: svc_s.clone(), ..Default::default() }, move |app, r| {
                match &r {
                    Ok(resp) => app.set_dpi_auto_log(format_dpi_auto(&svc_s, resp).into()),
                    Err(e) => app.set_dpi_auto_log(e.clone().into()),
                }
                apply_response(app, r, true);
            });
        });
    }

    // zapret2 (alternative to TUN for YouTube/Discord)
    {
        let weak = app.as_weak();
        app.on_zapret_cmd(move |cmd| {
            let Some(app) = weak.upgrade() else { return };
            let cmd_s = cmd.to_string();
            spawn_call(&app, ipc::Request { cmd: cmd_s, ..Default::default() }, |app, r| {
                if let Ok(ref resp) = r {
                    if let Some(ref d) = resp.data {
                        let installed = d.get("installed").and_then(|v| v.as_bool()).unwrap_or(false);
                        let running = d.get("running").and_then(|v| v.as_bool()).unwrap_or(false);
                        let busy = d.get("busy").and_then(|v| v.as_bool()).unwrap_or(false);
                        let progress = d.get("progress").and_then(|v| v.as_str()).unwrap_or("");
                        let zerr = d.get("error").and_then(|v| v.as_str()).unwrap_or("");
                        let net = d.get("network").and_then(|v| v.as_str()).unwrap_or("");
                        app.set_zapret_installed(installed);
                        app.set_zapret_running(running);
                        app.set_zapret_busy(busy);
                        let st = if running {
                            "Работает"
                        } else if busy {
                            "Выполняется…"
                        } else if installed {
                            "Установлен (остановлен)"
                        } else {
                            "Не установлен"
                        };
                        app.set_zapret_status_text(
                            format!("zapret2: {st}{}", if net.is_empty() { String::new() } else { format!(" · сеть: {net}") }).into()
                        );
                        let mut lines = Vec::new();
                        if !progress.is_empty() {
                            lines.push(progress.to_string());
                        }
                        if !zerr.is_empty() {
                            lines.push(format!("Ошибка: {zerr}"));
                        }
                        if let Some(arr) = d.get("choices").and_then(|v| v.as_array()) {
                            for c in arr {
                                let g = c.get("group").and_then(|v| v.as_str()).unwrap_or("?");
                                let s = c.get("strategy").and_then(|v| v.as_str()).unwrap_or("?");
                                lines.push(format!("{g}: {s}"));
                            }
                        }
                        app.set_zapret_detail_text(lines.join("\n").into());
                    }
                } else if let Err(ref e) = r {
                    app.set_zapret_detail_text(e.clone().into());
                }
                apply_response(app, r, false);
            });
        });
    }

    // AI DNS probe & cache clear
    {
        let weak = app.as_weak();
        app.on_ai_best_dns(move || {
            let Some(app) = weak.upgrade() else { return };
            app.set_ai_probe_log("Проверяю Smart DNS провайдеров…".into());
            spawn_call(&app, ipc::Request { cmd: "ai_best_dns".into(), ..Default::default() }, |app, r| {
                if let Ok(ref resp) = r {
                    if let Some(ref d) = resp.data {
                        app.set_ai_probe_log(format_ai_probe(d).into());
                    }
                }
                apply_response(app, r, true);
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_ai_probe_hosts(move || {
            let Some(app) = weak.upgrade() else { return };
            app.set_ai_probe_log("Проверяю Gemini, Antigravity, ChatGPT, Claude…".into());
            spawn_call(&app, ipc::Request { cmd: "probe_ai_hosts".into(), ..Default::default() }, |app, r| {
                if let Ok(ref resp) = r {
                    if let Some(ref d) = resp.data {
                        app.set_ai_probe_log(format_ai_hosts_probe(d).into());
                    }
                }
                apply_response(app, r, false);
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_ai_clear_cache(move || {
            let Some(app) = weak.upgrade() else { return };
            spawn_call(&app, ipc::Request { cmd: "ai_clear_cache".into(), ..Default::default() }, |app, r| {
                apply_response(app, r, false);
            });
        });
    }

    // Backup export / import
    {
        let weak = app.as_weak();
        app.on_export_backup(move || {
            let Some(app) = weak.upgrade() else { return };
            app.set_busy(true);
            let weak_cb = app.as_weak();
            std::thread::spawn(move || {
                let picked = system::pick_save_file("Экспорт бэкапа", "bypass-tunnel-backup.zip");
                let Some(path) = picked else {
                    let _ = weak_cb.upgrade_in_event_loop(|app| app.set_busy(false));
                    return;
                };
                let res = ipc::call(ipc::Request { cmd: "export_backup".into(), path, ..Default::default() });
                let _ = weak_cb.upgrade_in_event_loop(move |app| apply_response(&app, res, false));
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_import_backup(move || {
            let Some(app) = weak.upgrade() else { return };
            app.set_busy(true);
            let weak_cb = app.as_weak();
            std::thread::spawn(move || {
                let picked = system::pick_open_file("Импорт бэкапа", "ZIP | *.zip");
                let Some(path) = picked else {
                    let _ = weak_cb.upgrade_in_event_loop(|app| app.set_busy(false));
                    return;
                };
                let res = ipc::call(ipc::Request { cmd: "import_backup".into(), path, ..Default::default() });
                let _ = weak_cb.upgrade_in_event_loop(move |app| apply_response(&app, res, true));
            });
        });
    }

    // Conflict scanner + pause/restore
    {
        let weak = app.as_weak();
        app.on_scan_conflicts(move || {
            let Some(app) = weak.upgrade() else { return };
            app.set_scan_text("Проверяю…".into());
            spawn_call(&app, ipc::Request { cmd: "scan".into(), ..Default::default() }, |app, r| {
                app.set_busy(false);
                match r {
                    Ok(resp) => apply_conflicts_response(
                        app,
                        resp,
                        "Ничего из известного списка не запущено.",
                        "Они могут мешать Bypass Tunnel. Автозапуск не меняется.",
                    ),
                    Err(e) => app.set_scan_text(e.into()),
                }
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_stop_conflict(move |id| {
            let Some(app) = weak.upgrade() else { return };
            app.set_scan_text("Останавливаю…".into());
            spawn_call(&app, ipc::Request { cmd: "stop".into(), id: id.to_string(), ..Default::default() }, |app, r| {
                app.set_busy(false);
                match r {
                    Ok(resp) => apply_conflicts_response(
                        app,
                        resp,
                        "Остановлено. Конфликтов больше нет.",
                        "Часть инструментов ещё запущена.",
                    ),
                    Err(e) => app.set_scan_text(e.into()),
                }
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_stop_all_conflicts(move || {
            let Some(app) = weak.upgrade() else { return };
            app.set_scan_text("Останавливаю конфликтующие службы…".into());
            spawn_call(&app, ipc::Request { cmd: "stop_all".into(), ..Default::default() }, |app, r| {
                app.set_busy(false);
                match r {
                    Ok(resp) => apply_conflicts_response(
                        app,
                        resp,
                        "Все автопауза-конфликты остановлены.",
                        "Часть служб осталась (напр. Tailscale или без прав root).",
                    ),
                    Err(e) => app.set_scan_text(e.into()),
                }
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_restore_conflicts(move || {
            let Some(app) = weak.upgrade() else { return };
            app.set_scan_text("Возвращаю приостановленные службы…".into());
            spawn_call(&app, ipc::Request { cmd: "restore_conflicts".into(), ..Default::default() }, |app, r| {
                app.set_busy(false);
                match r {
                    Ok(resp) => apply_conflicts_response(
                        app,
                        resp,
                        "Службы возвращены.",
                        "Проверь список служб выше.",
                    ),
                    Err(e) => app.set_scan_text(e.into()),
                }
            });
        });
    }

    // Updates check & self-update (GitHub Releases)
    {
        let weak = app.as_weak();
        app.on_check_update(move || {
            let Some(app) = weak.upgrade() else { return };
            app.set_update_text("Проверяю релизы на GitHub…".into());
            spawn_call(&app, ipc::Request { cmd: "check_update".into(), ..Default::default() }, |app, r| {
                app.set_busy(false);
                match r {
                    Ok(resp) if resp.ok => {
                        if let Some(d) = resp.data {
                            apply_update_data(app, &d);
                        }
                        if !resp.message.is_empty() {
                            app.set_toast_text(resp.message.into());
                        }
                    }
                    Ok(resp) => app.set_update_text(format!("Ошибка: {}", resp.error).into()),
                    Err(e) => app.set_update_text(e.into()),
                }
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_apply_update(move || {
            let Some(app) = weak.upgrade() else { return };
            let url = app.get_update_asset_url().to_string();
            if url.trim().is_empty() {
                app.set_update_text("Нет файла обновления для этой платформы".into());
                return;
            }
            app.set_busy(true);
            app.set_update_text("Скачиваю и устанавливаю обновление…".into());
            let weak_cb = app.as_weak();
            std::thread::spawn(move || {
                match updater::download_and_apply(&url) {
                    Ok(()) => {
                        let _ = slint::invoke_from_event_loop(|| {
                            let _ = slint::quit_event_loop();
                        });
                    }
                    Err(e) => {
                        let _ = weak_cb.upgrade_in_event_loop(move |app| {
                            app.set_busy(false);
                            app.set_update_text(format!("Ошибка: {e}").into());
                            app.set_toast_text(e.into());
                        });
                    }
                }
            });
        });
    }

    // Flow log
    {
        let weak = app.as_weak();
        app.on_toggle_flow_log(move |on| {
            let Some(app) = weak.upgrade() else { return };
            spawn_call(&app, ipc::Request { cmd: "flow_log_enable".into(), enabled: on, ..Default::default() }, |app, r| {
                apply_response(app, r, false);
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_refresh_flow_log(move || {
            let Some(app) = weak.upgrade() else { return };
            spawn_call(&app, ipc::Request { cmd: "flow_log".into(), ..Default::default() }, |app, r| {
                app.set_busy(false);
                if let Ok(resp) = r {
                    if let Some(ref l) = resp.log {
                        app.set_flow_log_text(format_flow_log(l).into());
                    }
                }
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_clear_flow_log(move || {
            let Some(app) = weak.upgrade() else { return };
            spawn_call(&app, ipc::Request { cmd: "flow_log_clear".into(), ..Default::default() }, |app, r| {
                app.set_busy(false);
                if r.is_ok() {
                    app.set_flow_log_text("Лог очищен.".into());
                }
            });
        });
    }

    // Clipboard & URL helpers
    {
        let weak = app.as_weak();
        app.on_copy_text(move |t| {
            let Some(app) = weak.upgrade() else { return };
            match system::copy_to_clipboard(&t) {
                Ok(()) => app.set_toast_text("Скопировано в буфер обмена".into()),
                Err(e) => app.set_toast_text(e.into()),
            }
        });
    }
    app.on_open_url(|u| system::open_url(&u));
    {
        let weak = app.as_weak();
        app.on_copy_cf_worker(move || {
            let Some(app) = weak.upgrade() else { return };
            match system::copy_to_clipboard(system::FLOWSEAL_WORKER_JS) {
                Ok(()) => app.set_toast_text("Код Cloudflare Worker скопирован".into()),
                Err(e) => app.set_toast_text(e.into()),
            }
        });
    }

    // Fruit Ninja (embedded HTML5/WASM)
    {
        let weak = app.as_weak();
        app.on_open_fruit_ninja(move || {
            let Some(app) = weak.upgrade() else { return };
            match game::launch_fruit_ninja() {
                Ok(msg) => app.set_toast_text(msg.into()),
                Err(e) => app.set_toast_text(e.into()),
            }
        });
    }

    // Tunnel Puzzle (native Slint port)
    let sync_puzzle = |app: &App, board: &puzzle::Board, save: &puzzle::Save| {
        app.set_puzzle_size(board.size as i32);
        app.set_puzzle_level(save.level);
        app.set_puzzle_tokens(save.tokens);
        app.set_puzzle_solved(board.solved);
        let tiles: Vec<PuzzleTile> = board
            .tiles
            .iter()
            .enumerate()
            .map(|(i, &mask)| PuzzleTile {
                n: mask & puzzle::N != 0,
                e: mask & puzzle::E != 0,
                s: mask & puzzle::S != 0,
                w: mask & puzzle::W != 0,
                lit: board.lit.get(i).copied().unwrap_or(false),
                blocked: mask == 0,
                row: (i / board.size) as i32,
                col: (i % board.size) as i32,
                idx: i as i32,
            })
            .collect();
        app.set_puzzle_tiles(ModelRc::new(VecModel::from(tiles)));
    };
    let p_save = Rc::new(RefCell::new(puzzle::load_save()));
    let p_board = Rc::new(RefCell::new(puzzle::Board::load(p_save.borrow().level)));
    sync_puzzle(&app, &p_board.borrow(), &p_save.borrow());
    {
        let weak = app.as_weak();
        let save = Rc::clone(&p_save);
        let board = Rc::clone(&p_board);
        app.on_puzzle_tap(move |idx| {
            let Some(app) = weak.upgrade() else { return };
            let mut b = board.borrow_mut();
            let solved_now = b.tap(idx as usize);
            let mut s = save.borrow_mut();
            if solved_now && !b.awarded {
                b.awarded = true;
                s.tokens += 10;
                puzzle::store_save(&s);
            }
            sync_puzzle(&app, &b, &s);
        });
    }
    {
        let weak = app.as_weak();
        let save = Rc::clone(&p_save);
        let board = Rc::clone(&p_board);
        app.on_puzzle_next(move || {
            let Some(app) = weak.upgrade() else { return };
            let mut s = save.borrow_mut();
            s.level += 1;
            puzzle::store_save(&s);
            let mut b = board.borrow_mut();
            *b = puzzle::Board::load(s.level);
            sync_puzzle(&app, &b, &s);
        });
    }
    {
        let weak = app.as_weak();
        let save = Rc::clone(&p_save);
        let board = Rc::clone(&p_board);
        app.on_puzzle_reset(move || {
            let Some(app) = weak.upgrade() else { return };
            let s = save.borrow();
            let mut b = board.borrow_mut();
            *b = puzzle::Board::load(s.level);
            sync_puzzle(&app, &b, &s);
        });
    }

    let has_tray = tray::init(app.as_weak());
    let result = if has_tray {
        app.window().on_close_requested(|| {
            tray::mark_hidden();
            slint::CloseRequestResponse::HideWindow
        });
        app.show().and_then(|()| slint::run_event_loop_until_quit())
    } else {
        app.run()
    };
    daemon::shutdown_if_owned();
    result
}
