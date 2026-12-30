//! Finds, auto-starts, elevates (pkexec on Linux), and cleans up the local `bypassd` daemon.
use std::env;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use crate::ipc;

static OWNED_CHILD: Mutex<Option<Child>> = Mutex::new(None);

#[cfg(any(all(windows, feature = "embed-windows"), all(target_os = "linux", feature = "embed-linux")))]
fn fnv1a64(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for byte in bytes {
        h ^= *byte as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

#[cfg(any(all(windows, feature = "embed-windows"), all(target_os = "linux", feature = "embed-linux")))]
fn inflate(packed: &[u8]) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut dec = flate2::read::DeflateDecoder::new(packed);
    let mut out = Vec::new();
    dec.read_to_end(&mut out).ok()?;
    Some(out)
}

// The GUI runs elevated on Windows, so the daemon it starts lives in Program Files, where
// unprivileged programs cannot replace it. There is deliberately no user-folder fallback.
#[cfg(all(windows, feature = "embed-windows"))]
fn extract_embedded_windows_daemon() -> Option<PathBuf> {
    const BYPASSD_PACKED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/bypassd.exe.deflate"));
    const WINTUN_PACKED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/wintun.dll.deflate"));

    let expected = format!("{}-{}", fnv1a64(BYPASSD_PACKED), fnv1a64(WINTUN_PACKED));
    let dir = PathBuf::from(env::var_os("ProgramFiles")?).join("BypassTunnel").join("bin");
    std::fs::create_dir_all(&dir).ok()?;
    let daemon_path = dir.join("bypassd.exe");
    let wintun_path = dir.join("wintun.dll");
    let stamp_path = dir.join("bundle.id");

    let up_to_date = std::fs::read_to_string(&stamp_path)
        .map(|s| s.trim() == expected)
        .unwrap_or(false)
        && daemon_path.is_file()
        && wintun_path.is_file();

    if !up_to_date {
        let wintun_bytes = inflate(WINTUN_PACKED)?;
        let bypassd_bytes = inflate(BYPASSD_PACKED)?;
        // A running old daemon holds the file open.
        let _ = ipc::call(ipc::Request { cmd: "quit".into(), ..Default::default() });
        thread::sleep(Duration::from_millis(200));
        std::fs::write(&wintun_path, &wintun_bytes).ok()?;
        std::fs::write(&daemon_path, &bypassd_bytes).ok()?;
        let _ = std::fs::write(&stamp_path, &expected);
    }
    Some(daemon_path)
}

#[cfg(all(target_os = "linux", feature = "embed-linux"))]
fn linux_embedded_bytes() -> Option<Vec<u8>> {
    const BYPASSD_PACKED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/bypassd.deflate"));
    inflate(BYPASSD_PACKED)
}

#[cfg(all(target_os = "linux", feature = "embed-linux"))]
fn extract_embedded_linux_daemon() -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    const BYPASSD_PACKED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/bypassd.deflate"));

    let expected = fnv1a64(BYPASSD_PACKED);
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
        let bypassd_bytes = inflate(BYPASSD_PACKED)?;
        let _ = ipc::call(ipc::Request { cmd: "quit".into(), ..Default::default() });
        thread::sleep(Duration::from_millis(200));
        let stage = dir.join(".bypassd.new");
        if std::fs::write(&stage, &bypassd_bytes).is_ok() {
            let _ = std::fs::set_permissions(&stage, std::fs::Permissions::from_mode(0o755));
            let _ = std::fs::rename(&stage, &daemon_path);
            let _ = std::fs::write(&stamp_path, &expected);
        }
    }

    daemon_path.is_file().then_some(daemon_path)
}

fn find_bypassd() -> Option<PathBuf> {
    #[cfg(all(windows, feature = "embed-windows"))]
    {
        return extract_embedded_windows_daemon();
    }

    #[cfg(not(all(windows, feature = "embed-windows")))]
    {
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
        None
    }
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

/// The only binary that is ever run as root. Only root can change it.
const ROOT_DIR: &str = "/usr/local/lib/bypass-tunnel";
const SYSTEMD_UNIT: &str = "/etc/systemd/system/bypass-tunneld.service";

/// Installs (if outdated) the daemon + persistent systemd service in one pkexec call.
/// The new binary arrives through stdin from this process's memory, so no user-writable
/// file is ever executed as root.
#[cfg_attr(not(feature = "embed-linux"), allow(dead_code))]
const INSTALL_AND_ENABLE: &str = r#"set -eu
umask 022
uid="$1"
case "$uid" in ''|*[!0-9]*|0) echo "bad uid" >&2; exit 2;; esac
d=/usr/local/lib/bypass-tunnel
mkdir -p "$d"
t=$(mktemp "$d/.new.XXXXXX")
cat > "$t"
chmod 755 "$t"
mv -f "$t" "$d/bypassd"
if [ -d /run/systemd/system ] && command -v systemctl >/dev/null 2>&1; then
  cat > /etc/systemd/system/bypass-tunneld.service <<EOF
[Unit]
Description=Bypass Tunnel Daemon
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
Environment=BYPASS_USER_UID=${uid}
ExecStart=/usr/local/lib/bypass-tunnel/bypassd serve
Restart=on-failure
RestartSec=2

[Install]
WantedBy=multi-user.target
EOF
  systemctl daemon-reload
  systemctl enable bypass-tunneld.service >/dev/null 2>&1 || true
  exec systemctl restart bypass-tunneld.service
fi
exec "$d/bypassd" serve"#;

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const ENABLE_UNIT_ONLY: &str = r#"set -eu
umask 022
uid="$1"
case "$uid" in ''|*[!0-9]*|0) echo "bad uid" >&2; exit 2;; esac
if [ -d /run/systemd/system ] && command -v systemctl >/dev/null 2>&1; then
  cat > /etc/systemd/system/bypass-tunneld.service <<EOF
[Unit]
Description=Bypass Tunnel Daemon
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
Environment=BYPASS_USER_UID=${uid}
ExecStart=/usr/local/lib/bypass-tunnel/bypassd serve
Restart=on-failure
RestartSec=2

[Install]
WantedBy=multi-user.target
EOF
  systemctl daemon-reload
  systemctl enable bypass-tunneld.service >/dev/null 2>&1 || true
  exec systemctl restart bypass-tunneld.service
fi
exec /usr/local/lib/bypass-tunnel/bypassd serve"#;

#[cfg(target_os = "linux")]
fn current_uid() -> Option<String> {
    let out = Command::new("id").arg("-u").output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty() && s != "0" && s.bytes().all(|b| b.is_ascii_digit())).then_some(s)
}

#[cfg(not(target_os = "linux"))]
fn current_uid() -> Option<String> {
    None
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[cfg(target_os = "linux")]
pub fn service_installed() -> bool {
    PathBuf::from(SYSTEMD_UNIT).is_file() && PathBuf::from(ROOT_DIR).join("bypassd").is_file()
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[cfg(not(target_os = "linux"))]
pub fn service_installed() -> bool {
    false
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[cfg(target_os = "linux")]
pub fn wait_existing(timeout: Duration) -> bool {
    wait_ready(timeout)
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[cfg(not(target_os = "linux"))]
pub fn wait_existing(_timeout: Duration) -> bool {
    false
}

fn root_command() -> Result<(Command, Option<Vec<u8>>), String> {
    let installed = PathBuf::from(ROOT_DIR).join("bypassd");
    let uid = current_uid().ok_or("Не удалось определить UID пользователя")?;
    let unit_ok = PathBuf::from(SYSTEMD_UNIT).is_file();
    let has_systemd = PathBuf::from("/run/systemd/system").is_dir();

    #[cfg(all(target_os = "linux", feature = "embed-linux"))]
    {
        if let Some(bytes) = linux_embedded_bytes() {
            let binary_stale = std::fs::read(&installed).map(|have| have != bytes).unwrap_or(true);
            if binary_stale {
                let mut cmd = Command::new("pkexec");
                cmd.args(["/bin/sh", "-c", INSTALL_AND_ENABLE, "sh", &uid]).stdin(Stdio::piped());
                return Ok((cmd, Some(bytes)));
            }
        }
    }
    if !installed.is_file() {
        return Err(format!("Установи демон: sudo install -Dm755 core/bypassd {ROOT_DIR}/bypassd"));
    }
    if has_systemd && !unit_ok {
        let mut cmd = Command::new("pkexec");
        cmd.args(["/bin/sh", "-c", ENABLE_UNIT_ONLY, "sh", &uid]).stdin(Stdio::null());
        return Ok((cmd, None));
    }
    if has_systemd && unit_ok {
        let mut cmd = Command::new("pkexec");
        cmd.args(["systemctl", "start", "bypass-tunneld.service"]).stdin(Stdio::null());
        return Ok((cmd, None));
    }
    let mut cmd = Command::new("pkexec");
    cmd.arg(installed).arg("serve").stdin(Stdio::null());
    Ok((cmd, None))
}

/// Restarts the daemon with root privileges via pkexec on Linux.
/// On systemd systems the daemon is installed and enabled once, so subsequent launches need no prompt.
pub fn restart_elevated() -> Result<(), String> {
    if cfg!(windows) {
        return Err("На Windows запусти программу от администратора".into());
    }
    let (mut cmd, payload) = root_command()?;

    // Ask existing unprivileged daemon to quit cleanly so the port frees up.
    let _ = ipc::call(ipc::Request { cmd: "quit".into(), ..Default::default() });
    if let Ok(mut guard) = OWNED_CHILD.lock() {
        if let Some(mut c) = guard.take() {
            let _ = c.wait();
        }
    }
    thread::sleep(Duration::from_millis(180));

    let mut child = cmd
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Не удалось запустить pkexec: {e}"))?;
    if let (Some(bytes), Some(mut pipe)) = (payload, child.stdin.take()) {
        // A thread, because the pipe fills up while the password prompt is open.
        thread::spawn(move || {
            let _ = std::io::Write::write_all(&mut pipe, &bytes);
        });
    }
    // Not stored in OWNED_CHILD: closing the GUI must not kill the tunnel.
    if wait_ready(Duration::from_secs(45)) {
        Ok(())
    } else {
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
