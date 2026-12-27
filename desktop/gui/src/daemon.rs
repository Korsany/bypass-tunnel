//! Finds, auto-starts, elevates (pkexec on Linux), and cleans up the local `bypassd` daemon.
use std::env;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use crate::ipc;

static OWNED_CHILD: Mutex<Option<Child>> = Mutex::new(None);

#[cfg(all(windows, feature = "embed-windows"))]
fn extract_embedded_windows_daemon() -> Option<PathBuf> {
    const BYPASSD_BYTES: &[u8] = include_bytes!("../../../dist/windows/bypassd.exe");
    const WINTUN_BYTES: &[u8] = include_bytes!("../../../dist/windows/wintun.dll");

    fn fnv1a_pair(a: &[u8], b: &[u8]) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        for byte in a.iter().chain(b.iter()) {
            h ^= *byte as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h
    }

    let base = env::var_os("LOCALAPPDATA")
        .or_else(|| env::var_os("APPDATA"))
        .map(PathBuf::from)?;
    let dir = base.join("bypass-tunnel").join("bin");
    let _ = std::fs::create_dir_all(&dir);

    let daemon_path = dir.join("bypassd.exe");
    let wintun_path = dir.join("wintun.dll");
    let stamp_path = dir.join("bundle.id");
    let expected = format!("{:016x}", fnv1a_pair(BYPASSD_BYTES, WINTUN_BYTES));

    let up_to_date = std::fs::read_to_string(&stamp_path)
        .map(|s| s.trim() == expected)
        .unwrap_or(false)
        && daemon_path.is_file()
        && wintun_path.is_file();

    if !up_to_date {
        // Best-effort quit of a running old daemon before overwriting bypassd.exe.
        let _ = ipc::call(ipc::Request { cmd: "quit".into(), ..Default::default() });
        thread::sleep(Duration::from_millis(200));
        let _ = std::fs::write(&wintun_path, WINTUN_BYTES);
        let _ = std::fs::write(&daemon_path, BYPASSD_BYTES);
        let _ = std::fs::write(&stamp_path, &expected);
    }

    daemon_path.is_file().then_some(daemon_path)
}

#[cfg(all(target_os = "linux", feature = "embed-linux"))]
fn extract_embedded_linux_daemon() -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    const BYPASSD_BYTES: &[u8] = include_bytes!("../../../core/bypassd");

    let mut h: u64 = 0xcbf29ce484222325;
    for byte in BYPASSD_BYTES {
        h ^= *byte as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    let expected = format!("{h:016x}");

    let base = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))?;
    let dir = base.join("bypass-tunnel/bin");
    let _ = std::fs::create_dir_all(&dir);

    let daemon_path = dir.join("bypassd");
    let stamp_path = dir.join("bundle.id");
    let up_to_date = std::fs::read_to_string(&stamp_path)
        .map(|s| s.trim() == expected)
        .unwrap_or(false)
        && daemon_path.is_file();

    if !up_to_date {
        let _ = ipc::call(ipc::Request { cmd: "quit".into(), ..Default::default() });
        thread::sleep(Duration::from_millis(200));
        let stage = dir.join(".bypassd.new");
        if std::fs::write(&stage, BYPASSD_BYTES).is_ok() {
            let _ = std::fs::set_permissions(&stage, std::fs::Permissions::from_mode(0o755));
            let _ = std::fs::rename(&stage, &daemon_path);
            let _ = std::fs::write(&stamp_path, &expected);
        }
    }

    daemon_path.is_file().then_some(daemon_path)
}

fn find_bypassd() -> Option<PathBuf> {
    #[cfg(all(windows, feature = "embed-windows"))]
    if let Some(p) = extract_embedded_windows_daemon() {
        return Some(p);
    }

    #[cfg(all(target_os = "linux", feature = "embed-linux"))]
    if let Some(p) = extract_embedded_linux_daemon() {
        return Some(p);
    }

    let bin = if cfg!(windows) { "bypassd.exe" } else { "bypassd" };
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidates = [
                dir.join(bin),
                dir.join("../core").join(bin),
                dir.join("../../../core").join(bin),
                dir.join("../../../../core").join(bin),
            ];
            for c in candidates {
                if c.is_file() {
                    return Some(c.canonicalize().unwrap_or(c));
                }
            }
        }
    }
    if let Ok(cwd) = env::current_dir() {
        for c in [cwd.join(bin), cwd.join("core").join(bin), cwd.join("../../core").join(bin)] {
            if c.is_file() {
                return Some(c.canonicalize().unwrap_or(c));
            }
        }
    }
    // Check PATH
    if let Some(paths) = env::var_os("PATH") {
        for dir in env::split_paths(&paths) {
            let p = dir.join(bin);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn config_dir_string() -> Option<String> {
    if let Ok(p) = env::var("BYPASS_CONFIG_DIR") {
        if !p.trim().is_empty() {
            return Some(p);
        }
    }
    if cfg!(windows) {
        return env::var_os("APPDATA")
            .map(|a| PathBuf::from(a).join("bypass-tunnel").to_string_lossy().to_string());
    }
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return Some(PathBuf::from(xdg).join("bypass-tunnel").to_string_lossy().to_string());
        }
    }
    env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/bypass-tunnel").to_string_lossy().to_string())
}

fn wait_ready(timeout: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if ipc::call(ipc::Request { cmd: "status".into(), ..Default::default() }).is_ok() {
            return true;
        }
        thread::sleep(Duration::from_millis(80));
    }
    false
}

/// Ensures `bypassd` is running. Spawns it automatically as a background user process if offline.
pub fn ensure_running() -> Result<(), String> {
    if ipc::call(ipc::Request { cmd: "status".into(), ..Default::default() }).is_ok() {
        return Ok(());
    }
    let bin = find_bypassd().ok_or("Не найден бинарник bypassd (собери core/bypassd или положи рядом)")?;
    let mut cmd = Command::new(&bin);
    cmd.arg("serve")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    if let Some(dir) = config_dir_string() {
        cmd.env("BYPASS_CONFIG_DIR", dir);
    }
    let child = cmd.spawn().map_err(|e| format!("Не удалось запустить {}: {e}", bin.display()))?;
    if let Ok(mut guard) = OWNED_CHILD.lock() {
        *guard = Some(child);
    }
    if wait_ready(Duration::from_secs(4)) {
        Ok(())
    } else {
        Err("bypassd запустился, но не ответил на 127.0.0.1:47811".into())
    }
}

/// Restarts the daemon with root privileges via pkexec on Linux so TUN and root service stop work.
pub fn restart_elevated() -> Result<(), String> {
    if cfg!(windows) {
        return Err("На Windows запусти bypassd.exe serve от администратора".into());
    }
    let bin = find_bypassd().ok_or("Не найден бинарник bypassd")?;
    let cfg_dir = config_dir_string().unwrap_or_default();

    // Ask existing unprivileged daemon to quit cleanly so the port frees up.
    let _ = ipc::call(ipc::Request { cmd: "quit".into(), ..Default::default() });
    if let Ok(mut guard) = OWNED_CHILD.lock() {
        if let Some(mut c) = guard.take() {
            let _ = c.wait();
        }
    }
    // Give the socket a brief moment to close.
    thread::sleep(Duration::from_millis(180));

    let mut cmd = Command::new("pkexec");
    if !cfg_dir.is_empty() {
        cmd.arg("env").arg(format!("BYPASS_CONFIG_DIR={cfg_dir}"));
    }
    cmd.arg(&bin)
        .arg("serve")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    let _child = cmd.spawn().map_err(|e| format!("Не удалось запустить pkexec: {e}"))?;
    // Do not store elevated child in OWNED_CHILD so closing GUI doesn't kill the user's tunnel abruptly.
    // Wait longer because the user needs time to enter the password.
    if wait_ready(Duration::from_secs(45)) {
        Ok(())
    } else {
        // Fallback: bring back unprivileged daemon so the app stays usable.
        let _ = ensure_running();
        Err("Права root не получены (pkexec отменён или таймаут)".into())
    }
}

/// Stops the user-owned daemon if we spawned it and no tunnel is active.
pub fn shutdown_if_owned() {
    let owns = OWNED_CHILD.lock().map(|g| g.is_some()).unwrap_or(false);
    if !owns {
        return;
    }
    if let Ok(r) = ipc::call(ipc::Request { cmd: "status".into(), ..Default::default() }) {
        if r.status.running {
            let _ = ipc::call(ipc::Request { cmd: "down".into(), ..Default::default() });
        }
        let _ = ipc::call(ipc::Request { cmd: "quit".into(), ..Default::default() });
    }
    if let Ok(mut guard) = OWNED_CHILD.lock() {
        if let Some(mut c) = guard.take() {
            let _ = c.wait();
        }
    }
}
