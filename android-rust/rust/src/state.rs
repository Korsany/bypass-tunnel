use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

pub const APP_VERSION: &str = match option_env!("BYPASS_APP_VERSION") {
    Some(v) => v,
    None => "1.5.1-rust",
};

pub const DEFAULT_DOH: &str =
    "https://1.1.1.1/dns-query,https://1.0.0.1/dns-query,https://cloudflare-dns.com/dns-query,https://dns.google/dns-query";
pub const DEFAULT_BLACKLIST: &str = "*.ru, *.su, *.рф, donationalerts.com";
pub const DEFAULT_YT: &str =
    "youtube.com, youtu.be, ytimg.com, googlevideo.com, youtubei.googleapis.com, youtube.googleapis.com, youtube-nocookie.com, ggpht.com";
pub const DEFAULT_DC: &str =
    "discord.com, discordapp.com, discordapp.net, discord.gg, discord.media, discordcdn.com, discord.co, discordstatus.com, dis.gd";

const AI_CHATGPT: &str =
    "openai.com, chatgpt.com, oaistatic.com, oaiusercontent.com, oaistatsig.com, chatgpt.livekit.cloud, cdn.openaimerge.com";
const AI_CLAUDE: &str =
    "claude.ai, anthropic.com, claudeusercontent.com, claude.site, platform.claude.com";
const AI_GEMINI: &str =
    "gemini.google.com, bard.google.com, gemini.google, gemini.gstatic.com, geminiweb-pa.clients6.google.com, aistudio.google.com, ai.studio, generativelanguage.googleapis.com, ai.google.dev, makersuite.google.com, alkalimakersuite-pa.clients6.google.com, aisandbox-pa.googleapis.com, aisandbox-pa-webchannel.clients6.google.com, waa-pa.clients6.google.com, notebook.google.com, notebook.google, notebooklm.google.com, notebooklm.google, notebooklm-pa.googleapis.com, flow.google.com, jules.google.com, labs.google, flowmusic.app, flowmusic.google, producer.ai, robinfrontend-pa.googleapis.com, proactivebackend-pa.googleapis.com, geller-pa.googleapis.com";
const AI_OTHERS: &str =
    "perplexity.ai, x.ai, grok.com, z.ai, kimi.com, copilot.microsoft.com, openrouter.ai, huggingface.co, hf.co";
const AI_APPS: &str =
    "antigravity.google, antigravity-unleash.goog, cloudcode-pa.googleapis.com, daily-cloudcode-pa.googleapis.com, aicode.googleapis.com, businessaicode.googleapis.com, feedback-pa.googleapis.com, firebaselogging-pa.googleapis.com, githubcopilot.com, cursor.com, cursor.sh, cursorapi.com, opencode.ai, windsurf.com, codeium.com, v0.dev";
const DEFAULT_AI_PKGS: &str =
    "com.openai.chatgpt, com.anthropic.claude, com.google.android.apps.bard, ai.perplexity.app.android, ai.x.grok";

fn t() -> bool {
    true
}
fn smart() -> String {
    "smart".into()
}
fn bl() -> String {
    "blacklist".into()
}
fn def_bl() -> String {
    DEFAULT_BLACKLIST.into()
}
fn def_doh() -> String {
    DEFAULT_DOH.into()
}
fn def_ai_mode() -> String {
    "auto".into()
}
fn def_ai_pkgs() -> String {
    DEFAULT_AI_PKGS.into()
}
fn def_dpi_addr() -> String {
    "127.0.0.1:1080".into()
}
fn def_dpi_preset() -> String {
    "auto_chain".into()
}
fn def_yt() -> String {
    DEFAULT_YT.into()
}
fn def_dc() -> String {
    DEFAULT_DC.into()
}
fn def_tg_addr() -> String {
    "127.0.0.1:1443".into()
}
fn def_off() -> String {
    "off".into()
}
fn def_dpi_sni() -> String {
    "www.gosuslugi.ru".into()
}
fn def_dpi_timeout() -> u32 {
    5000
}
fn def_dpi_max_checks() -> u32 {
    20
}
fn def_dpi_target() -> String {
    "all".into()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DpiStrategy {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub args: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DpiDomainBlock {
    pub id: String,
    pub name: String,
    #[serde(default = "t")]
    pub enabled: bool,
    #[serde(default)]
    pub domains: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DpiGenSettings {
    #[serde(default = "def_dpi_sni")]
    pub sni: String,
    #[serde(default = "def_dpi_timeout")]
    pub timeout_ms: u32,
    #[serde(default = "def_dpi_max_checks")]
    pub max_checks: u32,
    #[serde(default = "t")]
    pub stop_on_100: bool,
    #[serde(default = "t")]
    pub use_fake: bool,
    #[serde(default = "t")]
    pub use_split: bool,
    #[serde(default = "t")]
    pub use_disorder: bool,
    #[serde(default = "t")]
    pub use_oob: bool,
    #[serde(default = "t")]
    pub use_tlsrec: bool,
    #[serde(default = "t")]
    pub use_chains: bool,
}

impl Default for DpiGenSettings {
    fn default() -> Self {
        Self {
            sni: def_dpi_sni(),
            timeout_ms: def_dpi_timeout(),
            max_checks: def_dpi_max_checks(),
            stop_on_100: true,
            use_fake: true,
            use_split: true,
            use_disorder: true,
            use_oob: true,
            use_tlsrec: true,
            use_chains: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(default = "smart")]
    pub routing_mode: String,
    #[serde(default = "bl")]
    pub filter_mode: String,
    #[serde(default = "def_bl")]
    pub blacklist_domains: String,
    pub blacklist_apps: String,
    pub whitelist_domains: String,
    pub whitelist_apps: String,
    #[serde(default = "t")]
    pub bypass_lan: bool,
    #[serde(default = "t")]
    pub enable_awg: bool,
    #[serde(default = "t")]
    pub awg_auto_select: bool,
    pub awg_check_loc: bool,
    #[serde(default = "t")]
    pub enable_doh: bool,
    #[serde(default = "def_doh")]
    pub doh_endpoints: String,
    #[serde(default = "t")]
    pub enable_supercell_dns: bool,
    #[serde(default = "t")]
    pub enable_ai: bool,
    #[serde(default = "t")]
    pub ai_svc_chatgpt: bool,
    #[serde(default = "t")]
    pub ai_svc_claude: bool,
    #[serde(default = "t")]
    pub ai_svc_gemini: bool,
    #[serde(default = "t")]
    pub ai_svc_others: bool,
    #[serde(default = "t")]
    pub ai_svc_apps: bool,
    pub ai_custom_domains: String,
    #[serde(default = "def_ai_pkgs")]
    pub ai_apps: String,
    #[serde(default = "def_ai_mode")]
    pub ai_dns_mode: String,
    pub ai_dns_provider: String,
    #[serde(default = "t")]
    pub ai_plain_first: bool,
    #[serde(default = "t")]
    pub ai_quic_drop: bool,
    #[serde(default = "t")]
    pub ai_fallback_awg: bool,
    #[serde(default = "t")]
    pub ai_route_awg: bool,
    pub enable_dpi: bool,
    #[serde(default = "def_dpi_addr")]
    pub dpi_addr: String,
    #[serde(default = "def_dpi_preset")]
    pub dpi_preset_or_args: String,
    #[serde(default = "def_dpi_preset")]
    pub dpi_selected_strategy: String,
    pub dpi_saved_fallback_args: String,
    pub dpi_user_strategies: Vec<DpiStrategy>,
    #[serde(default = "t")]
    pub dpi_yt_enabled: bool,
    #[serde(default = "t")]
    pub dpi_dc_enabled: bool,
    #[serde(default = "def_yt")]
    pub dpi_yt_domains: String,
    #[serde(default = "def_dc")]
    pub dpi_dc_domains: String,
    pub dpi_extra_domains: String,
    pub dpi_custom_blocks: Vec<DpiDomainBlock>,
    pub dpi_gen: DpiGenSettings,
    #[serde(default = "def_dpi_target")]
    pub dpi_target_block: String,
    pub enable_tgws: bool,
    #[serde(default = "def_tg_addr")]
    pub tgws_addr: String,
    pub tgws_cf_workers: String,
    pub ext_socks_addr: String,
    #[serde(default = "def_off")]
    pub ext_socks_mode: String,
    pub selected_profile: String,
    #[serde(default = "t")]
    pub flow_log_enabled: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            routing_mode: smart(),
            filter_mode: bl(),
            blacklist_domains: def_bl(),
            blacklist_apps: String::new(),
            whitelist_domains: String::new(),
            whitelist_apps: String::new(),
            bypass_lan: true,
            enable_awg: true,
            awg_auto_select: true,
            awg_check_loc: false,
            enable_doh: true,
            doh_endpoints: def_doh(),
            enable_supercell_dns: true,
            enable_ai: true,
            ai_svc_chatgpt: true,
            ai_svc_claude: true,
            ai_svc_gemini: true,
            ai_svc_others: true,
            ai_svc_apps: true,
            ai_custom_domains: String::new(),
            ai_apps: def_ai_pkgs(),
            ai_dns_mode: def_ai_mode(),
            ai_dns_provider: String::new(),
            ai_plain_first: true,
            ai_quic_drop: true,
            ai_fallback_awg: true,
            ai_route_awg: true,
            enable_dpi: false,
            dpi_addr: def_dpi_addr(),
            dpi_preset_or_args: def_dpi_preset(),
            dpi_selected_strategy: def_dpi_preset(),
            dpi_saved_fallback_args: String::new(),
            dpi_user_strategies: Vec::new(),
            dpi_yt_enabled: true,
            dpi_dc_enabled: true,
            dpi_yt_domains: def_yt(),
            dpi_dc_domains: def_dc(),
            dpi_extra_domains: String::new(),
            dpi_custom_blocks: Vec::new(),
            dpi_gen: DpiGenSettings::default(),
            dpi_target_block: def_dpi_target(),
            enable_tgws: false,
            tgws_addr: def_tg_addr(),
            tgws_cf_workers: String::new(),
            ext_socks_addr: String::new(),
            ext_socks_mode: def_off(),
            selected_profile: String::new(),
            flow_log_enabled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileMeta {
    pub name: String,
    pub endpoint: String,
    pub awg_version: String,
    pub mtu: u32,
}

pub fn split_entries(raw: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for part in raw.split(|c: char| matches!(c, ',' | ';' | '\n' | '\r' | ' ' | '\t')) {
        let s = part.trim();
        if !s.is_empty() && seen.insert(s.to_string()) {
            out.push(s.to_string());
        }
    }
    out
}

impl Settings {
    pub fn effective_ai_domains(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut push = |raw: &str| {
            for item in split_entries(raw) {
                if seen.insert(item.clone()) {
                    out.push(item);
                }
            }
        };
        if self.ai_svc_chatgpt {
            push(AI_CHATGPT);
        }
        if self.ai_svc_claude {
            push(AI_CLAUDE);
        }
        if self.ai_svc_gemini {
            push(AI_GEMINI);
        }
        if self.ai_svc_others {
            push(AI_OTHERS);
        }
        if self.ai_svc_apps {
            push(AI_APPS);
        }
        push(&self.ai_custom_domains);
        out
    }

    pub fn build_policy_json(&self, base_json: &str) -> String {
        let mut obj: Value = serde_json::from_str(base_json).unwrap_or_else(|_| json!({}));
        let Some(map) = obj.as_object_mut() else {
            return base_json.to_string();
        };

        let fm = if self.filter_mode == "whitelist" {
            "whitelist"
        } else {
            "blacklist"
        };
        map.insert("filter_mode".into(), json!(fm));
        map.insert(
            "blacklist".into(),
            json!({
                "domains": split_entries(&self.blacklist_domains),
                "apps": split_entries(&self.blacklist_apps),
            }),
        );
        map.insert(
            "whitelist".into(),
            json!({
                "domains": split_entries(&self.whitelist_domains),
                "apps": split_entries(&self.whitelist_apps),
            }),
        );
        map.insert("ai_enabled".into(), json!(self.enable_ai));
        map.insert("ai_quic_drop".into(), json!(self.ai_quic_drop));
        map.insert("ai_fallback_awg".into(), json!(self.ai_fallback_awg));
        map.insert("ai_route_awg".into(), json!(self.ai_route_awg));
        map.insert("ai_apps_awg".into(), json!(true));
        map.insert("supercell_enabled".into(), json!(self.enable_supercell_dns));
        map.insert(
            "ai".into(),
            json!({
                "domains": self.effective_ai_domains(),
                "apps": split_entries(&self.ai_apps),
            }),
        );

        let yt = split_entries(DEFAULT_YT);
        let dc = split_entries(DEFAULT_DC);
        if let Some(services) = map.get_mut("services").and_then(|v| v.as_array_mut()) {
            for svc in services.iter_mut() {
                let is_yt = svc.get("id").and_then(|x| x.as_str()) == Some("youtube");
                let is_dc = svc.get("id").and_then(|x| x.as_str()) == Some("discord");
                if is_yt {
                    svc["domains"] = json!(yt);
                    if self.enable_dpi && self.dpi_yt_enabled {
                        svc["action"] = json!("dpi");
                    } else if self.enable_dpi && !self.dpi_yt_enabled && self.routing_mode == "dpi_only" {
                        svc["action"] = json!("direct");
                    }
                } else if is_dc {
                    svc["domains"] = json!(dc);
                    if self.enable_dpi && self.dpi_dc_enabled {
                        svc["action"] = json!("dpi");
                    } else if self.enable_dpi && !self.dpi_dc_enabled && self.routing_mode == "dpi_only" {
                        svc["action"] = json!("direct");
                    }
                }
            }
        }

        let extra = split_entries(&self.dpi_extra_domains);
        let mut custom_dpi: Vec<String> = Vec::new();
        for pat in extra {
            custom_dpi.push(pat);
        }
        for blk in &self.dpi_custom_blocks {
            if blk.enabled {
                for pat in &blk.domains {
                    let clean = pat.trim();
                    if !clean.is_empty() {
                        custom_dpi.push(clean.to_string());
                    }
                }
            }
        }
        if !custom_dpi.is_empty() {
            let action = if self.enable_dpi { "dpi" } else { "awg" };
            let entry = map.entry("custom").or_insert_with(|| json!([]));
            if let Some(arr) = entry.as_array_mut() {
                let mut seen = HashSet::new();
                for pat in custom_dpi {
                    if seen.insert(pat.clone()) {
                        arr.push(json!({ "pattern": pat, "kind": "domain", "action": action }));
                    }
                }
            }
        }
        serde_json::to_string(&obj).unwrap_or_else(|_| base_json.to_string())
    }
}

pub fn parse_profile_meta(name: &str, conf: &str) -> ProfileMeta {
    let mut endpoint = String::new();
    let mut mtu: u32 = 1280;
    let mut has_awg1 = false;
    let mut has_awg2 = false;
    for raw in conf.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            match key.as_str() {
                "endpoint" if endpoint.is_empty() => endpoint = val.to_string(),
                "mtu" => {
                    if let Ok(m) = val.parse::<u32>() {
                        mtu = m;
                    }
                }
                "jc" | "jmin" | "jmax" | "s1" | "s2" | "h1" | "h2" | "h3" | "h4" => has_awg1 = true,
                "s3" | "s4" | "i1" | "i2" | "i3" | "i4" | "i5" => has_awg2 = true,
                _ => {}
            }
        }
    }
    let awg_version = if has_awg2 {
        "2.0"
    } else if has_awg1 {
        "1.0"
    } else {
        "WG"
    };
    ProfileMeta {
        name: name.to_string(),
        endpoint,
        awg_version: awg_version.into(),
        mtu,
    }
}

pub struct AppStore {
    pub data_dir: PathBuf,
    pub settings: Settings,
}

impl AppStore {
    pub fn load(data_dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(data_dir.join("profiles"));
        let mut settings = fs::read_to_string(data_dir.join("settings.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<Settings>(&s).ok())
            .unwrap_or_default();

        // Migrate legacy raw args into a user strategy once.
        let legacy = settings.dpi_preset_or_args.trim().to_string();
        if settings.dpi_selected_strategy.trim().is_empty() {
            settings.dpi_selected_strategy = if legacy.is_empty() {
                "auto_chain".into()
            } else {
                legacy.clone()
            };
        }
        if (legacy.starts_with('-') || legacy.contains(' '))
            && !settings.dpi_user_strategies.iter().any(|u| u.args.trim() == legacy)
            && settings.dpi_selected_strategy == "auto_chain"
        {
            let id = format!("user_{}", now_millis());
            settings.dpi_user_strategies.push(DpiStrategy {
                id: id.clone(),
                name: "Моя стратегия".into(),
                description: "Перенесено из старых настроек".into(),
                args: legacy.clone(),
            });
            settings.dpi_selected_strategy = id;
            settings.dpi_saved_fallback_args = legacy;
        }
        // Normalize extra domains to vertical line-separated form.
        if !settings.dpi_extra_domains.is_empty() && settings.dpi_extra_domains.contains(',') {
            settings.dpi_extra_domains = split_entries(&settings.dpi_extra_domains).join("\n");
        }
        // Keep built-in read-only domain strings canonical.
        settings.dpi_yt_domains = DEFAULT_YT.into();
        settings.dpi_dc_domains = DEFAULT_DC.into();
        if settings.dpi_gen.timeout_ms < 1500 {
            settings.dpi_gen.timeout_ms = 5000;
        }
        if settings.dpi_gen.max_checks == 0 {
            settings.dpi_gen.max_checks = 20;
        }
        let mut store = Self { data_dir, settings };
        // A built-in removed by an app update must not stay selected.
        let sel = store.settings.selected_profile.clone();
        if !sel.is_empty() && store.read_profile(&sel).is_err() {
            store.settings.selected_profile = store.list_profiles().first().map(|p| p.name.clone()).unwrap_or_default();
        }
        store
    }

    pub fn save_settings(&self) -> Result<(), String> {
        let data = serde_json::to_string_pretty(&self.settings).map_err(|e| e.to_string())?;
        fs::write(self.data_dir.join("settings.json"), data).map_err(|e| e.to_string())
    }

    pub fn profiles_dir(&self) -> PathBuf {
        self.data_dir.join("profiles")
    }

    /// Read-only profiles shipped in the APK (filled by ProfileMigration.java).
    pub fn builtin_dir(&self) -> PathBuf {
        self.data_dir.join("builtin")
    }

    pub fn sanitize_name(name: &str) -> String {
        let base = Path::new(name)
            .file_name()
            .and_then(|x| x.to_str())
            .unwrap_or("profile.conf");
        let clean: String = base
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | ' '))
            .collect();
        let trimmed = clean.trim();
        if trimmed.is_empty() {
            "profile.conf".into()
        } else if trimmed.ends_with(".conf") {
            trimmed.into()
        } else {
            format!("{trimmed}.conf")
        }
    }

    pub fn list_profiles(&self) -> Vec<ProfileMeta> {
        let mut out: Vec<ProfileMeta> = Vec::new();
        // User files first: on a name clash the user's profile wins.
        for dir in [self.profiles_dir(), self.builtin_dir()] {
            let Ok(entries) = fs::read_dir(dir) else { continue };
            for e in entries.flatten() {
                let p = e.path();
                if p.extension().and_then(|x| x.to_str()) != Some("conf") {
                    continue;
                }
                let name = p.file_name().and_then(|x| x.to_str()).unwrap_or_default().to_string();
                if out.iter().any(|m| m.name == name) {
                    continue;
                }
                let conf = fs::read_to_string(&p).unwrap_or_default();
                out.push(parse_profile_meta(&name, &conf));
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    pub fn read_profile(&self, name: &str) -> Result<String, String> {
        let safe = Self::sanitize_name(name);
        fs::read_to_string(self.profiles_dir().join(&safe))
            .or_else(|_| fs::read_to_string(self.builtin_dir().join(&safe)))
            .map_err(|e| e.to_string())
    }

    pub fn save_profile(&mut self, name: &str, content: &str) -> Result<String, String> {
        let safe = Self::sanitize_name(name);
        if !content.contains("[Interface]") || !content.contains("[Peer]") {
            return Err("Некорректный .conf: нужны секции [Interface] и [Peer]".into());
        }
        // A built-in name is never shadowed: identical text is a no-op, edits become "_my".
        let mut safe = safe;
        if let Ok(base) = fs::read_to_string(self.builtin_dir().join(&safe)) {
            if !self.profiles_dir().join(&safe).exists() {
                if base.replace('\r', "").trim() == content.replace('\r', "").trim() {
                    return Ok(safe);
                }
                let stem = safe.trim_end_matches(".conf").to_string();
                safe = format!("{stem}_my.conf");
                let mut i = 2;
                while self.profiles_dir().join(&safe).exists() {
                    safe = format!("{stem}_my{i}.conf");
                    i += 1;
                }
            }
        }
        fs::write(self.profiles_dir().join(&safe), content).map_err(|e| e.to_string())?;
        if self.settings.selected_profile.is_empty() {
            self.settings.selected_profile = safe.clone();
            let _ = self.save_settings();
        }
        Ok(safe)
    }

    pub fn delete_profile(&mut self, name: &str) -> Result<(), String> {
        let safe = Self::sanitize_name(name);
        let own = self.profiles_dir().join(&safe);
        if !own.exists() && self.builtin_dir().join(&safe).exists() {
            return Err("Встроенный профиль удалить нельзя".into());
        }
        let _ = fs::remove_file(own);
        if self.settings.selected_profile == safe {
            self.settings.selected_profile = self
                .list_profiles()
                .first()
                .map(|p| p.name.clone())
                .unwrap_or_default();
            let _ = self.save_settings();
        }
        Ok(())
    }
}

pub fn now_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

pub fn normalize_domain(raw: &str) -> Option<String> {
    let mut s = raw.trim().to_ascii_lowercase();
    if let Some(rest) = s.strip_prefix("https://") {
        s = rest.to_string();
    } else if let Some(rest) = s.strip_prefix("http://") {
        s = rest.to_string();
    }
    if let Some((host, _)) = s.split_once('/') {
        s = host.to_string();
    }
    let s = s.trim_matches(|c: char| c.is_whitespace() || c == ',' || c == ';');
    if s.is_empty() || s.contains(' ') {
        return None;
    }
    Some(s.to_string())
}

#[cfg(test)]
mod builtin_tests {
    use super::*;

    #[test]
    fn builtins_are_read_only() {
        let dir = std::env::temp_dir().join(format!("bt-builtin-{}", now_millis()));
        fs::create_dir_all(dir.join("builtin")).unwrap();
        let base = "[Interface]\n[Peer]\n";
        fs::write(dir.join("builtin/a.conf"), base).unwrap();
        let mut s = AppStore::load(dir.clone());
        assert_eq!(s.list_profiles().len(), 1);
        assert!(s.delete_profile("a.conf").is_err());
        assert_eq!(s.save_profile("a.conf", base).unwrap(), "a.conf");
        assert_eq!(s.list_profiles().len(), 1);
        assert_eq!(s.save_profile("a.conf", "[Interface]\nx\n[Peer]\n").unwrap(), "a_my.conf");
        assert_eq!(s.read_profile("a.conf").unwrap(), base);
        assert_eq!(s.save_profile("Дом", base).unwrap(), "Дом.conf");
        s.delete_profile("a_my.conf").unwrap();
        assert_eq!(s.list_profiles().len(), 2);
        fs::remove_dir_all(dir).unwrap();
    }
}
