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
    if asset_url.trim().is_empty() {
        return Err("Нет ссылки на Linux-обновление в релизе".into());
    }
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let exe_dir = exe.parent().ok_or("Не найден каталог программы")?.to_path_buf();
    let stage = exe_dir.join(".bypass-gui.new");

    let bytes = fetch_verified(asset_url, &stage)?;
    fs::write(&stage, &bytes).map_err(|e| e.to_string())?;
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&stage, fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("Не удалось выставить права на запуск: {e}"))?;
    }

    // Stop daemon so embedded bypassd is updated on next launch by bundle.id hash.
    let _ = ipc::call(ipc::Request { cmd: "quit".into(), ..Default::default() });
    thread::sleep(Duration::from_millis(250));

    fs::rename(&stage, &exe).map_err(|e| {
        let _ = fs::remove_file(&stage);
        format!("Не удалось заменить бинарник: {e}")
    })?;

    let mut spawn = Command::new(&exe);
    spawn.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    spawn.spawn().map_err(|e| format!("Обновлено, но не удалось перезапустить: {e}"))?;
    Ok(())
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub fn download_and_apply(_asset_url: &str) -> Result<(), String> {
    Err("Автообновление поддерживается на Windows и Linux".into())
}
