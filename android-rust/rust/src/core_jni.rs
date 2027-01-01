//! JNI bindings exposing `bypass_core::engine` under `core.Core` (replacing gobind core.aar).

use crate::{jni_guard, jstr, JVM};
use bypass_core::engine;
use bypass_core::net::ProtectFn;
use bypass_core::netstack::AppResolverFn;
use jni::objects::{JClass, JObject, JString, JValue};
use jni::sys::{jboolean, jdouble, jlong, jstring, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;
use std::sync::Arc;

fn to_jstr(env: &mut JNIEnv, s: &str) -> jstring {
    env.new_string(s)
        .map(|js| js.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

fn throw_err(env: &mut JNIEnv, msg: &str) {
    let _ = env.throw_new("java/lang/RuntimeException", msg);
}

fn jni_guard_throw<'local, T>(
    mut env: JNIEnv<'local>,
    default: T,
    f: impl FnOnce(&mut JNIEnv<'local>) -> T,
) -> T {
    let mut fallback_env = unsafe { env.unsafe_clone() };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&mut env))) {
        Ok(v) => v,
        Err(_) => {
            if !fallback_env.exception_check().unwrap_or(true) {
                let _ = fallback_env.throw_new("java/lang/RuntimeException", "native panic in bypass_core");
            }
            default
        }
    }
}

fn make_protector(env: &mut JNIEnv, obj: JObject) -> Option<ProtectFn> {
    if obj.is_null() {
        return None;
    }
    let vm = env.get_java_vm().ok()?;
    if JVM.get().is_none() {
        if let Ok(vm2) = env.get_java_vm() {
            let _ = JVM.set(vm2);
        }
    }
    let gref = env.new_global_ref(obj).ok()?;
    Some(Arc::new(move |fd: i32| -> bool {
        let Ok(mut e) = vm.attach_current_thread_permanently() else {
            return false;
        };
        let out = e.with_local_frame(8, |e| -> jni::errors::Result<bool> {
            let res = e.call_method(gref.as_obj(), "protect", "(J)Z", &[JValue::Long(fd as jlong)])?;
            res.z()
        });
        match out {
            Ok(v) => v,
            Err(_) => {
                let _ = e.exception_clear();
                false
            }
        }
    }))
}

fn make_app_resolver(env: &mut JNIEnv, obj: JObject) -> Option<AppResolverFn> {
    if obj.is_null() {
        return None;
    }
    let vm = env.get_java_vm().ok()?;
    let gref = env.new_global_ref(obj).ok()?;
    Some(Arc::new(
        move |proto: i32, src_ip: &str, src_port: u16, dst_ip: &str, dst_port: u16| -> String {
            let Ok(mut e) = vm.attach_current_thread_permanently() else {
                return String::new();
            };
            let out = e.with_local_frame(16, |e| -> jni::errors::Result<String> {
                let js_src = e.new_string(src_ip)?;
                let js_dst = e.new_string(dst_ip)?;
                let res = e.call_method(
                    gref.as_obj(),
                    "resolveApp",
                    "(JLjava/lang/String;JLjava/lang/String;J)Ljava/lang/String;",
                    &[
                        JValue::Long(proto as jlong),
                        JValue::Object(&js_src),
                        JValue::Long(src_port as jlong),
                        JValue::Object(&js_dst),
                        JValue::Long(dst_port as jlong),
                    ],
                )?;
                let obj = res.l()?;
                if obj.is_null() {
                    return Ok(String::new());
                }
                let jstr = JString::from(obj);
                let s = e.get_string(&jstr)?;
                Ok(s.into())
            });
            match out {
                Ok(s) => s,
                Err(_) => {
                    let _ = e.exception_clear();
                    String::new()
                }
            }
        },
    ))
}

#[no_mangle]
pub extern "system" fn Java_core_Core_parseAwgConfigJSON(
    env: JNIEnv,
    _cls: JClass,
    name: JString,
    config_text: JString,
) -> jstring {
    jni_guard_throw(env, std::ptr::null_mut(), |env| {
        let n = jstr(env, name);
        let c = jstr(env, config_text);
        match engine::parse_awg_config_json(&n, &c) {
            Ok(s) => to_jstr(env, &s),
            Err(e) => {
                throw_err(env, &e);
                std::ptr::null_mut()
            }
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_resolveEndpoint(
    env: JNIEnv,
    _cls: JClass,
    endpoint: JString,
) -> jstring {
    jni_guard_throw(env, std::ptr::null_mut(), |env| {
        let ep = jstr(env, endpoint);
        match engine::resolve_ep(&ep) {
            Ok(s) => to_jstr(env, &s),
            Err(e) => {
                throw_err(env, &e);
                std::ptr::null_mut()
            }
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_startDoH(
    env: JNIEnv,
    _cls: JClass,
    listen: JString,
    endpoints_csv: JString,
    protector: JObject,
) -> jstring {
    jni_guard_throw(env, std::ptr::null_mut(), |env| {
        let l = jstr(env, listen);
        let eps = jstr(env, endpoints_csv);
        let p = make_protector(env, protector);
        match engine::start_doh(&l, &eps, p) {
            Ok(s) => to_jstr(env, &s),
            Err(e) => {
                throw_err(env, &e);
                std::ptr::null_mut()
            }
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_isDoHRunning(_env: JNIEnv, _cls: JClass) -> jboolean {
    jni_guard(JNI_FALSE, || if engine::is_doh_running() { JNI_TRUE } else { JNI_FALSE })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_startTGWS(
    env: JNIEnv,
    _cls: JClass,
    listen: JString,
    secret_hex: JString,
    cf_workers_csv: JString,
    protector: JObject,
) -> jstring {
    jni_guard_throw(env, std::ptr::null_mut(), |env| {
        let l = jstr(env, listen);
        let s = jstr(env, secret_hex);
        let w = jstr(env, cf_workers_csv);
        let p = make_protector(env, protector);
        match engine::start_tgws(&l, &s, &w, p) {
            Ok(link) => to_jstr(env, &link),
            Err(e) => {
                throw_err(env, &e);
                std::ptr::null_mut()
            }
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_startDPI(
    env: JNIEnv,
    _cls: JClass,
    listen: JString,
    preset_or_args: JString,
    socket_dir: JString,
    protector: JObject,
) {
    jni_guard_throw(env, (), |env| {
        let l = jstr(env, listen);
        let pa = jstr(env, preset_or_args);
        let sd = jstr(env, socket_dir);
        let p = make_protector(env, protector);
        if let Err(e) = engine::start_dpi(&l, &pa, &sd, p) {
            throw_err(env, &e);
        }
    });
}

#[no_mangle]
pub extern "system" fn Java_core_Core_isDPIRunning(_env: JNIEnv, _cls: JClass) -> jboolean {
    jni_guard(JNI_FALSE, || if engine::is_dpi_running() { JNI_TRUE } else { JNI_FALSE })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_dpiActivePreset(mut env: JNIEnv, _cls: JClass) -> jstring {
    jni_guard(std::ptr::null_mut(), || to_jstr(&mut env, &engine::dpi_active_preset()))
}

#[no_mangle]
pub extern "system" fn Java_core_Core_dpiPresetsJSON(mut env: JNIEnv, _cls: JClass) -> jstring {
    jni_guard(std::ptr::null_mut(), || to_jstr(&mut env, &engine::dpi_presets_json()))
}

#[no_mangle]
pub extern "system" fn Java_core_Core_dpiCandidateStrategiesJSON(
    mut env: JNIEnv,
    _cls: JClass,
    sni: JString,
) -> jstring {
    jni_guard(std::ptr::null_mut(), || {
        let s = jstr(&mut env, sni);
        to_jstr(&mut env, &engine::dpi_candidate_strategies_json(&s))
    })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_verifyDPIStrategyJSON(
    mut env: JNIEnv,
    _cls: JClass,
    preset_or_args: JString,
    service_id: JString,
    listen: JString,
    cache_dir: JString,
    protector: JObject,
) -> jstring {
    jni_guard(std::ptr::null_mut(), || {
        let pa = jstr(&mut env, preset_or_args);
        let sv = jstr(&mut env, service_id);
        let l = jstr(&mut env, listen);
        let cd = jstr(&mut env, cache_dir);
        let p = make_protector(&mut env, protector);
        to_jstr(&mut env, &engine::verify_dpi_strategy_json(&pa, &sv, &l, &cd, p))
    })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_dpiGenerateStrategiesJSON(
    mut env: JNIEnv,
    _cls: JClass,
    opts_json: JString,
) -> jstring {
    jni_guard(std::ptr::null_mut(), || {
        let o = jstr(&mut env, opts_json);
        to_jstr(&mut env, &engine::dpi_generate_strategies_json(&o))
    })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_verifyDPITargetsJSON(
    mut env: JNIEnv,
    _cls: JClass,
    preset_or_args: JString,
    targets_json: JString,
    listen: JString,
    cache_dir: JString,
    timeout_ms: jlong,
    protector: JObject,
) -> jstring {
    jni_guard(std::ptr::null_mut(), || {
        let pa = jstr(&mut env, preset_or_args);
        let tj = jstr(&mut env, targets_json);
        let l = jstr(&mut env, listen);
        let cd = jstr(&mut env, cache_dir);
        let p = make_protector(&mut env, protector);
        to_jstr(&mut env, &engine::verify_dpi_targets_json(&pa, &tj, &l, &cd, timeout_ms.max(0) as u64, p))
    })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_autoSelectDPIForServiceJSON(
    mut env: JNIEnv,
    _cls: JClass,
    service_id: JString,
    listen: JString,
    cache_dir: JString,
    protector: JObject,
) -> jstring {
    jni_guard(std::ptr::null_mut(), || {
        let sv = jstr(&mut env, service_id);
        let l = jstr(&mut env, listen);
        let cd = jstr(&mut env, cache_dir);
        let p = make_protector(&mut env, protector);
        to_jstr(&mut env, &engine::auto_select_dpi_for_service_json(&sv, &l, &cd, p))
    })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_autoSelectDPIJSON(
    env: JNIEnv,
    _cls: JClass,
    listen: JString,
    socket_dir: JString,
    timeout_ms: jlong,
    protector: JObject,
) -> jstring {
    jni_guard_throw(env, std::ptr::null_mut(), |env| {
        let l = jstr(env, listen);
        let sd = jstr(env, socket_dir);
        let p = make_protector(env, protector);
        match engine::auto_select_dpi_json(&l, &sd, timeout_ms, p) {
            Ok(s) => to_jstr(env, &s),
            Err(e) => {
                throw_err(env, &e);
                std::ptr::null_mut()
            }
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_getPolicyJSON(
    env: JNIEnv,
    _cls: JClass,
    mode: JString,
) -> jstring {
    jni_guard_throw(env, std::ptr::null_mut(), |env| {
        let m = jstr(env, mode);
        match engine::get_policy_json(&m) {
            Ok(s) => to_jstr(env, &s),
            Err(e) => {
                throw_err(env, &e);
                std::ptr::null_mut()
            }
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_setPolicyJSON(
    env: JNIEnv,
    _cls: JClass,
    policy_json: JString,
) {
    jni_guard_throw(env, (), |env| {
        let raw = jstr(env, policy_json);
        if let Err(e) = engine::set_policy_json(&raw) {
            throw_err(env, &e);
        }
    });
}

#[no_mangle]
pub extern "system" fn Java_core_Core_probeServicesJSON(
    mut env: JNIEnv,
    _cls: JClass,
    socks5: JString,
    timeout_ms: jlong,
    protector: JObject,
) -> jstring {
    jni_guard(std::ptr::null_mut(), || {
        let s = jstr(&mut env, socks5);
        let p = make_protector(&mut env, protector);
        to_jstr(&mut env, &engine::probe_services_json(&s, timeout_ms, p))
    })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_generateWarpConfigJSON(
    env: JNIEnv,
    _cls: JClass,
    profile_type: JString,
    dns_preset: JString,
    include_ipv6: jboolean,
    protector: JObject,
) -> jstring {
    jni_guard_throw(env, std::ptr::null_mut(), |env| {
        let pt = jstr(env, profile_type);
        let dp = jstr(env, dns_preset);
        let p = make_protector(env, protector);
        match engine::generate_warp_config_json(&pt, &dp, include_ipv6 != JNI_FALSE, p) {
            Ok(s) => to_jstr(env, &s),
            Err(e) => {
                throw_err(env, &e);
                std::ptr::null_mut()
            }
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_startAWGNetstack(
    env: JNIEnv,
    _cls: JClass,
    name: JString,
    config_text: JString,
    resolved_endpoint: JString,
    protector: JObject,
) {
    jni_guard_throw(env, (), |env| {
        let n = jstr(env, name);
        let c = jstr(env, config_text);
        let ep = jstr(env, resolved_endpoint);
        let p = make_protector(env, protector);
        if let Err(e) = engine::start_awg_netstack(&n, &c, &ep, p) {
            throw_err(env, &e);
        }
    });
}

#[no_mangle]
pub extern "system" fn Java_core_Core_startRouter(
    env: JNIEnv,
    _cls: JClass,
    tun_fd: jlong,
    mtu: jlong,
    upstream_dns: JString,
    protector: JObject,
    app_resolver: JObject,
) {
    jni_guard_throw(env, (), |env| {
        if tun_fd < 0 || tun_fd > i32::MAX as jlong {
            throw_err(env, &format!("invalid tun_fd: {tun_fd}"));
            return;
        }
        if mtu < 0 || mtu > i32::MAX as jlong {
            throw_err(env, &format!("invalid mtu: {mtu}"));
            return;
        }
        let dns = jstr(env, upstream_dns);
        let p = make_protector(env, protector);
        let r = make_app_resolver(env, app_resolver);
        if let Err(e) = engine::start_router(tun_fd as i32, mtu as i32, &dns, p, r) {
            throw_err(env, &e);
        }
    });
}

#[no_mangle]
pub extern "system" fn Java_core_Core_stop(_env: JNIEnv, _cls: JClass) {
    jni_guard((), engine::stop_all);
}

#[no_mangle]
pub extern "system" fn Java_core_Core_isRunning(_env: JNIEnv, _cls: JClass) -> jboolean {
    jni_guard(JNI_FALSE, || if engine::is_running() { JNI_TRUE } else { JNI_FALSE })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_isAWGRunning(_env: JNIEnv, _cls: JClass) -> jboolean {
    jni_guard(JNI_FALSE, || if engine::is_awg_running() { JNI_TRUE } else { JNI_FALSE })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_isRouterRunning(_env: JNIEnv, _cls: JClass) -> jboolean {
    jni_guard(JNI_FALSE, || if engine::is_router_running() { JNI_TRUE } else { JNI_FALSE })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_awgHandshakeAgeSec(_env: JNIEnv, _cls: JClass) -> jlong {
    jni_guard(-1, engine::awg_handshake_age_sec)
}

#[no_mangle]
pub extern "system" fn Java_core_Core_setAWGKeepalivePaused(_env: JNIEnv, _cls: JClass, paused: jboolean) {
    jni_guard((), || engine::set_awg_keepalive_paused(paused != JNI_FALSE));
}

#[no_mangle]
pub extern "system" fn Java_core_Core_checkAWGHealth(env: JNIEnv, _cls: JClass, timeout_ms: jlong) {
    jni_guard_throw(env, (), |env| {
        if let Err(e) = engine::check_awg_health(timeout_ms) {
            throw_err(env, &e);
        }
    });
}

#[no_mangle]
pub extern "system" fn Java_core_Core_probeAWGTraceJSON(mut env: JNIEnv, _cls: JClass, timeout_ms: jlong) -> jstring {
    jni_guard(std::ptr::null_mut(), || to_jstr(&mut env, &engine::probe_awg_trace_json(timeout_ms)))
}

#[no_mangle]
pub extern "system" fn Java_core_Core_speedTestAWG(
    env: JNIEnv,
    _cls: JClass,
    name: JString,
    config_text: JString,
    resolved_endpoint: JString,
    protector: JObject,
) -> jdouble {
    jni_guard_throw(env, 0.0, |env| {
        let n = jstr(env, name);
        let c = jstr(env, config_text);
        let ep = jstr(env, resolved_endpoint);
        let p = make_protector(env, protector);
        match engine::speed_test_awg(&n, &c, &ep, p) {
            Ok(mbps) => mbps,
            Err(e) => {
                throw_err(env, &e);
                0.0
            }
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_setAIConfig(
    mut env: JNIEnv,
    _cls: JClass,
    plain_first: jboolean,
    preferred: JString,
) {
    jni_guard((), || {
        let pref = jstr(&mut env, preferred);
        engine::set_ai_config(plain_first != JNI_FALSE, &pref);
    });
}

#[no_mangle]
pub extern "system" fn Java_core_Core_activeAIDNSProvider(mut env: JNIEnv, _cls: JClass) -> jstring {
    jni_guard(std::ptr::null_mut(), || to_jstr(&mut env, &engine::active_ai_dns_provider()))
}

#[no_mangle]
pub extern "system" fn Java_core_Core_clearAIDNSCache(_env: JNIEnv, _cls: JClass) {
    jni_guard((), engine::clear_ai_dns_cache);
}

#[no_mangle]
pub extern "system" fn Java_core_Core_selectBestAIDNSJSON(
    mut env: JNIEnv,
    _cls: JClass,
    test_domain: JString,
    protector: JObject,
) -> jstring {
    jni_guard(std::ptr::null_mut(), || {
        let td = jstr(&mut env, test_domain);
        let p = make_protector(&mut env, protector);
        to_jstr(&mut env, &engine::select_best_ai_dns_json(&td, p))
    })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_probeAIHostsJSON(
    mut env: JNIEnv,
    _cls: JClass,
    hosts_csv: JString,
    timeout_ms: jlong,
    protector: JObject,
) -> jstring {
    jni_guard(std::ptr::null_mut(), || {
        let hc = jstr(&mut env, hosts_csv);
        let p = make_protector(&mut env, protector);
        to_jstr(&mut env, &engine::probe_ai_hosts_json(&hc, timeout_ms, p))
    })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_setExternalSOCKS(
    mut env: JNIEnv,
    _cls: JClass,
    addr: JString,
    mode: JString,
) {
    jni_guard((), || {
        let a = jstr(&mut env, addr);
        let m = jstr(&mut env, mode);
        engine::set_external_socks(&a, &m);
    });
}

#[no_mangle]
pub extern "system" fn Java_core_Core_setFlowLogEnabled(_env: JNIEnv, _cls: JClass, enabled: jboolean) {
    jni_guard((), || engine::set_flow_log_enabled(enabled != JNI_FALSE));
}

#[no_mangle]
pub extern "system" fn Java_core_Core_getFlowLogJSON(mut env: JNIEnv, _cls: JClass) -> jstring {
    jni_guard(std::ptr::null_mut(), || to_jstr(&mut env, &engine::get_flow_log_json()))
}

#[no_mangle]
pub extern "system" fn Java_core_Core_clearFlowLog(_env: JNIEnv, _cls: JClass) {
    jni_guard((), engine::clear_flow_log);
}

#[no_mangle]
pub extern "system" fn Java_core_Core_trafficJSON(mut env: JNIEnv, _cls: JClass) -> jstring {
    jni_guard(std::ptr::null_mut(), || to_jstr(&mut env, &engine::traffic_json()))
}
