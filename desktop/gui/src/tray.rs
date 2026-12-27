//! System tray icon (StatusNotifierItem on Linux/Waybar/Hyprland; no-op stub on other OSes).
use slint::Weak;

use crate::App;

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use ksni::blocking::{Handle, TrayMethods};
    use slint::ComponentHandle;
    use std::sync::{Arc, Mutex, OnceLock};

    struct BypassTray {
        running: bool,
        elevated: bool,
        detail: String,
        window_visible: Arc<Mutex<bool>>,
        weak: Weak<App>,
    }

    fn make_icon(active: bool) -> ksni::Icon {
        const SIZE: i32 = 24;
        let mut data = Vec::with_capacity((SIZE * SIZE * 4) as usize);
        let cx = 11.5_f32;
        let cy = 11.5_f32;
        for y in 0..SIZE {
            for x in 0..SIZE {
                let dx = x as f32 - cx;
                let dy = y as f32 - cy;
                let d = (dx * dx + dy * dy).sqrt();
                let (a, r, g, b) = if d <= 6.2 {
                    if active {
                        (255, 0x4a, 0xde, 0x80) // green dot when connected
                    } else {
                        (255, 0x8e, 0x8e, 0x93) // matte gray when idle
                    }
                } else if d <= 10.5 {
                    (255, 0x1e, 0x1e, 0x1e) // dark badge ring
                } else if d <= 11.4 {
                    (200, if active { 0x2e } else { 0x4a }, if active { 0x7d } else { 0x4a }, if active { 0x32 } else { 0x4a })
                } else {
                    (0, 0, 0, 0)
                };
                data.extend_from_slice(&[a, r, g, b]);
            }
        }
        ksni::Icon { width: SIZE, height: SIZE, data }
    }

    impl BypassTray {
        fn toggle_window(&self) {
            let weak = self.weak.clone();
            let vis = Arc::clone(&self.window_visible);
            let _ = weak.upgrade_in_event_loop(move |app| {
                let currently_visible = vis.lock().map(|v| *v).unwrap_or(true);
                if currently_visible {
                    let _ = app.hide();
                    if let Ok(mut v) = vis.lock() {
                        *v = false;
                    }
                } else {
                    let _ = app.show();
                    if let Ok(mut v) = vis.lock() {
                        *v = true;
                    }
                }
            });
        }

        fn show_window(&self) {
            let weak = self.weak.clone();
            let vis = Arc::clone(&self.window_visible);
            let _ = weak.upgrade_in_event_loop(move |app| {
                let _ = app.show();
                if let Ok(mut v) = vis.lock() {
                    *v = true;
                }
            });
        }
    }

    impl ksni::Tray for BypassTray {
        fn id(&self) -> String {
            "bypass-tunnel".into()
        }
        fn title(&self) -> String {
            "Bypass Tunnel".into()
        }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            vec![make_icon(self.running)]
        }
        fn tool_tip(&self) -> ksni::ToolTip {
            let title = if self.running {
                "Bypass Tunnel — Подключено"
            } else {
                "Bypass Tunnel — Отключено"
            };
            ksni::ToolTip {
                title: title.into(),
                description: self.detail.clone(),
                ..Default::default()
            }
        }
        fn activate(&mut self, _x: i32, _y: i32, _xdg_token: Option<String>) {
            self.toggle_window();
        }
        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            use ksni::menu::*;
            let status_label = if self.running {
                format!("● Подключено{}", if self.elevated { " (root)" } else { "" })
            } else {
                format!("○ Отключено{}", if self.elevated { " (root)" } else { "" })
            };
            let toggle_label = if self.running { "Отключить" } else { "Подключить" };
            vec![
                StandardItem {
                    label: status_label,
                    enabled: false,
                    ..Default::default()
                }
                .into(),
                MenuItem::Separator,
                StandardItem {
                    label: toggle_label.into(),
                    activate: Box::new(|this: &mut Self, _| {
                        let weak = this.weak.clone();
                        let _ = weak.upgrade_in_event_loop(|app| {
                            app.invoke_toggle_tunnel();
                        });
                    }),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "Показать окно".into(),
                    activate: Box::new(|this: &mut Self, _| {
                        this.show_window();
                    }),
                    ..Default::default()
                }
                .into(),
                MenuItem::Separator,
                StandardItem {
                    label: "Выход (свернуть/закрыть GUI)".into(),
                    activate: Box::new(|_, _| {
                        let _ = slint::invoke_from_event_loop(|| {
                            let _ = slint::quit_event_loop();
                        });
                    }),
                    ..Default::default()
                }
                .into(),
            ]
        }
    }

    static TRAY_HANDLE: OnceLock<Handle<BypassTray>> = OnceLock::new();
    static WIN_VISIBLE: OnceLock<Arc<Mutex<bool>>> = OnceLock::new();

    pub fn init(weak: Weak<App>) -> bool {
        let vis = Arc::new(Mutex::new(true));
        let _ = WIN_VISIBLE.set(Arc::clone(&vis));
        let tray = BypassTray {
            running: false,
            elevated: false,
            detail: "Запуск…".into(),
            window_visible: vis,
            weak,
        };
        match tray.spawn() {
            Ok(h) => {
                let _ = TRAY_HANDLE.set(h);
                true
            }
            Err(_) => false,
        }
    }

    pub fn mark_hidden() {
        if let Some(vis) = WIN_VISIBLE.get() {
            if let Ok(mut v) = vis.lock() {
                *v = false;
            }
        }
    }

    pub fn update(running: bool, elevated: bool, detail: &str) {
        if let Some(h) = TRAY_HANDLE.get() {
            let d = detail.to_string();
            h.update(move |t: &mut BypassTray| {
                t.running = running;
                t.elevated = elevated;
                t.detail = d;
            });
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use super::*;
    pub fn init(_weak: Weak<App>) -> bool {
        false
    }
    pub fn mark_hidden() {}
    pub fn update(_running: bool, _elevated: bool, _detail: &str) {}
}

pub use imp::{init, mark_hidden, update};
