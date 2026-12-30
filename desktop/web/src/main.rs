#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[path = "../../gui/src/daemon.rs"]
mod daemon;
#[path = "../../gui/src/game.rs"]
mod game;
#[path = "../../gui/src/ipc.rs"]
mod ipc;
#[path = "../../gui/src/puzzle.rs"]
mod puzzle;
#[path = "../../gui/src/system.rs"]
mod system;
mod tray;
#[path = "../../gui/src/updater.rs"]
mod updater;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::WindowBuilder;
use wry::WebViewBuilder;

#[cfg(target_os = "linux")]
use tao::platform::unix::WindowExtUnix;
#[cfg(target_os = "linux")]
use wry::WebViewBuilderExtUnix;

const HTML: &str = include_str!("../ui/index.html");

#[derive(Debug, Clone)]
pub enum UiEvent {
    JsReply { id: u64, payload: String },
    Push { kind: &'static str, payload: String },
    ShowWindow,
    TrayToggle,
    Quit,
}

#[derive(Deserialize)]
struct BridgeReq {
    id: u64,
    cmd: String,
    #[serde(default)]
    args: Value,
}

#[derive(Serialize)]
struct BridgeRes {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

fn ok_json(v: Value) -> String {
    serde_json::to_string(&BridgeRes { ok: true, data: Some(v), error: None }).unwrap_or_default()
}

fn err_json(e: impl ToString) -> String {
    serde_json::to_string(&BridgeRes { ok: false, data: None, error: Some(e.to_string()) }).unwrap_or_default()
}

struct PuzzleState {
    save: puzzle::Save,
    board: puzzle::Board,
}

impl PuzzleState {
    fn new() -> Self {
        let save = puzzle::load_save();
        let board = puzzle::Board::load(save.level);
        Self { save, board }
    }

    fn snapshot(&self) -> Value {
        let total = self.board.size * self.board.size;
        let tiles: Vec<Value> = (0..total)
            .map(|i| {
                json!({
                    "mask": self.board.tiles[i],
                    "lit": self.board.lit[i],
                    "is_source": i == 0,
                    "is_sink": i + 1 == total,
                })
            })
            .collect();
        json!({
            "size": self.board.size,
            "level": self.save.level,
            "tokens": self.save.tokens,
            "solved": self.board.solved,
            "tiles": tiles,
        })
    }

    fn tap(&mut self, idx: usize) {
        if self.board.tap(idx) && !self.board.awarded {
            self.board.awarded = true;
            self.save.tokens += 1;
            puzzle::store_save(&self.save);
        }
    }

    fn next(&mut self) {
        self.save.level += 1;
        puzzle::store_save(&self.save);
        self.board = puzzle::Board::load(self.save.level);
    }

    fn reset(&mut self) {
        self.board = puzzle::Board::load(self.save.level);
    }
}

fn handle_cmd(cmd: &str, args: &Value, puz: &Arc<Mutex<PuzzleState>>, proxy: &EventLoopProxy<UiEvent>) -> String {
    match cmd {
        "boot" => {
            #[cfg(target_os = "linux")]
            let status = {
                let live = ipc::call(ipc::Request { cmd: "status".into(), ..Default::default() });
                match live {
                    Ok(r) if r.status.elevated => Ok(r),
                    _ => {
                        if daemon::service_installed() && daemon::wait_existing(Duration::from_millis(1500)) {
                            ipc::call(ipc::Request { cmd: "status".into(), ..Default::default() })
                        } else {
                            let _ = daemon::restart_elevated();
                            let _ = daemon::ensure_running();
                            ipc::call(ipc::Request { cmd: "status".into(), ..Default::default() })
                        }
                    }
                }
            };
            #[cfg(not(target_os = "linux"))]
            let status = daemon::ensure_running()
                .and_then(|_| ipc::call(ipc::Request { cmd: "status".into(), ..Default::default() }));

            match status {
                Ok(r) => {
                    tray::update(r.status.running, r.status.elevated, &format!("v{}", r.status.version));
                    let presets = ipc::call(ipc::Request { cmd: "dpi_presets".into(), ..Default::default() })
                        .ok()
                        .and_then(|p| p.data);
                    let proxy_upd = proxy.clone();
                    thread::spawn(move || {
                        if let Ok(upd) = ipc::call(ipc::Request { cmd: "check_update".into(), ..Default::default() }) {
                            if upd.ok {
                                if let Some(d) = upd.data {
                                    if let Some(sha) = d.get("asset_sha256").and_then(|x| x.as_str()) {
                                        updater::set_expected(sha);
                                    }
                                    let _ = proxy_upd.send_event(UiEvent::Push {
                                        kind: "update",
                                        payload: d.to_string(),
                                    });
                                }
                            }
                        }
                    });
                    ok_json(json!({ "response": r, "presets": presets }))
                }
                Err(e) => err_json(e),
            }
        }
        "ipc" => {
            let Ok(req) = serde_json::from_value::<ipc::Request>(args.clone()) else {
                return err_json("bad ipc request");
            };
            match ipc::call(req) {
                Ok(r) => {
                    tray::update(r.status.running, r.status.elevated, &format!("v{}", r.status.version));
                    if let Some(d) = r.data.as_ref() {
                        if let Some(sha) = d.get("asset_sha256").and_then(|x| x.as_str()) {
                            updater::set_expected(sha);
                        }
                    }
                    ok_json(serde_json::to_value(r).unwrap_or(Value::Null))
                }
                Err(e) => err_json(e),
            }
        }
        "elevate" => match daemon::restart_elevated() {
            Ok(()) => match ipc::call(ipc::Request { cmd: "status".into(), ..Default::default() }) {
                Ok(r) => {
                    tray::update(r.status.running, r.status.elevated, &format!("v{}", r.status.version));
                    ok_json(serde_json::to_value(r).unwrap_or(Value::Null))
                }
                Err(e) => err_json(e),
            },
            Err(e) => err_json(e),
        },
        "apply_update" => {
            let url = args.get("url").and_then(|x| x.as_str()).unwrap_or("");
            match updater::download_and_apply(url) {
                Ok(()) => {
                    let _ = proxy.send_event(UiEvent::Quit);
                    ok_json(json!({ "restarting": true }))
                }
                Err(e) => err_json(e),
            }
        }
        "pick_open" => {
            let title = args.get("title").and_then(|x| x.as_str()).unwrap_or("Выбрать файл");
            let filter = args.get("filter").and_then(|x| x.as_str()).unwrap_or("*");
            ok_json(json!({ "path": system::pick_open_file(title, filter) }))
        }
        "pick_save" => {
            let title = args.get("title").and_then(|x| x.as_str()).unwrap_or("Сохранить файл");
            let name = args.get("name").and_then(|x| x.as_str()).unwrap_or("file");
            ok_json(json!({ "path": system::pick_save_file(title, name) }))
        }
        "read_text_file" => {
            let path = args.get("path").and_then(|x| x.as_str()).unwrap_or("");
            match std::fs::read_to_string(path) {
                Ok(text) => ok_json(json!({ "text": text })),
                Err(e) => err_json(e),
            }
        }
        "write_text_file" => {
            let path = args.get("path").and_then(|x| x.as_str()).unwrap_or("");
            let text = args.get("text").and_then(|x| x.as_str()).unwrap_or("");
            match std::fs::write(path, text) {
                Ok(()) => ok_json(json!({ "saved": true })),
                Err(e) => err_json(e),
            }
        }
        "copy" => {
            let text = args.get("text").and_then(|x| x.as_str()).unwrap_or("");
            match system::copy_to_clipboard(text) {
                Ok(()) => ok_json(json!({ "copied": true })),
                Err(e) => err_json(e),
            }
        }
        "open_url" => {
            if let Some(url) = args.get("url").and_then(|x| x.as_str()) {
                system::open_url(url);
            }
            ok_json(json!({ "opened": true }))
        }
        "open_game" => match game::launch_fruit_ninja() {
            Ok(msg) => ok_json(json!({ "message": msg })),
            Err(e) => err_json(e),
        },
        "puzzle_load" => {
            let g = puz.lock().unwrap();
            ok_json(g.snapshot())
        }
        "puzzle_tap" => {
            let idx = args.get("index").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
            let mut g = puz.lock().unwrap();
            g.tap(idx);
            ok_json(g.snapshot())
        }
        "puzzle_next" => {
            let mut g = puz.lock().unwrap();
            g.next();
            ok_json(g.snapshot())
        }
        "puzzle_reset" => {
            let mut g = puz.lock().unwrap();
            g.reset();
            ok_json(g.snapshot())
        }
        _ => err_json(format!("unknown cmd: {cmd}")),
    }
}

fn main() {
    updater::cleanup_old_binary();

    let event_loop = EventLoopBuilder::<UiEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let has_tray = tray::init(proxy.clone());

    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut win_builder = WindowBuilder::new()
        .with_title("Bypass Tunnel")
        .with_inner_size(tao::dpi::LogicalSize::new(1080.0, 720.0))
        .with_min_inner_size(tao::dpi::LogicalSize::new(820.0, 560.0));

    #[cfg(target_os = "linux")]
    {
        // GTK3 on Wayland always draws a CSD HeaderBar when decorated=true;
        // tiling WMs (Hyprland/Sway/i3/Niri) manage windows without it.
        let is_tiling = ["HYPRLAND_INSTANCE_SIGNATURE", "SWAYSOCK", "I3SOCK", "NIRI_SOCKET"]
            .iter()
            .any(|k| std::env::var_os(k).is_some());
        if is_tiling {
            win_builder = win_builder.with_decorations(false);
        }
    }

    let window = win_builder.build(&event_loop).expect("create window");

    let puz = Arc::new(Mutex::new(PuzzleState::new()));
    let ipc_proxy = proxy.clone();
    let ipc_puz = puz.clone();

    let builder = WebViewBuilder::new()
        .with_html(HTML)
        .with_background_color((18, 18, 18, 255))
        .with_ipc_handler(move |msg| {
            let Ok(req) = serde_json::from_str::<BridgeReq>(msg.body()) else {
                return;
            };
            let px = ipc_proxy.clone();
            let pz = ipc_puz.clone();
            thread::spawn(move || {
                let payload = handle_cmd(&req.cmd, &req.args, &pz, &px);
                let _ = px.send_event(UiEvent::JsReply { id: req.id, payload });
            });
        });

    #[cfg(target_os = "linux")]
    let webview = {
        let vbox = window.default_vbox().expect("gtk vbox");
        builder.build_gtk(vbox).expect("build webkitgtk webview")
    };
    #[cfg(not(target_os = "linux"))]
    let webview = builder.build(&window).expect("build webview");

    // Periodic status refresh while window exists.
    {
        let p = proxy.clone();
        thread::spawn(move || loop {
            thread::sleep(Duration::from_secs(4));
            if let Ok(r) = ipc::call(ipc::Request { cmd: "status".into(), ..Default::default() }) {
                tray::update(r.status.running, r.status.elevated, &format!("v{}", r.status.version));
                if let Ok(s) = serde_json::to_string(&r) {
                    let _ = p.send_event(UiEvent::Push { kind: "status", payload: s });
                }
            }
        });
    }

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(UiEvent::JsReply { id, payload }) => {
                let js = format!("window.__reply({id},{payload});");
                let _ = webview.evaluate_script(&js);
            }
            Event::UserEvent(UiEvent::Push { kind, payload }) => {
                let js = format!("window.__push({kind:?},{payload});");
                let _ = webview.evaluate_script(&js);
            }
            Event::UserEvent(UiEvent::ShowWindow) => {
                window.set_visible(true);
                window.set_focus();
            }
            Event::UserEvent(UiEvent::TrayToggle) => {
                let p = proxy.clone();
                thread::spawn(move || {
                    if let Ok(st) = ipc::call(ipc::Request { cmd: "status".into(), ..Default::default() }) {
                        let cmd = if st.status.running { "down" } else { "up" };
                        if let Ok(r) = ipc::call(ipc::Request { cmd: cmd.into(), ..Default::default() }) {
                            tray::update(r.status.running, r.status.elevated, &format!("v{}", r.status.version));
                            if let Ok(s) = serde_json::to_string(&r) {
                                let _ = p.send_event(UiEvent::Push { kind: "status", payload: s });
                            }
                        }
                    }
                });
            }
            Event::UserEvent(UiEvent::Quit) => {
                daemon::shutdown_if_owned();
                *control_flow = ControlFlow::Exit;
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                if has_tray {
                    window.set_visible(false);
                } else {
                    daemon::shutdown_if_owned();
                    *control_flow = ControlFlow::Exit;
                }
            }
            _ => {}
        }
    });
}
