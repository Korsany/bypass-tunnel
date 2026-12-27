// No console window on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod ipc;

slint::include_modules!();

/// Runs one request off the UI thread. No timers: the window does nothing while idle.
fn send(app: &App, request: ipc::Request) {
    app.set_busy(true);
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let result = ipc::call(request);
        let _ = weak.upgrade_in_event_loop(move |app| apply(&app, result));
    });
}

fn apply(app: &App, result: Result<ipc::Response, String>) {
    app.set_busy(false);
    match result {
        Ok(r) => {
            let s = r.status;
            app.set_running(s.running);
            app.set_tgws_link(s.tgws_link.into());
            let text = if !r.ok {
                format!("Ошибка: {}", r.error)
            } else if s.running {
                let on: Vec<&str> = [(s.tun, "TUN"), (s.awg, "AWG"), (s.dpi, "DPI"), (s.tgws, "Telegram")]
                    .iter()
                    .filter_map(|(on, name)| on.then_some(*name))
                    .collect();
                format!("Подключено: {}", on.join(", "))
            } else {
                "Отключено".into()
            };
            app.set_status_text(text.into());
        }
        Err(e) => {
            app.set_running(false);
            app.set_status_text(e.into());
        }
    }
}

fn main() -> Result<(), slint::PlatformError> {
    let app = App::new()?;
    let weak = app.as_weak();
    app.on_toggle(move || {
        let Some(app) = weak.upgrade() else { return };
        if app.get_running() {
            return send(&app, ipc::Request { cmd: "down".into(), ..Default::default() });
        }
        let path = app.get_conf_path().trim().to_string();
        let conf = if path.is_empty() {
            String::new()
        } else {
            match std::fs::read_to_string(&path) {
                Ok(c) => c,
                Err(e) => return app.set_status_text(format!("Не открыть {path}: {e}").into()),
            }
        };
        let request = ipc::Request {
            cmd: "up".into(),
            tun: app.get_tun() || !conf.is_empty(),
            dpi: app.get_dpi(),
            tgws: app.get_tgws(),
            conf,
            ..Default::default()
        };
        send(&app, request);
    });
    send(&app, ipc::Request { cmd: "status".into(), ..Default::default() });
    app.run()
}
