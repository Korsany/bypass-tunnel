//! Self-updater for desktop builds (uses system curl/tar, zero extra crates).
use sha2::{Digest, Sha256};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use crate::ipc;

const RELEASES: &str = "https://github.com/Korsany/bypass-tunnel/releases/download/";
static EXPECTED: Mutex<String> = Mutex::new(String::new());

/// SHA-256 of the release asset, as reported by the last update check.
pub fn set_expected(sha256: &str) {
    if let Ok(mut e) = EXPECTED.lock() {
        *e = sha256.trim().to_ascii_lowercase();
    }
}

/// Downloads and returns exactly the bytes that passed the check.
fn fetch_verified(url: &str, dest: &Path) -> Result<Vec<u8>, String> {
    let expected = EXPECTED.lock().map(|e| e.clone()).unwrap_or_default();
    if !url.starts_with(RELEASES) || expected.len() != 64 {
        return Err("Обновление не прошло проверку: нет SHA-256 или чужой адрес".into());
    }
    let _ = fs::remove_file(dest);
    run_curl(url, dest)?;
    let bytes = fs::read(dest).map_err(|e| e.to_string())?;
    let actual: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    if actual != expected {
        let _ = fs::remove_file(dest);
        return Err("SHA-256 не совпал, обновление отменено".into());
    }
    Ok(bytes)
}

/// Removes leftover `<exe>.old` created by a previous Windows self-update.
pub fn cleanup_old_binary() {
    if let Ok(exe) = env::current_exe() {
        let old = old_path(&exe);
        if old.exists() {
            let _ = fs::remove_file(old);
        }
    }
}

fn old_path(exe: &Path) -> PathBuf {
    let mut s = exe.as_os_str().to_os_string();
    s.push(".old");
    PathBuf::from(s)
}

fn run_curl(url: &str, dest: &Path) -> Result<(), String> {
    let bin = if cfg!(windows) { "curl.exe" } else { "curl" };
    let mut cmd = Command::new(bin);
    cmd.args(["-fsSL", "--retry", "2", "--max-time", "180", "-o"])
        .arg(dest)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().map_err(|e| format!("Не удалось запустить {bin}: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("Ошибка загрузки обновления: {}", err.trim()));
    }
    let len = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
    if len < 1024 * 1024 {
        let _ = fs::remove_file(dest);
        return Err("Скачанный файл повреждён или слишком мал".into());
    }
    Ok(())
}

#[cfg(target_os = "windows")]
pub fn download_and_apply(asset_url: &str) -> Result<(), String> {
    if asset_url.trim().is_empty() {
        return Err("Нет ссылки на Windows-обновление в релизе".into());
    }
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let tmp = env::temp_dir().join("bypass-tunnel-update.exe");
    let bytes = fetch_verified(asset_url, &tmp)?;

    // Stop daemon cleanly so embedded bypassd.exe can be updated on next launch.
    let _ = ipc::call(ipc::Request { cmd: "quit".into(), ..Default::default() });
    thread::sleep(Duration::from_millis(250));

    let backup = old_path(&exe);
    let _ = fs::remove_file(&backup);
    fs::rename(&exe, &backup).map_err(|e| format!("Не удалось переименовать текущий exe: {e}"))?;
    if let Err(e) = fs::write(&exe, &bytes) {
        let _ = fs::rename(&backup, &exe);
        return Err(format!("Не удалось записать новый exe: {e}"));
    }
    let _ = fs::remove_file(&tmp);

    let mut spawn = Command::new(&exe);
    spawn.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    spawn.spawn().map_err(|e| format!("Обновлено, но не удалось перезапустить: {e}"))?;
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn download_and_apply(asset_url: &str) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    if asset_url.trim().is_empty() {
        return Err("Нет ссылки на Linux-обновление в релизе".into());
    }
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let exe_dir = exe.parent().ok_or("Не найден каталог программы")?.to_path_buf();
    let tmp = env::temp_dir().join(format!("bypass-tunnel-update-{}.bin", std::process::id()));

    let bytes = fetch_verified(asset_url, &tmp)?;
    let _ = fs::remove_file(&tmp);

    // Stop daemon so embedded bypassd is refreshed on next launch.
    let _ = ipc::call(ipc::Request { cmd: "quit".into(), ..Default::default() });
    thread::sleep(Duration::from_millis(250));

    // Try unprivileged atomic replace first (portable / ~/.local/bin).
    let stage = exe_dir.join(".bypass-gui.new");
    let direct_res = fs::write(&stage, &bytes)
        .and_then(|()| fs::set_permissions(&stage, fs::Permissions::from_mode(0o755)))
        .and_then(|()| fs::rename(&stage, &exe));

    if let Err(direct_err) = direct_res {
        let _ = fs::remove_file(&stage);
        if direct_err.kind() != std::io::ErrorKind::PermissionDenied {
            return Err(format!("Не удалось заменить бинарник: {direct_err}"));
        }
        // System install (/usr/local/bin, /usr/bin): stream verified bytes from memory via stdin.
        const INSTALL_BIN: &str = r#"set -eu
umask 022
dst="$1"
dir=$(dirname "$dst")
t=$(mktemp "$dir/.bypass-gui.XXXXXX")
trap 'rm -f "$t"' EXIT
cat > "$t"
chmod 755 "$t"
mv -f "$t" "$dst"
trap - EXIT"#;
        let mut child = Command::new("pkexec")
            .args(["/bin/sh", "-c", INSTALL_BIN, "sh"])
            .arg(&exe)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Нет прав на запись и не удалось запустить pkexec: {e}"))?;
        if let Some(mut pipe) = child.stdin.take() {
            thread::spawn(move || {
                let _ = pipe.write_all(&bytes);
            });
        }
        let out = child.wait_with_output().map_err(|e| format!("Ошибка ожидания pkexec: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!("Не удалось обновить системный бинарник: {}", err.trim()));
        }
    }

    let mut spawn = Command::new(&exe);
    spawn.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    spawn.spawn().map_err(|e| format!("Обновлено, но не удалось перезапустить: {e}"))?;
    Ok(())
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub fn download_and_apply(_asset_url: &str) -> Result<(), String> {
    Err("Автообновление поддерживается на Windows и Linux".into())
}
