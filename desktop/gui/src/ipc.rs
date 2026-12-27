//! Client of core/cmd/bypassd: one JSON line per request. Keep in sync with its Request/Response.
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::Duration;

const ADDR: &str = "127.0.0.1:47811";

#[derive(Serialize, Default)]
pub struct Request {
    pub token: String,
    pub cmd: String,
    pub tun: bool,
    pub dpi: bool,
    pub tgws: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub conf: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Status {
    pub running: bool,
    pub tun: bool,
    pub dpi: bool,
    pub tgws: bool,
    pub awg: bool,
    pub tgws_link: String,
}

#[derive(Deserialize)]
#[serde(default)]
#[derive(Default)]
pub struct Response {
    pub ok: bool,
    pub error: String,
    pub status: Status,
    pub conflicts: Vec<Conflict>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Conflict {
    pub id: String,
    pub name: String,
    pub details: Vec<String>,
}

fn token_path() -> Option<PathBuf> {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    if let Some(p) = env("BYPASS_TOKEN_FILE") {
        return Some(p);
    }
    if cfg!(windows) {
        return Some(env("APPDATA")?.join("bypass-tunnel").join("token"));
    }
    let root = PathBuf::from("/run/bypass-tunnel.token");
    if std::fs::File::open(&root).is_ok() {
        return Some(root);
    }
    if let Some(dir) = env("XDG_RUNTIME_DIR") {
        return Some(dir.join("bypass-tunnel.token"));
    }
    let config = env("XDG_CONFIG_HOME").or_else(|| Some(env("HOME")?.join(".config")))?;
    Some(config.join("bypass-tunnel/token"))
}

pub fn call(mut request: Request) -> Result<Response, String> {
    let offline = |_| "Демон не запущен: bypassd serve".to_string();
    let path = token_path().ok_or("Не найден каталог настроек")?;
    request.token = std::fs::read_to_string(path).map_err(offline)?.trim().to_string();
    let mut stream = TcpStream::connect(ADDR).map_err(offline)?;
    stream.set_read_timeout(Some(Duration::from_secs(30))).map_err(|e| e.to_string())?;
    let mut line = serde_json::to_string(&request).map_err(|e| e.to_string())?;
    line.push('\n');
    stream.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).map_err(|e| e.to_string())?;
    serde_json::from_str(&reply).map_err(|e| e.to_string())
}
