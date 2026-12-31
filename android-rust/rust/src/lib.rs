#[path = "../../../desktop/gui/src/puzzle.rs"]
mod puzzle;
mod state;

use jni::objects::{JClass, JString};
use jni::sys::jstring;
use jni::JNIEnv;
use serde_json::{json, Value};
use state::{AppStore, Settings, APP_VERSION};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

const HTML: &str = include_str!("../ui/index.html");

struct AppState {
    store: AppStore,
    save: puzzle::Save,
    board: puzzle::Board,
}

impl AppState {
    fn new(data_dir: PathBuf) -> Self {
        let store = AppStore::load(data_dir);
        let save = puzzle::load_save();
        let board = puzzle::Board::load(save.level);
        Self { store, save, board }
    }

    fn puzzle_snapshot(&self) -> Value {
        let total = self.board.size * self.board.size;
        let tiles: Vec<Value> = (0..total)
            .map(|i| json!({ "mask": self.board.tiles[i], "lit": self.board.lit[i] }))
            .collect();
        json!({
            "size": self.board.size,
            "level": self.save.level,
            "tokens": self.save.tokens,
            "solved": self.board.solved,
            "tiles": tiles,
        })
    }

    fn full_snapshot(&self) -> Value {
        json!({
            "version": APP_VERSION,
            "settings": self.store.settings,
            "profiles": self.store.list_profiles(),
        })
    }
}

static STATE: OnceLock<Mutex<AppState>> = OnceLock::new();

fn with_state<R>(f: impl FnOnce(&mut AppState) -> R) -> Result<R, String> {
    let lock = STATE
        .get()
        .ok_or_else(|| "Rust state not initialized".to_string())?;
    let mut guard = lock.lock().map_err(|_| "State mutex poisoned".to_string())?;
    Ok(f(&mut guard))
}

fn ok(v: Value) -> String {
    json!({ "ok": true, "data": v }).to_string()
}

fn err(msg: impl ToString) -> String {
    json!({ "ok": false, "error": msg.to_string() }).to_string()
}

fn dispatch(cmd: &str, args: &Value) -> String {
    let res = with_state(|st| match cmd {
        "boot" | "get_state" => ok(st.full_snapshot()),
        "save_settings" => {
            if let Some(s) = args.get("settings") {
                match serde_json::from_value::<Settings>(s.clone()) {
                    Ok(parsed) => {
                        st.store.settings = parsed;
                        match st.store.save_settings() {
                            Ok(()) => ok(st.full_snapshot()),
                            Err(e) => err(e),
                        }
                    }
                    Err(e) => err(format!("Invalid settings: {e}")),
                }
            } else {
                err("Missing settings")
            }
        }
        "list_profiles" => ok(json!({ "profiles": st.store.list_profiles() })),
        "read_profile" => {
            let name = args.get("name").and_then(|x| x.as_str()).unwrap_or("");
            match st.store.read_profile(name) {
                Ok(content) => ok(json!({ "name": name, "content": content })),
                Err(e) => err(e),
            }
        }
        "save_profile" => {
            let name = args.get("name").and_then(|x| x.as_str()).unwrap_or("profile.conf");
            let content = args.get("content").and_then(|x| x.as_str()).unwrap_or("");
            match st.store.save_profile(name, content) {
                Ok(saved) => {
                    let mut snap = st.full_snapshot();
                    snap["saved"] = json!(saved);
                    ok(snap)
                }
                Err(e) => err(e),
            }
        }
        "delete_profile" => {
            let name = args.get("name").and_then(|x| x.as_str()).unwrap_or("");
            match st.store.delete_profile(name) {
                Ok(()) => ok(st.full_snapshot()),
                Err(e) => err(e),
            }
        }
        "select_profile" => {
            let name = args.get("name").and_then(|x| x.as_str()).unwrap_or("");
            st.store.settings.selected_profile = name.to_string();
            let _ = st.store.save_settings();
            ok(st.full_snapshot())
        }
        "puzzle_load" => ok(st.puzzle_snapshot()),
        "puzzle_tap" => {
            let idx = args.get("index").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
            if st.board.tap(idx) && !st.board.awarded {
                st.board.awarded = true;
                st.save.tokens += 1;
                puzzle::store_save(&st.save);
            }
            ok(st.puzzle_snapshot())
        }
        "puzzle_next" => {
            st.save.level += 1;
            puzzle::store_save(&st.save);
            st.board = puzzle::Board::load(st.save.level);
            ok(st.puzzle_snapshot())
        }
        "puzzle_reset" => {
            st.board = puzzle::Board::load(st.save.level);
            ok(st.puzzle_snapshot())
        }
        _ => err(format!("Unknown Rust cmd: {cmd}")),
    });
    match res {
        Ok(s) => s,
        Err(e) => err(e),
    }
}

fn jstr(env: &mut JNIEnv, s: JString) -> String {
    env.get_string(&s).map(|x| x.into()).unwrap_or_default()
}

fn out_str(env: &JNIEnv, s: &str) -> jstring {
    env.new_string(s)
        .map(|j| j.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeInit(
    mut env: JNIEnv,
    _class: JClass,
    data_dir: JString,
) {
    let dir = jstr(&mut env, data_dir);
    if !dir.is_empty() {
        std::env::set_var("BYPASS_CONFIG_DIR", &dir);
    }
    let _ = STATE.get_or_init(|| Mutex::new(AppState::new(PathBuf::from(dir))));
}

#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeGetHtml(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    out_str(&env, HTML)
}

#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeHandleCmd(
    mut env: JNIEnv,
    _class: JClass,
    cmd: JString,
    args_json: JString,
) -> jstring {
    let c = jstr(&mut env, cmd);
    let raw = jstr(&mut env, args_json);
    let args: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
    let resp = dispatch(&c, &args);
    out_str(&env, &resp)
}

#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeGetSettingsJson(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    let s = with_state(|st| serde_json::to_string(&st.store.settings).unwrap_or_else(|_| "{}".into()))
        .unwrap_or_else(|_| "{}".into());
    out_str(&env, &s)
}

#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeBuildPolicyJson(
    mut env: JNIEnv,
    _class: JClass,
    base_json: JString,
) -> jstring {
    let base = jstr(&mut env, base_json);
    let s = with_state(|st| st.store.settings.build_policy_json(&base)).unwrap_or(base);
    out_str(&env, &s)
}

#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeGetProfileConf(
    mut env: JNIEnv,
    _class: JClass,
    name: JString,
) -> jstring {
    let n = jstr(&mut env, name);
    let s = with_state(|st| st.store.read_profile(&n).unwrap_or_default()).unwrap_or_default();
    out_str(&env, &s)
}

#[no_mangle]
pub extern "system" fn Java_dev_bypasstunnel_rust_RustCore_nativeSaveProfile(
    mut env: JNIEnv,
    _class: JClass,
    name: JString,
    content: JString,
) -> jstring {
    let n = jstr(&mut env, name);
    let c = jstr(&mut env, content);
    let s = with_state(|st| st.store.save_profile(&n, &c).unwrap_or_default()).unwrap_or_default();
    out_str(&env, &s)
}
