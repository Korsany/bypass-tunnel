#[cfg(feature = "rustcore")]
mod core_jni;
mod fn_game;
mod gl;
#[path = "../../../desktop/gui/src/puzzle.rs"]
mod puzzle;
mod state;
mod ui;

use gl::Renderer;
use jni::objects::{GlobalRef, JByteArray, JClass, JString, JValue};
use jni::sys::{jboolean, jfloat, jint, jstring};
use jni::{JNIEnv, JavaVM};
use serde_json::{json, Value};
use state::AppStore;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use ui::{AppEntry, UiState, VpnInfo};

static UI: OnceLock<Mutex<UiState>> = OnceLock::new();
static GL: OnceLock<Mutex<Option<Renderer>>> = OnceLock::new();
static JVM: OnceLock<JavaVM> = OnceLock::new();
static CORE_CLS: OnceLock<GlobalRef> = OnceLock::new();

pub fn rasterize_system_glyph(ch: char, px: u16, bold: bool) -> Option<(i32, i32, f32, f32, f32, Vec<u8>)> {
    let vm = JVM.get()?;
    let cls_ref = CORE_CLS.get()?;
    let mut env = vm.attach_current_thread().ok()?;
    let metrics_arr = env.new_int_array(5).ok()?;
    let cls = <&JClass>::from(cls_ref.as_obj());
    let ret = env
        .call_static_method(
            cls,
            "rasterizeGlyph",
            "(IFZ[I)[B",
            &[
                JValue::Int(ch as i32),
                JValue::Float(px as f32),
                JValue::Bool(if bold { 1 } else { 0 }),
                JValue::Object(&metrics_arr),
            ],
        )
        .ok()?
        .l()
        .ok()?;
    let mut m = [0i32; 5];
    env.get_int_array_region(&metrics_arr, 0, &mut m).ok()?;
    let bytes = env.convert_byte_array(JByteArray::from(ret)).ok()?;
    Some((m[0], m[1], m[2] as f32, m[3] as f32, m[4] as f32 / 64.0, bytes))
}

fn jni_guard<T>(default: T, f: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or(default)
}

fn with_ui<R>(f: impl FnOnce(&mut UiState) -> R) -> Option<R> {
    let lock = UI.get()?;
    let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
    Some(f(&mut g))
}

fn jstr(env: &mut JNIEnv, s: JString) -> String {
    env.get_string(&s).map(|x| x.into()).unwrap_or_default()
}

fn out_str(env: &JNIEnv, s: &str) -> jstring {
    env.new_string(s)
        .map(|j| j.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

fn ok_json(v: Value) -> String {
    json!({ "ok": true, "data": v }).to_string()
}

fn err_json(msg: impl ToString) -> String {
    json!({ "ok": false, "error": msg.to_string() }).to_string()
}

#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeInit(
    mut env: JNIEnv,
    class: JClass,
    data_dir: JString,
) {
    jni_guard((), || {
        if let Ok(vm) = env.get_java_vm() {
            let _ = JVM.set(vm);
        }
        if let Ok(g) = env.new_global_ref(class) {
            let _ = CORE_CLS.set(g);
        }
        let dir = jstr(&mut env, data_dir);
        if !dir.is_empty() {
            std::env::set_var("BYPASS_CONFIG_DIR", &dir);
        }
        let _ = UI.get_or_init(|| {
            let store = AppStore::load(PathBuf::from(&dir));
            Mutex::new(UiState::new(store, &dir))
        });
        let _ = GL.get_or_init(|| Mutex::new(None));
    });
}

#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeGlCreated(
    _env: JNIEnv,
    _class: JClass,
) {
    jni_guard((), || {
        if let Some(lock) = GL.get() {
            let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(mut old) = g.take() {
                old.destroy();
            }
            *g = Some(Renderer::new());
        }
        with_ui(|u| {
            u.fruit.invalidate_gl();
            u.dirty = true;
        });
    });
}

#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeUploadIcon(
    env: JNIEnv,
    _class: JClass,
    id: jint,
    w: jint,
    h: jint,
    alpha: jni::objects::JByteArray,
) {
    jni_guard((), || {
        let Ok(bytes) = env.convert_byte_array(alpha) else { return };
        if let Some(lock) = GL.get() {
            let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(r) = g.as_mut() {
                r.upload_icon(id, w, h, &bytes);
            }
        }
    });
}

#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeUploadAppIcon(
    mut env: JNIEnv,
    _class: JClass,
    pkg: JString,
    w: jint,
    h: jint,
    rgba: jni::objects::JByteArray,
) {
    jni_guard((), || {
        let pkg_s: String = match env.get_string(&pkg) {
            Ok(s) => s.into(),
            Err(_) => return,
        };
        let Ok(bytes) = env.convert_byte_array(rgba) else { return };
        if let Some(lock) = GL.get() {
            let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(r) = g.as_mut() {
                r.upload_app_icon(&pkg_s, w, h, &bytes);
            }
        }
        with_ui(|u| u.dirty = true);
    });
}

#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeGlResize(
    _env: JNIEnv,
    _class: JClass,
    w: jint,
    h: jint,
    density: jfloat,
) {
    jni_guard((), || {
        if let Some(lock) = GL.get() {
            let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(r) = g.as_mut() {
                r.resize(w as f32, h as f32, density);
            }
        }
        with_ui(|u| u.dirty = true);
    });
}

#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeGlDraw(
    _env: JNIEnv,
    _class: JClass,
    dt: jfloat,
) -> jboolean {
    jni_guard(0, || {
        let Some(gl_lock) = GL.get() else { return 0 };
        let mut gl_g = gl_lock.lock().unwrap_or_else(|e| e.into_inner());
        let Some(r) = gl_g.as_mut() else { return 0 };
        let cont = with_ui(|u| {
            u.tick(dt, r.dp_w(), r.dp_h());
            u.render(r);
            u.dirty = false;
            u.needs_continuous()
        })
        .unwrap_or(false);
        if cont { 1 } else { 0 }
    })
}

#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeTouch(
    _env: JNIEnv,
    _class: JClass,
    action: jint,
    x_px: jfloat,
    y_px: jfloat,
) -> jboolean {
    jni_guard(0, || {
        let (scale, dw, dh) = GL
            .get()
            .and_then(|l| l.lock().ok())
            .and_then(|g| g.as_ref().map(|r| (r.scale, r.dp_w(), r.dp_h())))
            .unwrap_or((2.75, 392.0, 872.0));
        let dx = x_px / scale;
        let dy = y_px / scale;
        let cont = with_ui(|u| {
            u.handle_touch(action, dx, dy, dw, dh);
            u.needs_continuous() || u.dirty
        })
        .unwrap_or(false);
        if cont { 1 } else { 0 }
    })
}

#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeTakeAction(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    jni_guard(std::ptr::null_mut(), || {
        let s = with_ui(|u| u.actions.pop_front().map(|v| v.to_string()).unwrap_or_default())
            .unwrap_or_default();
        out_str(&env, &s)
    })
}

#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeOnBack(
    _env: JNIEnv,
    _class: JClass,
) -> jboolean {
    jni_guard(0, || {
        let handled = with_ui(|u| {
            if u.in_fruit {
                if !u.fruit.on_back() {
                    u.in_fruit = false;
                }
                u.dirty = true;
                return true;
            }
            if !u.active_inline_key.is_empty() {
                u.active_inline_key.clear();
                u.actions.push_back(json!({ "cmd": "close_inline_edit" }));
                u.dirty = true;
                return true;
            }
            if u.modal != ui::Modal::None {
                u.modal = ui::Modal::None;
                u.dirty = true;
                return true;
            }
            if u.page == ui::Page::Modules && u.on_mod_back() {
                return true;
            }
            if u.page != ui::Page::Home {
                u.page = ui::Page::Home;
                u.dirty = true;
                return true;
            }
            false
        })
        .unwrap_or(false);
        if handled { 1 } else { 0 }
    })
}

#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeSetVpnJson(
    mut env: JNIEnv,
    _class: JClass,
    json_s: JString,
) {
    jni_guard((), || {
        let raw = jstr(&mut env, json_s);
        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
            with_ui(|u| {
                u.vpn = VpnInfo {
                    running: v.get("running").and_then(|x| x.as_bool()).unwrap_or(false),
                    connecting: v.get("connecting").and_then(|x| x.as_bool()).unwrap_or(false),
                    label: v.get("label").and_then(|x| x.as_str()).unwrap_or("").into(),
                    endpoint: v.get("endpoint").and_then(|x| x.as_str()).unwrap_or("").into(),
                    error: v.get("error").and_then(|x| x.as_str()).unwrap_or("").into(),
                    tgws_link: v.get("tgws_link").and_then(|x| x.as_str()).unwrap_or("").into(),
                    dpi_preset: v.get("dpi_preset").and_then(|x| x.as_str()).unwrap_or("").into(),
                    ai_dns: v.get("ai_dns").and_then(|x| x.as_str()).unwrap_or("").into(),
                    tx_bytes: v.get("tx_bytes").and_then(|x| x.as_u64()).unwrap_or(0),
                    rx_bytes: v.get("rx_bytes").and_then(|x| x.as_u64()).unwrap_or(0),
                };
                u.dirty = true;
            });
        }
    });
}

#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeSetEvent(
    mut env: JNIEnv,
    _class: JClass,
    kind: JString,
    payload: JString,
) {
    jni_guard((), || {
    let k = jstr(&mut env, kind);
    let raw = jstr(&mut env, payload);
    let v: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
    with_ui(|u| {
        match k.as_str() {
            "toast" => {
                if let Some(m) = v.get("message").and_then(|x| x.as_str()) {
                    u.push_toast(m);
                }
            }
            "field" => {
                let key = v.get("key").and_then(|x| x.as_str()).unwrap_or("");
                let val = v.get("value").and_then(|x| x.as_str()).unwrap_or("");
                u.set_field(key, val.into());
            }
            "field_live" => {
                let key = v.get("key").and_then(|x| x.as_str()).unwrap_or("");
                let val = v.get("value").and_then(|x| x.as_str()).unwrap_or("");
                u.set_field_live(key, val.into());
            }
            "pings" => {
                if let Some(map) = v.as_object() {
                    let mut best = String::new();
                    let mut best_ms = i64::MAX;
                    for (name, ms_v) in map {
                        let ms = ms_v.as_i64().unwrap_or(-1);
                        u.pings.insert(name.clone(), ms);
                        if ms > 0 && ms < best_ms {
                            best_ms = ms;
                            best = name.clone();
                        }
                    }
                    if u.store.settings.awg_auto_select && !best.is_empty() {
                        u.store.settings.selected_profile = best;
                        let _ = u.store.save_settings();
                    }
                    u.push_toast("Пинг обновлён");
                }
            }
            "apps" => {
                u.apps_loading = false;
                if let Some(arr) = v.as_array() {
                    u.apps_cache = arr
                        .iter()
                        .filter_map(|o| {
                            Some(AppEntry {
                                pkg: o.get("pkg")?.as_str()?.into(),
                                label: o.get("label")?.as_str()?.into(),
                            })
                        })
                        .collect();
                }
            }
            "probe" => {
                if let Some(arr) = v.as_array() {
                    let lines: Vec<String> = arr
                        .iter()
                        .map(|x| {
                            let ok = if x.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) { "OK " } else { "ERR" };
                            let name = x
                                .get("id")
                                .or_else(|| x.get("name"))
                                .or_else(|| x.get("host"))
                                .or_else(|| x.get("url"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("?");
                            let ms = x.get("latency_ms").and_then(|v| v.as_i64()).unwrap_or(0);
                            format!("{ok}  {name}  ·  {ms} ms")
                        })
                        .collect();
                    u.probe_text = lines.join("\n");
                } else if let Some(m) = v.get("error").and_then(|x| x.as_str()) {
                    u.probe_text = m.into();
                }
            }
            "ai_best" => {
                let active = v.get("active").and_then(|x| x.as_str()).unwrap_or("—");
                let mut lines = vec![format!("Активный: {active}")];
                if let Some(arr) = v.get("results").and_then(|x| x.as_array()) {
                    for x in arr {
                        let ok = if x.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) { "OK " } else { "ERR" };
                        let id = x.get("id").and_then(|v| v.as_str()).unwrap_or("");
                        let sub = if x.get("substituted").and_then(|v| v.as_bool()).unwrap_or(false) { "подмена" } else { "прямо  " };
                        let ms = x.get("latency_ms").and_then(|v| v.as_i64()).unwrap_or(0);
                        lines.push(format!("{ok} {id:<10} {sub} {ms}ms"));
                    }
                }
                u.ai_out = lines.join("\n");
            }
            "ai_probe" => {
                let mut lines = Vec::new();
                if let Some(arr) = v.get("results").and_then(|x| x.as_array()) {
                    for x in arr {
                        let st = if x.get("region_blocked").and_then(|v| v.as_bool()).unwrap_or(false) {
                            "GEO"
                        } else if x.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
                            "OK "
                        } else {
                            "ERR"
                        };
                        let host = x.get("host").and_then(|v| v.as_str()).unwrap_or("");
                        let short: String = host.chars().take(22).collect();
                        let ms = x.get("latency_ms").and_then(|v| v.as_i64()).unwrap_or(0);
                        lines.push(format!("{st} {short:<22} {ms}ms"));
                    }
                }
                u.ai_out = lines.join("\n");
            }
            "dpi_auto" => {
                let running = v.get("running").and_then(|x| x.as_bool()).unwrap_or(false);
                let done = v.get("done").and_then(|x| x.as_u64()).unwrap_or(0);
                let total = v.get("total").and_then(|x| x.as_u64()).unwrap_or(0);
                let best_id = v.get("best_id").and_then(|x| x.as_str()).unwrap_or("");
                let best_name = v.get("best_name").and_then(|x| x.as_str()).unwrap_or("");
                let best_pct = v.get("best_pct").and_then(|x| x.as_u64()).unwrap_or(0);
                let log = v.get("log").and_then(|x| x.as_str()).unwrap_or("");
                u.dpi_auto_running = running;
                u.dpi_auto_best_id = best_id.into();
                u.dpi_auto_best_name = best_name.into();
                u.dpi_auto_best_pct = best_pct;
                let head = if running {
                    format!("Подбор: {done}/{total} · Лучшая: {best_pct}%")
                } else if !best_name.is_empty() {
                    format!("Готово ({done}/{total}) · Лучшая: {best_name} ({best_pct}%)")
                } else {
                    format!("Завершено ({done}/{total}) · рабочая стратегия не найдена")
                };
                u.dpi_auto_log = if log.is_empty() { head } else { format!("{head}\n{log}") };
            }
            "dpi_gen" => {
                let running = v.get("running").and_then(|x| x.as_bool()).unwrap_or(false);
                let done = v.get("done").and_then(|x| x.as_u64()).unwrap_or(0);
                let total = v.get("total").and_then(|x| x.as_u64()).unwrap_or(0);
                let best_pct = v.get("best_pct").and_then(|x| x.as_u64()).unwrap_or(0);
                let best_cmd = v.get("best_cmd").and_then(|x| x.as_str()).unwrap_or("");
                let log = v.get("log").and_then(|x| x.as_str()).unwrap_or("");
                u.dpi_gen_running = running;
                u.dpi_gen_best_cmd = best_cmd.into();
                u.dpi_gen_best_pct = best_pct;
                let head = if running {
                    format!("Проверено: {done}/{total} · Лучшая: {best_pct}%")
                } else if !best_cmd.is_empty() {
                    format!("Готово ({done}/{total}) · Лучшая: {best_pct}%")
                } else {
                    format!("Завершено ({done}/{total}) · ничего не подошло")
                };
                u.dpi_gen_log = if log.is_empty() { head } else { format!("{head}\n{log}") };
            }
            "dpi_presets" => {
                if let Some(arr) = v.as_array() {
                    u.dpi_presets = arr
                        .iter()
                        .filter_map(|o| {
                            let id = o.get("id")?.as_str()?.to_string();
                            let title = o.get("title").and_then(|x| x.as_str()).unwrap_or(&id).to_string();
                            let description = o.get("description").and_then(|x| x.as_str()).unwrap_or("").to_string();
                            let args = o.get("args").and_then(|x| x.as_str()).unwrap_or("").to_string();
                            Some(ui::BuiltinPreset { id, title, description, args })
                        })
                        .collect();
                    u.reconcile_dpi_strategy();
                }
            }
            "awg_trace" => {
                let ok = v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false);
                if ok {
                    let ip = v.get("ip").and_then(|x| x.as_str()).unwrap_or("?");
                    let loc = v.get("loc").and_then(|x| x.as_str()).unwrap_or("?");
                    let ms = v.get("latency_ms").and_then(|x| x.as_i64()).unwrap_or(0);
                    u.awg_out = format!("OK · IP: {ip} · Страна: {loc} · {ms} ms");
                } else {
                    let err = v.get("error").and_then(|x| x.as_str()).unwrap_or("Нет ответа (включи VPN)");
                    u.awg_out = format!("Ошибка: {err}");
                }
            }
            "speedtest" => {
                if let Some(mbps) = v.get("mbps").and_then(|x| x.as_f64()) {
                    u.speed_out = format!("Скорость AWG: {mbps:.1} Мбит/с");
                    u.push_toast(format!("{mbps:.1} Мбит/с"));
                } else if let Some(err) = v.get("error").and_then(|x| x.as_str()) {
                    u.speed_out = format!("Ошибка: {err}");
                }
            }
            "traffic" => {
                if let Some(t) = v.get("text").and_then(|x| x.as_str()) {
                    u.traffic_out = t.into();
                }
            }
            "warp" => {
                if let Some(n) = v.get("name").and_then(|x| x.as_str()) {
                    u.warp_msg = format!("Создан: {n}");
                    u.push_toast(format!("WARP создан: {n}"));
                } else if let Some(e) = v.get("error").and_then(|x| x.as_str()) {
                    u.warp_msg = e.into();
                    u.push_toast(e);
                }
            }
            "log" => {
                if let Some(arr) = v.as_array() {
                    let lines: Vec<String> = arr
                        .iter()
                        .map(|x| {
                            let t = x
                                .get("ts")
                                .or_else(|| x.get("time"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            let prefix = if t.is_empty() { String::new() } else { format!("{t} ") };
                            let proto = x.get("proto").and_then(|v| v.as_str()).unwrap_or("");
                            let domain = x
                                .get("domain")
                                .or_else(|| x.get("host"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            let dst = x.get("dst").and_then(|v| v.as_str()).unwrap_or("");
                            let target = if !domain.is_empty() { domain } else { dst };
                            let app = x.get("app").and_then(|v| v.as_str()).unwrap_or("");
                            let app_part = if app.is_empty() { String::new() } else { format!(" ({app})") };
                            let route = x.get("route").and_then(|v| v.as_str()).unwrap_or("");
                            let reason = x.get("reason").and_then(|v| v.as_str()).unwrap_or("");
                            format!("{prefix}[{proto:<3}] {target}{app_part} → {route} ({reason})")
                        })
                        .collect();
                    u.raw_log = lines.join("\n");
                }
            }
            "update" => {
                u.upd_avail = v.get("available").and_then(|x| x.as_bool()).unwrap_or(false);
                u.upd_latest = v.get("latest").and_then(|x| x.as_str()).unwrap_or("").into();
                u.upd_url = v.get("url").and_then(|x| x.as_str()).unwrap_or("").into();
                u.upd_asset_url = v.get("asset_url").and_then(|x| x.as_str()).unwrap_or("").into();
                u.upd_msg = if u.upd_avail {
                    format!("Доступен релиз v{}. Текущая: v{}.", u.upd_latest, state::APP_VERSION)
                } else if let Some(e) = v.get("error").and_then(|x| x.as_str()) {
                    e.into()
                } else {
                    format!("Актуальная версия (v{}).", if u.upd_latest.is_empty() { state::APP_VERSION } else { &u.upd_latest })
                };
            }
            _ => {}
        }
        u.dirty = true;
    });
    });
}

// Legacy/VPN service JNI helpers (kept compatible with RustVpnService.java)
#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeHandleCmd(
    mut env: JNIEnv,
    _class: JClass,
    cmd: JString,
    args_json: JString,
) -> jstring {
    jni_guard(std::ptr::null_mut(), || {
        let c = jstr(&mut env, cmd);
        let raw = jstr(&mut env, args_json);
        let args: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
        let resp = with_ui(|u| {
            let out = match c.as_str() {
                "list_profiles" => ok_json(json!({ "profiles": u.store.list_profiles() })),
                "select_profile" => {
                    let name = args.get("name").and_then(|x| x.as_str()).unwrap_or("");
                    u.store.settings.selected_profile = name.to_string();
                    let _ = u.store.save_settings();
                    u.dirty = true;
                    ok_json(json!({ "selected": name }))
                }
                "save_profile" => {
                    let name = args.get("name").and_then(|x| x.as_str()).unwrap_or("profile.conf");
                    let content = args.get("content").and_then(|x| x.as_str()).unwrap_or("");
                    match u.store.save_profile(name, content) {
                        Ok(saved) => {
                            u.dirty = true;
                            ok_json(json!({ "saved": saved }))
                        }
                        Err(e) => err_json(e),
                    }
                }
                "delete_profile" => {
                    let name = args.get("name").and_then(|x| x.as_str()).unwrap_or("");
                    let _ = u.store.delete_profile(name);
                    u.dirty = true;
                    ok_json(json!({ "deleted": name }))
                }
                "export_backup_json" => {
                    let profs: Vec<Value> = u
                        .store
                        .list_profiles()
                        .into_iter()
                        .filter_map(|p| {
                            let content = u.store.read_profile(&p.name).ok()?;
                            Some(json!({ "name": p.name, "content": content }))
                        })
                        .collect();
                    ok_json(json!({ "version": 1, "settings": u.store.settings, "profiles": profs }))
                }
                "import_backup_json" => {
                    let mut count = 0usize;
                    if let Some(s) = args.get("settings") {
                        if let Ok(parsed) = serde_json::from_value::<state::Settings>(s.clone()) {
                            u.store.settings = parsed;
                            let _ = u.store.save_settings();
                        }
                    }
                    if let Some(arr) = args.get("profiles").and_then(|x| x.as_array()) {
                        for p in arr {
                            let n = p.get("name").and_then(|x| x.as_str()).unwrap_or("");
                            let c = p.get("content").and_then(|x| x.as_str()).unwrap_or("");
                            if !n.is_empty() && u.store.save_profile(n, c).is_ok() {
                                count += 1;
                            }
                        }
                    }
                    u.dirty = true;
                    ok_json(json!({ "profiles": count }))
                }
                _ => err_json(format!("unknown cmd: {c}")),
            };
            out
        })
        .unwrap_or_else(|| err_json("not initialized"));
        out_str(&env, &resp)
    })
}

#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeGetSettingsJson(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    jni_guard(std::ptr::null_mut(), || {
        let s = with_ui(|u| serde_json::to_string(&u.store.settings).unwrap_or_else(|_| "{}".into()))
            .unwrap_or_else(|| "{}".into());
        out_str(&env, &s)
    })
}

#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeBuildPolicyJson(
    mut env: JNIEnv,
    _class: JClass,
    base_json: JString,
) -> jstring {
    jni_guard(std::ptr::null_mut(), || {
        let base = jstr(&mut env, base_json);
        let s = with_ui(|u| u.store.settings.build_policy_json(&base)).unwrap_or(base);
        out_str(&env, &s)
    })
}

#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeGetProfileConf(
    mut env: JNIEnv,
    _class: JClass,
    name: JString,
) -> jstring {
    jni_guard(std::ptr::null_mut(), || {
        let n = jstr(&mut env, name);
        let s = with_ui(|u| u.store.read_profile(&n).unwrap_or_default()).unwrap_or_default();
        out_str(&env, &s)
    })
}

#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeSaveProfile(
    mut env: JNIEnv,
    _class: JClass,
    name: JString,
    content: JString,
) -> jstring {
    jni_guard(std::ptr::null_mut(), || {
        let n = jstr(&mut env, name);
        let c = jstr(&mut env, content);
        let s = with_ui(|u| {
            u.dirty = true;
            u.store.save_profile(&n, &c).unwrap_or_default()
        })
        .unwrap_or_default();
        out_str(&env, &s)
    })
}
