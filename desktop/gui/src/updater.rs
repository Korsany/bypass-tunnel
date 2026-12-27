//! Self-updater for desktop builds (uses system curl/tar, zero extra crates).
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use crate::ipc;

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
    let _ = fs::remove_file(&tmp);
    run_curl(asset_url, &tmp)?;

    // Stop daemon cleanly so embedded bypassd.exe can be updated on next launch.
    let _ = ipc::call(ipc::Request { cmd: "quit".into(), ..Default::default() });
    thread::sleep(Duration::from_millis(250));

    let backup = old_path(&exe);
    let _ = fs::remove_file(&backup);
    fs::rename(&exe, &backup).map_err(|e| format!("Не удалось переименовать текущий exe: {e}"))?;
    if let Err(e) = fs::copy(&tmp, &exe) {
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
    let archive = env::temp_dir().join("bypass-tunnel-update.tar.gz");
    let extract_dir = env::temp_dir().join("bypass-tunnel-update-extract");
    let _ = fs::remove_file(&archive);
    let _ = fs::remove_dir_all(&extract_dir);
    fs::create_dir_all(&extract_dir).map_err(|e| e.to_string())?;

    run_curl(asset_url, &archive)?;

    let status = Command::new("tar")
        .args(["-xzf"])
        .arg(&archive)
        .arg("-C")
        .arg(&extract_dir)
        .status()
        .map_err(|e| format!("Не удалось запустить tar: {e}"))?;
    let _ = fs::remove_file(&archive);
    if !status.success() {
        let _ = fs::remove_dir_all(&extract_dir);
        return Err("Ошибка распаковки обновления".into());
    }

    let new_gui = extract_dir.join("bypass-gui");
    if !new_gui.is_file() {
        let _ = fs::remove_dir_all(&extract_dir);
        return Err("В архиве не найден bypass-gui".into());
    }
    let new_daemon = extract_dir.join("bypassd");

    let _ = ipc::call(ipc::Request { cmd: "quit".into(), ..Default::default() });
    thread::sleep(Duration::from_millis(250));

    // Replace bypass-gui atomically via temp file + rename.
    let stage_gui = exe_dir.join(".bypass-gui.new");
    fs::copy(&new_gui, &stage_gui).map_err(|e| format!("Не удалось скопировать bypass-gui: {e}"))?;
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&stage_gui, fs::Permissions::from_mode(0o755));
    }
    fs::rename(&stage_gui, &exe).map_err(|e| format!("Не удалось заменить bypass-gui: {e}"))?;

    // Replace bypassd if present nearby or in ../../../core.
    if new_daemon.is_file() {
        let candidates = [
            exe_dir.join("bypassd"),
            exe_dir.join("../../../core/bypassd"),
        ];
        for dst in candidates {
            if dst.is_file() {
                if let Some(p) = dst.parent() {
                    let stage_d = p.join(".bypassd.new");
                    if fs::copy(&new_daemon, &stage_d).is_ok() {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = fs::set_permissions(&stage_d, fs::Permissions::from_mode(0o755));
                        let _ = fs::rename(&stage_d, &dst);
                        break;
                    }
                }
            }
        }
    }
    let _ = fs::remove_dir_all(&extract_dir);

    let mut spawn = Command::new(&exe);
    spawn.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    spawn.spawn().map_err(|e| format!("Обновлено, но не удалось перезапустить: {e}"))?;
    Ok(())
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub fn download_and_apply(_asset_url: &str) -> Result<(), String> {
    Err("Автообновление поддерживается на Windows и Linux".into())
}
