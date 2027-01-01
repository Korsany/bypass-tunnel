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

fn make_protector(env: &mut JNIEnv, obj: JObject) -> Option<ProtectFn> {
    if obj.is_null() {
        return None;
    }
    let vm = env.get_java_vm().ok()?;
    let _ = JVM.set(env.get_java_vm().ok()?);
    let gref = env.new_global_ref(obj).ok()?;
    Some(Arc::new(move |fd: i32| -> bool {
        let Ok(mut e) = vm.attach_current_thread() else {
            return false;
        };
        let res = e.call_method(gref.as_obj(), "protect", "(J)Z", &[JValue::Long(fd as jlong)]);
        match res {
            Ok(v) => v.z().unwrap_or(false),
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
            let Ok(mut e) = vm.attach_current_thread() else {
                return String::new();
            };
            let Ok(js_src) = e.new_string(src_ip) else {
                return String::new();
            };
            let Ok(js_dst) = e.new_string(dst_ip) else {
                return String::new();
            };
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
            );
            match res.and_then(|v| v.l()) {
                Ok(o) if !o.is_null() => e
                    .get_string(&JString::from(o))
                    .map(|s| s.into())
                    .unwrap_or_default(),
                _ => {
                    let _ = e.exception_clear();
                    String::new()
                }
            }
        },
    ))
}

#[no_mangle]
pub extern "system" fn Java_core_Core_parseAwgConfigJSON(
    mut env: JNIEnv,
    _cls: JClass,
    name: JString,
    config_text: JString,
) -> jstring {
    jni_guard(std::ptr::null_mut(), || {
        let n = jstr(&mut env, name);
        let c = jstr(&mut env, config_text);
        match engine::parse_awg_config_json(&n, &c) {
            Ok(s) => to_jstr(&mut env, &s),
            Err(e) => {
                throw_err(&mut env, &e);
                std::ptr::null_mut()
            }
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_resolveEndpoint(
    mut env: JNIEnv,
    _cls: JClass,
    endpoint: JString,
) -> jstring {
    jni_guard(std::ptr::null_mut(), || {
        let ep = jstr(&mut env, endpoint);
        match engine::resolve_ep(&ep) {
            Ok(s) => to_jstr(&mut env, &s),
            Err(e) => {
                throw_err(&mut env, &e);
                std::ptr::null_mut()
            }
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_startDoH(
    mut env: JNIEnv,
    _cls: JClass,
    listen: JString,
    endpoints_csv: JString,
    protector: JObject,
) -> jstring {
    jni_guard(std::ptr::null_mut(), || {
        let l = jstr(&mut env, listen);
        let eps = jstr(&mut env, endpoints_csv);
        let p = make_protector(&mut env, protector);
        match engine::start_doh(&l, &eps, p) {
            Ok(s) => to_jstr(&mut env, &s),
            Err(e) => {
                throw_err(&mut env, &e);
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
    mut env: JNIEnv,
    _cls: JClass,
    listen: JString,
    secret_hex: JString,
    cf_workers_csv: JString,
    protector: JObject,
) -> jstring {
    jni_guard(std::ptr::null_mut(), || {
        let l = jstr(&mut env, listen);
        let s = jstr(&mut env, secret_hex);
        let w = jstr(&mut env, cf_workers_csv);
        let p = make_protector(&mut env, protector);
        match engine::start_tgws(&l, &s, &w, p) {
            Ok(link) => to_jstr(&mut env, &link),
            Err(e) => {
                throw_err(&mut env, &e);
                std::ptr::null_mut()
            }
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_startDPI(
    mut env: JNIEnv,
    _cls: JClass,
    listen: JString,
    preset_or_args: JString,
    socket_dir: JString,
    protector: JObject,
) {
    jni_guard((), || {
        let l = jstr(&mut env, listen);
        let pa = jstr(&mut env, preset_or_args);
        let sd = jstr(&mut env, socket_dir);
        let p = make_protector(&mut env, protector);
        if let Err(e) = engine::start_dpi(&l, &pa, &sd, p) {
            throw_err(&mut env, &e);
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
    mut env: JNIEnv,
    _cls: JClass,
    listen: JString,
    socket_dir: JString,
    timeout_ms: jlong,
    protector: JObject,
) -> jstring {
    jni_guard(std::ptr::null_mut(), || {
        let l = jstr(&mut env, listen);
        let sd = jstr(&mut env, socket_dir);
        let p = make_protector(&mut env, protector);
        match engine::auto_select_dpi_json(&l, &sd, timeout_ms, p) {
            Ok(s) => to_jstr(&mut env, &s),
            Err(e) => {
                throw_err(&mut env, &e);
                std::ptr::null_mut()
            }
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_getPolicyJSON(
    mut env: JNIEnv,
    _cls: JClass,
    mode: JString,
) -> jstring {
    jni_guard(std::ptr::null_mut(), || {
        let m = jstr(&mut env, mode);
        match engine::get_policy_json(&m) {
            Ok(s) => to_jstr(&mut env, &s),
            Err(e) => {
                throw_err(&mut env, &e);
                std::ptr::null_mut()
            }
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_setPolicyJSON(
    mut env: JNIEnv,
    _cls: JClass,
    policy_json: JString,
) {
    jni_guard((), || {
        let raw = jstr(&mut env, policy_json);
        if let Err(e) = engine::set_policy_json(&raw) {
            throw_err(&mut env, &e);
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
    mut env: JNIEnv,
    _cls: JClass,
    profile_type: JString,
    dns_preset: JString,
    include_ipv6: jboolean,
    protector: JObject,
) -> jstring {
    jni_guard(std::ptr::null_mut(), || {
        let pt = jstr(&mut env, profile_type);
        let dp = jstr(&mut env, dns_preset);
        let p = make_protector(&mut env, protector);
        match engine::generate_warp_config_json(&pt, &dp, include_ipv6 != JNI_FALSE, p) {
            Ok(s) => to_jstr(&mut env, &s),
            Err(e) => {
                throw_err(&mut env, &e);
                std::ptr::null_mut()
            }
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_core_Core_startAWGNetstack(
    mut env: JNIEnv,
    _cls: JClass,
    name: JString,
    config_text: JString,
    resolved_endpoint: JString,
    protector: JObject,
) {
    jni_guard((), || {
        let n = jstr(&mut env, name);
        let c = jstr(&mut env, config_text);
        let ep = jstr(&mut env, resolved_endpoint);
        let p = make_protector(&mut env, protector);
        if let Err(e) = engine::start_awg_netstack(&n, &c, &ep, p) {
            throw_err(&mut env, &e);
        }
    });
}

#[no_mangle]
pub extern "system" fn Java_core_Core_startRouter(
    mut env: JNIEnv,
    _cls: JClass,
    tun_fd: jlong,
    mtu: jlong,
    upstream_dns: JString,
    protector: JObject,
    app_resolver: JObject,
) {
    jni_guard((), || {
        let dns = jstr(&mut env, upstream_dns);
        let p = make_protector(&mut env, protector);
        let r = make_app_resolver(&mut env, app_resolver);
        if let Err(e) = engine::start_router(tun_fd as i32, mtu as i32, &dns, p, r) {
            throw_err(&mut env, &e);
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
pub extern "system" fn Java_core_Core_checkAWGHealth(mut env: JNIEnv, _cls: JClass, timeout_ms: jlong) {
    jni_guard((), || {
        if let Err(e) = engine::check_awg_health(timeout_ms) {
            throw_err(&mut env, &e);
        }
    });
}

#[no_mangle]
pub extern "system" fn Java_core_Core_probeAWGTraceJSON(mut env: JNIEnv, _cls: JClass, timeout_ms: jlong) -> jstring {
    jni_guard(std::ptr::null_mut(), || to_jstr(&mut env, &engine::probe_awg_trace_json(timeout_ms)))
}

#[no_mangle]
pub extern "system" fn Java_core_Core_speedTestAWG(
    mut env: JNIEnv,
    _cls: JClass,
    name: JString,
    config_text: JString,
    resolved_endpoint: JString,
    protector: JObject,
) -> jdouble {
    jni_guard(0.0, || {
        let n = jstr(&mut env, name);
        let c = jstr(&mut env, config_text);
        let ep = jstr(&mut env, resolved_endpoint);
        let p = make_protector(&mut env, protector);
        match engine::speed_test_awg(&n, &c, &ep, p) {
            Ok(mbps) => mbps,
            Err(e) => {
                throw_err(&mut env, &e);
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
