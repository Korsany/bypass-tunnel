//! System tray icon: StatusNotifierItem (`ksni`) on Linux, native `tray-icon` on Windows.
use slint::Weak;

use crate::App;

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn make_icon_rgba(active: bool) -> (Vec<u8>, u32, u32) {
    const SIZE: u32 = 24;
    let mut data = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    let cx = 11.5_f32;
    let cy = 11.5_f32;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            let d = (dx * dx + dy * dy).sqrt();
            let (r, g, b, a) = if d <= 6.2 {
                if active {
                    (0x4a, 0xde, 0x80, 255) // green dot when connected
                } else {
                    (0x8e, 0x8e, 0x93, 255) // matte gray when idle
                }
            } else if d <= 10.5 {
                (0x1e, 0x1e, 0x1e, 255) // dark badge ring
            } else if d <= 11.4 {
                (if active { 0x2e } else { 0x4a }, if active { 0x7d } else { 0x4a }, if active { 0x32 } else { 0x4a }, 200)
            } else {
                (0, 0, 0, 0)
            };
            data.extend_from_slice(&[r, g, b, a]);
        }
    }
    (data, SIZE, SIZE)
}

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
        let (mut data, w, h) = make_icon_rgba(active);
        for px in data.chunks_exact_mut(4) {
            px.rotate_right(1); // RGBA -> ARGB
        }
        ksni::Icon { width: w as i32, height: h as i32, data }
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
                    label: "Выход".into(),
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

#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use slint::ComponentHandle;
    use std::cell::RefCell;
    use std::sync::{Arc, Mutex};
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    struct WinTray {
        icon: TrayIcon,
        status_item: MenuItem,
        toggle_item: MenuItem,
    }

    thread_local! {
        static TRAY: RefCell<Option<WinTray>> = const { RefCell::new(None) };
        static VIS: RefCell<Option<Arc<Mutex<bool>>>> = const { RefCell::new(None) };
    }

    fn build_icon(active: bool) -> Option<Icon> {
        let (rgba, w, h) = make_icon_rgba(active);
        Icon::from_rgba(rgba, w, h).ok()
    }

    pub fn init(weak: Weak<App>) -> bool {
        let menu = Menu::new();
        let status_item = MenuItem::new("○ Отключено", false, None);
        let toggle_item = MenuItem::new("Подключить", true, None);
        let show_item = MenuItem::new("Показать окно", true, None);
        let quit_item = MenuItem::new("Выход", true, None);

        let toggle_id = toggle_item.id().clone();
        let show_id = show_item.id().clone();
        let quit_id = quit_item.id().clone();

        let _ = menu.append(&status_item);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&toggle_item);
        let _ = menu.append(&show_item);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&quit_item);

        let Some(icon_img) = build_icon(false) else {
            return false;
        };

        let Ok(icon) = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("Bypass Tunnel — Отключено")
            .with_icon(icon_img)
            .build()
        else {
            return false;
        };

        let vis = Arc::new(Mutex::new(true));
        VIS.with(|cell| *cell.borrow_mut() = Some(Arc::clone(&vis)));

        let weak_menu = weak.clone();
        let vis_menu = Arc::clone(&vis);
        MenuEvent::set_event_handler(Some(Arc::new(move |ev: MenuEvent| {
            if ev.id == toggle_id {
                let _ = weak_menu.upgrade_in_event_loop(|app| {
                    app.invoke_toggle_tunnel();
                });
            } else if ev.id == show_id {
                let v = Arc::clone(&vis_menu);
                let _ = weak_menu.upgrade_in_event_loop(move |app| {
                    let _ = app.show();
                    if let Ok(mut g) = v.lock() {
                        *g = true;
                    }
                });
            } else if ev.id == quit_id {
                let _ = slint::invoke_from_event_loop(|| {
                    let _ = slint::quit_event_loop();
                });
            }
        })));

        let weak_click = weak;
        let vis_click = vis;
        TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
                let v = Arc::clone(&vis_click);
                let _ = weak_click.upgrade_in_event_loop(move |app| {
                    let shown = v.lock().map(|g| *g).unwrap_or(true);
                    if shown {
                        let _ = app.hide();
                        if let Ok(mut g) = v.lock() {
                            *g = false;
                        }
                    } else {
                        let _ = app.show();
                        if let Ok(mut g) = v.lock() {
                            *g = true;
                        }
                    }
                });
            }
        }));

        TRAY.with(|cell| {
            *cell.borrow_mut() = Some(WinTray { icon, status_item, toggle_item });
        });
        true
    }

    pub fn mark_hidden() {
        VIS.with(|cell| {
            if let Some(ref v) = *cell.borrow() {
                if let Ok(mut g) = v.lock() {
                    *g = false;
                }
            }
        });
    }

    pub fn update(running: bool, elevated: bool, detail: &str) {
        let status_label = if running {
            format!("● Подключено{}", if elevated { " (админ)" } else { "" })
        } else {
            format!("○ Отключено{}", if elevated { " (админ)" } else { "" })
        };
        let toggle_label = if running { "Отключить" } else { "Подключить" }.to_string();
        let tooltip = if running {
            format!("Bypass Tunnel — Подключено\n{detail}")
        } else {
            "Bypass Tunnel — Отключено".to_string()
        };
        let _ = slint::invoke_from_event_loop(move || {
            TRAY.with(|cell| {
                if let Some(ref t) = *cell.borrow() {
                    t.status_item.set_text(&status_label);
                    t.toggle_item.set_text(&toggle_label);
                    let _ = t.icon.set_tooltip(Some(&tooltip));
                    if let Some(ic) = build_icon(running) {
                        let _ = t.icon.set_icon(Some(ic));
                    }
                }
            });
        });
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
mod imp {
    use super::*;
    pub fn init(_weak: Weak<App>) -> bool {
        false
    }
    pub fn mark_hidden() {}
    pub fn update(_running: bool, _elevated: bool, _detail: &str) {}
}

pub use imp::{init, mark_hidden, update};
