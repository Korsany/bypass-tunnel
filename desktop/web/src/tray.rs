//! Minimal system tray backed by tao EventLoopProxy (no Slint dependency).
use tao::event_loop::EventLoopProxy;

use crate::UiEvent;

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use ksni::blocking::TrayMethods;
    use ksni::{Icon, MenuItem, Tray};
    use std::sync::Mutex;

    fn render_icon(active: bool) -> Vec<Icon> {
        let size = 32i32;
        let mut data = Vec::with_capacity((size * size * 4) as usize);
        let (r, g, b) = if active { (0x6e, 0xc6, 0xb8) } else { (0x6b, 0x76, 0x76) };
        let c = (size - 1) as f32 / 2.0;
        for y in 0..size {
            for x in 0..size {
                let dx = x as f32 - c;
                let dy = y as f32 - c;
                let d = (dx * dx + dy * dy).sqrt();
                let a = if d < 12.5 {
                    255
                } else if d < 14.0 {
                    ((14.0 - d) / 1.5 * 255.0) as u8
                } else {
                    0
                };
                if a == 0 {
                    data.extend_from_slice(&[0, 0, 0, 0]);
                } else if d > 6.5 && d < 9.5 && dy < 7.0 {
                    data.extend_from_slice(&[a, r, g, b]);
                } else {
                    data.extend_from_slice(&[a, 0x16, 0x1e, 0x1e]);
                }
            }
        }
        vec![Icon { width: size, height: size, data }]
    }

    struct AppTray {
        proxy: EventLoopProxy<UiEvent>,
        running: bool,
        elevated: bool,
        detail: String,
    }

    impl Tray for AppTray {
        fn id(&self) -> String {
            "bypass-tunnel".into()
        }
        fn title(&self) -> String {
            "Bypass Tunnel".into()
        }
        fn icon_pixmap(&self) -> Vec<Icon> {
            render_icon(self.running)
        }
        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip {
                title: if self.running { "Bypass Tunnel — Подключено" } else { "Bypass Tunnel — Отключено" }.into(),
                description: self.detail.clone(),
                ..Default::default()
            }
        }
        fn activate(&mut self, _x: i32, _y: i32, _xdg_token: Option<String>) {
            let _ = self.proxy.send_event(UiEvent::ShowWindow);
        }
        fn menu(&self) -> Vec<MenuItem<Self>> {
            use ksni::menu::StandardItem;
            let status = if self.running {
                format!("Подключено{}", if self.elevated { " (root)" } else { "" })
            } else {
                format!("Отключено{}", if self.elevated { " (root)" } else { "" })
            };
            vec![
                StandardItem { label: status, enabled: false, ..Default::default() }.into(),
                MenuItem::Separator,
                StandardItem {
                    label: "Показать окно".into(),
                    activate: Box::new(|this: &mut Self, _| {
                        let _ = this.proxy.send_event(UiEvent::ShowWindow);
                    }),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: if self.running { "Отключить" } else { "Подключить" }.into(),
                    activate: Box::new(|this: &mut Self, _| {
                        let _ = this.proxy.send_event(UiEvent::TrayToggle);
                    }),
                    ..Default::default()
                }
                .into(),
                MenuItem::Separator,
                StandardItem {
                    label: "Выход".into(),
                    activate: Box::new(|this: &mut Self, _| {
                        let _ = this.proxy.send_event(UiEvent::Quit);
                    }),
                    ..Default::default()
                }
                .into(),
            ]
        }
    }

    static HANDLE: Mutex<Option<ksni::blocking::Handle<AppTray>>> = Mutex::new(None);

    pub fn init(proxy: EventLoopProxy<UiEvent>) -> bool {
        let tray = AppTray { proxy, running: false, elevated: false, detail: "Запуск…".into() };
        match tray.spawn() {
            Ok(h) => {
                if let Ok(mut g) = HANDLE.lock() {
                    *g = Some(h);
                }
                true
            }
            Err(_) => false,
        }
    }

    pub fn update(running: bool, elevated: bool, detail: &str) {
        if let Ok(g) = HANDLE.lock() {
            if let Some(h) = g.as_ref() {
                let d = detail.to_string();
                let _ = h.update(move |t| {
                    t.running = running;
                    t.elevated = elevated;
                    t.detail = d;
                });
            }
        }
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use std::cell::RefCell;
    use std::sync::Arc;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    struct WinTray {
        icon: TrayIcon,
        status_item: MenuItem,
        toggle_item: MenuItem,
    }

    thread_local! {
        static TRAY: RefCell<Option<WinTray>> = const { RefCell::new(None) };
    }

    fn build_icon(active: bool) -> Option<Icon> {
        let size = 32u32;
        let mut rgba = Vec::with_capacity((size * size * 4) as usize);
        let (r, g, b) = if active { (0x6e, 0xc6, 0xb8) } else { (0x6b, 0x76, 0x76) };
        let c = (size - 1) as f32 / 2.0;
        for y in 0..size {
            for x in 0..size {
                let dx = x as f32 - c;
                let dy = y as f32 - c;
                let d = (dx * dx + dy * dy).sqrt();
                let a = if d < 12.5 {
                    255
                } else if d < 14.0 {
                    ((14.0 - d) / 1.5 * 255.0) as u8
                } else {
                    0
                };
                if a == 0 {
                    rgba.extend_from_slice(&[0, 0, 0, 0]);
                } else if d > 6.5 && d < 9.5 && dy < 7.0 {
                    rgba.extend_from_slice(&[r, g, b, a]);
                } else {
                    rgba.extend_from_slice(&[0x16, 0x1e, 0x1e, a]);
                }
            }
        }
        Icon::from_rgba(rgba, size, size).ok()
    }

    pub fn init(proxy: EventLoopProxy<UiEvent>) -> bool {
        let menu = Menu::new();
        let status_item = MenuItem::new("Отключено", false, None);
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

        let p_menu = proxy.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |ev: MenuEvent| {
            if ev.id == toggle_id {
                let _ = p_menu.send_event(UiEvent::TrayToggle);
            } else if ev.id == show_id {
                let _ = p_menu.send_event(UiEvent::ShowWindow);
            } else if ev.id == quit_id {
                let _ = p_menu.send_event(UiEvent::Quit);
            }
        })));

        TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
                let _ = proxy.send_event(UiEvent::ShowWindow);
            }
        }));

        TRAY.with(|cell| {
            *cell.borrow_mut() = Some(WinTray { icon, status_item, toggle_item });
        });
        true
    }

    pub fn update(running: bool, elevated: bool, detail: &str) {
        let status = if running {
            format!("Подключено{}", if elevated { " (админ)" } else { "" })
        } else {
            format!("Отключено{}", if elevated { " (админ)" } else { "" })
        };
        let toggle = if running { "Отключить" } else { "Подключить" };
        let tip = if running {
            format!("Bypass Tunnel — Подключено\n{detail}")
        } else {
            format!("Bypass Tunnel — Отключено\n{detail}")
        };
        TRAY.with(|cell| {
            if let Some(t) = cell.borrow().as_ref() {
                t.status_item.set_text(&status);
                t.toggle_item.set_text(toggle);
                let _ = t.icon.set_tooltip(Some(&tip));
                if let Some(ic) = build_icon(running) {
                    let _ = t.icon.set_icon(Some(ic));
                }
            }
        });
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
mod imp {
    use super::*;
    pub fn init(_proxy: EventLoopProxy<UiEvent>) -> bool {
        false
    }
    pub fn update(_running: bool, _elevated: bool, _detail: &str) {}
}

pub use imp::{init, update};
