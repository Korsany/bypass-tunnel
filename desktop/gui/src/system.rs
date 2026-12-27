//! Lightweight desktop helpers without pulling extra crates: clipboard, URLs, native file pickers.
use std::io::Write;
use std::process::{Command, Stdio};

#[allow(dead_code)]
pub const DONATE_URL: &str = "https://www.donationalerts.com/r/korsanys";
#[allow(dead_code)]
pub const FLOWSEAL_GUIDE_URL: &str =
    "https://github.com/Flowseal/tg-ws-proxy/blob/main/docs/RU/CfWorker.md";
#[allow(dead_code)]
pub const GITHUB_URL: &str = "https://github.com/Korsany/bypass-tunnel";

pub const FLOWSEAL_WORKER_JS: &str = r#"import { connect } from "cloudflare:sockets";

export default {
  async fetch(request) {
    if ((request.headers.get("Upgrade") || "").toLowerCase() !== "websocket") {
      return new Response("Expected websocket", { status: 426 });
    }
    const url = new URL(request.url);
    if (url.pathname !== "/apiws") return new Response("Not found", { status: 404 });
    const dst = url.searchParams.get("dst");
    const pair = new WebSocketPair();
    const [client, server] = Object.values(pair);
    server.accept();
    const socket = connect({ hostname: dst, port: 443 });
    const reader = socket.readable.getReader();
    const writer = socket.writable.getWriter();
    server.addEventListener("message", async (ev) => {
      try {
        const buf = ev.data instanceof ArrayBuffer ? new Uint8Array(ev.data) : new TextEncoder().encode(ev.data);
        await writer.write(buf);
      } catch { try { server.close(1011, "write fail"); } catch {} }
    });
    server.addEventListener("close", async () => {
      try { await writer.close(); } catch {}
      try { socket.close(); } catch {}
    });
    (async () => {
      try {
        while (true) {
          const { done, value } = await reader.read();
          if (done) break;
          server.send(value);
        }
      } catch {}
      try { server.close(); } catch {}
    })();
    return new Response(null, { status: 101, webSocket: client });
  },
};"#;

pub fn copy_to_clipboard(text: &str) -> Result<(), String> {
    if cfg!(windows) {
        let mut child = Command::new("cmd")
            .args(["/C", "clip"])
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
        }
        let _ = child.wait();
        return Ok(());
    }
    for (bin, args) in [
        ("wl-copy", &[][..]),
        ("xclip", &["-selection", "clipboard"][..]),
        ("xsel", &["--clipboard", "--input"][..]),
    ] {
        if let Ok(mut child) = Command::new(bin)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            if child.wait().map(|s| s.success()).unwrap_or(false) {
                return Ok(());
            }
        }
    }
    Err("Не найдена утилита буфера обмена (wl-copy / xclip)".into())
}

pub fn open_url(url: &str) {
    if cfg!(windows) {
        let _ = Command::new("cmd").args(["/C", "start", "", url]).spawn();
    } else {
        let _ = Command::new("xdg-open")
            .arg(url)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

pub fn pick_open_file(title: &str, filter: &str) -> Option<String> {
    if cfg!(windows) {
        return None;
    }
    if let Ok(out) = Command::new("zenity")
        .args(["--file-selection", "--title", title, "--file-filter", filter])
        .output()
    {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return Some(s);
            }
        }
        return None;
    }
    if let Ok(out) = Command::new("kdialog")
        .args(["--getopenfilename", ".", filter, "--title", title])
        .output()
    {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    None
}

pub fn pick_save_file(title: &str, default_name: &str) -> Option<String> {
    if cfg!(windows) {
        return None;
    }
    if let Ok(out) = Command::new("zenity")
        .args([
            "--file-selection",
            "--save",
            "--confirm-overwrite",
            "--title",
            title,
            "--filename",
            default_name,
        ])
        .output()
    {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    None
}
