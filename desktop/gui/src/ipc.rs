//! Client of core/cmd/bypassd: one JSON line per request. Keep in sync with its Request/Response.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::Duration;

const ADDR: &str = "127.0.0.1:47811";

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct Request {
    pub token: String,
    pub cmd: String,
    pub tun: bool,
    pub dpi: bool,
    pub tgws: bool,
    pub force: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub conf: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub service: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    pub enabled: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub warp_type: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub warp_dns: String,
    pub warp_ipv6: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings: Option<Settings>,
}

fn default_true() -> bool {
    true
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct Settings {
    pub routing_mode: String,
    pub filter_mode: String,
    pub blacklist_domains: String,
    pub whitelist_domains: String,
    pub enable_tun: bool,
    pub enable_awg: bool,
    pub awg_auto_select: bool,
    pub awg_check_loc: bool,
    pub auto_pause_conflicts: bool,
    pub enable_doh: bool,
    pub doh_endpoints: String,
    pub enable_supercell_dns: bool,
    pub enable_ai: bool,
    pub ai_svc_chatgpt: bool,
    pub ai_svc_claude: bool,
    pub ai_svc_gemini: bool,
    pub ai_svc_others: bool,
    #[serde(default = "default_true")]
    pub ai_svc_apps: bool,
    pub ai_custom_domains: String,
    pub ai_dns_mode: String,
    pub ai_dns_provider: String,
    pub ai_plain_first: bool,
    pub ai_quic_drop: bool,
    pub ai_fallback_awg: bool,
    pub ai_route_awg: bool,
    pub enable_dpi: bool,
    pub dpi_addr: String,
    pub dpi_preset_or_args: String,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub dpi_network_cache: HashMap<String, String>,
    pub dpi_yt_domains: String,
    pub dpi_dc_domains: String,
    pub dpi_extra_domains: String,
    pub enable_tgws: bool,
    pub tgws_addr: String,
    pub tgws_cf_workers: String,
    pub ext_socks_addr: String,
    pub ext_socks_mode: String,
    pub selected_profile: String,
    pub flow_log_enabled: bool,
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct ProfileMeta {
    pub name: String,
    pub endpoint: String,
    pub awg_version: String,
    pub mtu: i32,
    pub ping_ms: i32,
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct Status {
    pub running: bool,
    pub elevated: bool,
    pub version: String,
    pub tun: bool,
    pub dpi: bool,
    pub tgws: bool,
    pub awg: bool,
    pub doh: bool,
    pub dpi_addr: String,
    pub dpi_preset: String,
    pub tgws_link: String,
    pub ai_dns: String,
    pub profile_name: String,
    pub endpoint: String,
    pub exit_loc: String,
    pub net_key: String,
    pub paused_services: Vec<String>,
    pub engine_info: String,
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct Conflict {
    pub id: String,
    pub name: String,
    pub details: Vec<String>,
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct DpiPreset {
    pub id: String,
    pub title: String,
    pub description: String,
    pub args: String,
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct Response {
    pub ok: bool,
    pub error: String,
    pub message: String,
    pub status: Status,
    pub settings: Option<Settings>,
    pub profiles: Vec<ProfileMeta>,
    pub text: String,
    pub log: Option<serde_json::Value>,
    pub data: Option<serde_json::Value>,
    pub conflicts: Vec<Conflict>,
    pub paused_services: Vec<String>,
}

fn token_path() -> Option<PathBuf> {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    if let Some(p) = env("BYPASS_TOKEN_FILE") {
        return Some(p);
    }
    if cfg!(windows) {
        // An elevated daemon keeps its token in Program Files.
        let admin = env("ProgramFiles")?.join(r"BypassTunnel\data\token");
        if std::fs::File::open(&admin).is_ok() {
            return Some(admin);
        }
        return Some(env("APPDATA")?.join("bypass-tunnel").join("token"));
    }
    let root = PathBuf::from("/run/bypass-tunnel.token");
    if std::fs::File::open(&root).is_ok() {
        return Some(root);
    }
    if let Some(dir) = env("XDG_RUNTIME_DIR") {
        let p = dir.join("bypass-tunnel.token");
        if p.exists() {
            return Some(p);
        }
    }
    let config = env("XDG_CONFIG_HOME").or_else(|| Some(env("HOME")?.join(".config")))?;
    Some(config.join("bypass-tunnel/token"))
}

pub fn call(mut request: Request) -> Result<Response, String> {
    let offline = |_| "Демон не запущен".to_string();
    let path = token_path().ok_or("Не найден каталог настроек")?;
    request.token = std::fs::read_to_string(path).map_err(offline)?.trim().to_string();
    let mut stream = TcpStream::connect(ADDR).map_err(offline)?;
    stream.set_read_timeout(Some(Duration::from_secs(90))).map_err(|e| e.to_string())?;
    let mut line = serde_json::to_string(&request).map_err(|e| e.to_string())?;
    line.push('\n');
    stream.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).map_err(|e| e.to_string())?;
    serde_json::from_str(&reply).map_err(|e| e.to_string())
}
