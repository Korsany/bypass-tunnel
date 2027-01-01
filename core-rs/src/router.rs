//! Port of core/pkg/router/router.go. Behaviour and JSON must match Go.

use serde::{Deserialize, Serialize};
use std::net::IpAddr;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Action {
    #[default]
    Empty,
    Direct,
    Dpi,
    Tgws,
    Awg,
    Block,
    Other(String),
}

impl Action {
    pub fn as_str(&self) -> &str {
        match self {
            Action::Empty => "",
            Action::Direct => "direct",
            Action::Dpi => "dpi",
            Action::Tgws => "tgws",
            Action::Awg => "awg",
            Action::Block => "block",
            Action::Other(s) => s.as_str(),
        }
    }

    pub fn from_raw(s: &str) -> Self {
        match s {
            "" => Action::Empty,
            "direct" => Action::Direct,
            "dpi" => Action::Dpi,
            "tgws" => Action::Tgws,
            "awg" => Action::Awg,
            "block" => Action::Block,
            other => Action::Other(other.to_string()),
        }
    }
}

impl Serialize for Action {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Action {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let opt = Option::<String>::deserialize(d)?;
        Ok(match opt {
            Some(v) => Action::from_raw(&v),
            None => Action::Empty,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceRule {
    #[serde(default, deserialize_with = "null_string")]
    pub id: String,
    #[serde(default, deserialize_with = "null_string")]
    pub title: String,
    #[serde(default, deserialize_with = "null_bool")]
    pub enabled: bool,
    #[serde(default)]
    pub action: Action,
    #[serde(default)]
    pub domains: Option<Vec<String>>,
    #[serde(default)]
    pub cidrs: Option<Vec<String>>,
    #[serde(default)]
    pub apps: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomRule {
    #[serde(default, deserialize_with = "null_string")]
    pub pattern: String,
    #[serde(default, deserialize_with = "null_string")]
    pub kind: String,
    #[serde(default)]
    pub action: Action,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum FilterMode {
    #[default]
    Empty,
    Blacklist,
    Whitelist,
    Other(String),
}

impl FilterMode {
    pub fn as_str(&self) -> &str {
        match self {
            FilterMode::Empty => "",
            FilterMode::Blacklist => "blacklist",
            FilterMode::Whitelist => "whitelist",
            FilterMode::Other(s) => s.as_str(),
        }
    }

    pub fn from_raw(s: &str) -> Self {
        match s {
            "" => FilterMode::Empty,
            "blacklist" => FilterMode::Blacklist,
            "whitelist" => FilterMode::Whitelist,
            other => FilterMode::Other(other.to_string()),
        }
    }
}

impl Serialize for FilterMode {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for FilterMode {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let opt = Option::<String>::deserialize(d)?;
        Ok(match opt {
            Some(v) => FilterMode::from_raw(&v),
            None => FilterMode::Empty,
        })
    }
}

fn null_string<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}

fn null_bool<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(Option::<bool>::deserialize(d)?.unwrap_or(false))
}

fn null_list_group<'de, D: serde::Deserializer<'de>>(d: D) -> Result<ListGroup, D::Error> {
    Ok(Option::<ListGroup>::deserialize(d)?.unwrap_or_default())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListGroup {
    #[serde(default)]
    pub apps: Option<Vec<String>>,
    #[serde(default)]
    pub domains: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cidrs: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowCaps {
    #[serde(default)]
    pub awg_enabled: bool,
    #[serde(default)]
    pub dpi_enabled: bool,
    #[serde(default)]
    pub doh_enabled: bool,
    #[serde(default)]
    pub ai_dns_failed: bool,
    #[serde(default)]
    pub supercell_dns_failed: bool,
    #[serde(default)]
    pub github_route: Action,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decision {
    pub action: Action,
    pub reason: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub use_ai_dns: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    #[serde(default, deserialize_with = "null_string")]
    pub mode: String,
    #[serde(default)]
    pub default_action: Action,
    #[serde(default, skip_serializing_if = "is_empty_filter")]
    pub filter_mode: FilterMode,
    #[serde(default, deserialize_with = "null_list_group")]
    pub ai: ListGroup,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_quic_drop: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_fallback_awg: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_apps_awg: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_route_awg: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supercell_enabled: Option<bool>,
    #[serde(default, deserialize_with = "null_list_group")]
    pub blacklist: ListGroup,
    #[serde(default, deserialize_with = "null_list_group")]
    pub whitelist: ListGroup,
    #[serde(default, deserialize_with = "null_vec_service")]
    pub services: Option<Vec<ServiceRule>>,
    #[serde(default, deserialize_with = "null_vec_custom")]
    pub custom: Option<Vec<CustomRule>>,
}

fn null_vec_service<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Vec<ServiceRule>>, D::Error> {
    let opt = Option::<Vec<Option<ServiceRule>>>::deserialize(d)?;
    Ok(opt.map(|v| v.into_iter().map(Option::unwrap_or_default).collect()))
}

fn null_vec_custom<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Vec<CustomRule>>, D::Error> {
    let opt = Option::<Vec<Option<CustomRule>>>::deserialize(d)?;
    Ok(opt.map(|v| v.into_iter().map(Option::unwrap_or_default).collect()))
}

fn is_empty_filter(f: &FilterMode) -> bool {
    *f == FilterMode::Empty
}

fn slice(opt: &Option<Vec<String>>) -> &[String] {
    opt.as_deref().unwrap_or(&[])
}

const REQUIRED_AI_DOMAINS: &[&str] = &[
    "gemini.google.com",
    "robinfrontend-pa.googleapis.com",
    "geller-pa.googleapis.com",
    "proactivebackend-pa.googleapis.com",
];

const SUPERCELL_DOMAINS: &[&str] = &[
    "supercell.com",
    "supercell.net",
    "supercellid.com",
    "supercellgames.com",
    "supercellstore.com",
    "supercellcreators.com",
    "brawlstars.com",
    "brawlstarsgame.com",
    "clashofclans.com",
    "clash.com",
    "clashroyale.com",
    "clashroyaleapp.com",
    "hayday.com",
    "haydaygame.com",
    "squadbusters.com",
    "boombeach.com",
    "mo.co",
    "clashmini.com",
];

const GITHUB_DOMAINS: &[&str] = &[
    "github.com",
    "githubusercontent.com",
    "githubassets.com",
    "github.io",
    "githubstatus.com",
    "ghcr.io",
    "git.io",
];

fn owned(items: &[&str]) -> Option<Vec<String>> {
    Some(items.iter().map(|s| (*s).to_string()).collect())
}

pub fn default_policy(mode: &str) -> Policy {
    let mut p = Policy {
        mode: mode.to_string(),
        default_action: Action::Awg,
        filter_mode: FilterMode::Blacklist,
        ai: ListGroup {
            domains: owned(&[
                "openai.com", "chatgpt.com", "oaistatic.com", "oaiusercontent.com", "oaistatsig.com",
                "chatgpt.livekit.cloud", "cdn.openaimerge.com",
                "claude.ai", "anthropic.com", "claudeusercontent.com", "claude.site", "platform.claude.com",
                "gemini.google.com", "bard.google.com", "gemini.google", "gemini.gstatic.com",
                "geminiweb-pa.clients6.google.com",
                "aistudio.google.com", "ai.studio", "generativelanguage.googleapis.com",
                "ai.google.dev", "makersuite.google.com",
                "alkalimakersuite-pa.clients6.google.com",
                "aisandbox-pa.googleapis.com", "aisandbox-pa-webchannel.clients6.google.com",
                "waa-pa.clients6.google.com",
                "notebook.google.com", "notebook.google",
                "notebooklm.google.com", "notebooklm.google", "notebooklm-pa.googleapis.com",
                "flow.google.com", "jules.google.com", "labs.google",
                "flowmusic.app", "flowmusic.google", "producer.ai",
                "robinfrontend-pa.googleapis.com",
                "proactivebackend-pa.googleapis.com",
                "geller-pa.googleapis.com",
                "perplexity.ai", "x.ai", "grok.com", "z.ai",
                "kimi.com", "copilot.microsoft.com", "openrouter.ai", "huggingface.co", "hf.co",
                "antigravity.google", "antigravity-unleash.goog",
                "cloudcode-pa.googleapis.com", "daily-cloudcode-pa.googleapis.com",
                "aicode.googleapis.com", "businessaicode.googleapis.com",
                "feedback-pa.googleapis.com", "firebaselogging-pa.googleapis.com",
                "githubcopilot.com",
                "cursor.com", "cursor.sh", "cursorapi.com",
                "opencode.ai", "windsurf.com", "codeium.com", "v0.dev",
            ]),
            apps: owned(&[
                "com.openai.chatgpt",
                "com.anthropic.claude",
                "com.google.android.apps.bard",
                "ai.perplexity.app.android",
                "ai.x.grok",
            ]),
            cidrs: None,
        },
        blacklist: ListGroup {
            domains: owned(&["*.ru", "*.su", "*.рф", "donationalerts.com"]),
            apps: None,
            cidrs: None,
        },
        services: Some(vec![
            ServiceRule {
                id: "youtube".into(),
                title: "YouTube".into(),
                enabled: true,
                action: Action::Awg,
                domains: owned(&[
                    "youtube.com", "youtu.be", "ytimg.com",
                    "googlevideo.com", "youtubei.googleapis.com", "youtube.googleapis.com",
                    "youtube-nocookie.com", "ggpht.com",
                ]),
                cidrs: None,
                apps: owned(&["com.google.android.youtube", "app.revanced.android.youtube"]),
            },
            ServiceRule {
                id: "discord".into(),
                title: "Discord".into(),
                enabled: true,
                action: Action::Awg,
                domains: owned(&[
                    "discord.com", "discordapp.com", "discordapp.net",
                    "discord.gg", "discord.media", "discordcdn.com",
                    "discord.co", "discordstatus.com", "dis.gd",
                ]),
                cidrs: None,
                apps: owned(&["com.discord"]),
            },
        ]),
        ..Default::default()
    };

    match mode {
        "awg_all" => {
            p.default_action = Action::Awg;
            if let Some(svcs) = &mut p.services {
                for s in svcs {
                    s.action = Action::Awg;
                }
            }
        }
        "dpi_only" => {
            p.default_action = Action::Dpi;
            if let Some(svcs) = &mut p.services {
                for s in svcs {
                    s.action = Action::Dpi;
                }
            }
        }
        "custom" => {}
        _ => p.mode = "smart".into(),
    }
    p
}

/// Deserializes arbitrary JSON while lowercasing object keys in document order.
/// Matching Go `encoding/json`, when duplicate case-insensitive keys target the
/// same struct field, the last one in the input wins.
struct NormalizedValue(serde_json::Value);

impl<'de> Deserialize<'de> for NormalizedValue {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = NormalizedValue;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_bool<E>(self, v: bool) -> Result<Self::Value, E> {
                Ok(NormalizedValue(serde_json::Value::Bool(v)))
            }
            fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
                Ok(NormalizedValue(serde_json::Value::Number(v.into())))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
                Ok(NormalizedValue(serde_json::Value::Number(v.into())))
            }
            fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Self::Value, E> {
                let n = serde_json::Number::from_f64(v).ok_or_else(|| serde::de::Error::custom("non-finite float"))?;
                Ok(NormalizedValue(serde_json::Value::Number(n)))
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(NormalizedValue(serde_json::Value::String(v.to_owned())))
            }
            fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
                Ok(NormalizedValue(serde_json::Value::String(v)))
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(NormalizedValue(serde_json::Value::Null))
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(NormalizedValue(serde_json::Value::Null))
            }
            fn visit_some<D: serde::Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
                NormalizedValue::deserialize(d)
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out = Vec::new();
                while let Some(elem) = seq.next_element::<NormalizedValue>()? {
                    out.push(elem.0);
                }
                Ok(NormalizedValue(serde_json::Value::Array(out)))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = serde_json::Map::new();
                while let Some((k, v)) = map.next_entry::<String, NormalizedValue>()? {
                    let lk = k.to_lowercase();
                    match out.get_mut(&lk) {
                        Some(existing) => merge_json_value(existing, v.0),
                        None => {
                            out.insert(lk, v.0);
                        }
                    }
                }
                Ok(NormalizedValue(serde_json::Value::Object(out)))
            }
        }
        d.deserialize_any(V)
    }
}

fn merge_json_value(dst: &mut serde_json::Value, src: serde_json::Value) {
    match (dst, src) {
        (serde_json::Value::Object(dm), serde_json::Value::Object(sm)) => {
            for (k, v) in sm {
                match dm.get_mut(&k) {
                    Some(existing) => merge_json_value(existing, v),
                    None => {
                        dm.insert(k, v);
                    }
                }
            }
        }
        (dst, src) => *dst = src,
    }
}

pub fn parse_policy_json(raw: &str) -> Result<Policy, String> {
    let val: NormalizedValue = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    let mut p: Policy = serde_json::from_value(val.0).map_err(|e| e.to_string())?;
    if p.default_action == Action::Empty {
        p.default_action = Action::Direct;
    }
    if p.mode.is_empty() {
        p.mode = "custom".into();
    }
    let doms = p.ai.domains.get_or_insert_with(Vec::new);
    for req in REQUIRED_AI_DOMAINS {
        if !doms.iter().any(|d| d.eq_ignore_ascii_case(req)) {
            doms.push((*req).to_string());
        }
    }
    Ok(p)
}

impl Policy {
    pub fn to_json(&self) -> Result<String, String> {
        serde_json::to_string(self).map_err(|e| e.to_string())
    }

    pub fn is_ai(&self, domain: &str, _ip: &str, pkg: &str) -> bool {
        self.is_ai_domain(domain) || self.is_ai_app(pkg)
    }

    pub fn is_ai_domain(&self, domain: &str) -> bool {
        if !self.ai_enabled.unwrap_or(true) {
            return false;
        }
        let d = normalize_domain(domain);
        !d.is_empty() && match_domain_list(slice(&self.ai.domains), &d)
    }

    pub fn is_ai_app(&self, pkg: &str) -> bool {
        if !self.ai_enabled.unwrap_or(true) {
            return false;
        }
        let pkg = pkg.trim();
        !pkg.is_empty() && contains_exact(slice(&self.ai.apps), pkg)
    }

    pub fn is_supercell_domain(&self, domain: &str) -> bool {
        if !self.supercell_enabled.unwrap_or(false) {
            return false;
        }
        let d = normalize_domain(domain);
        !d.is_empty() && match_static_domain_list(SUPERCELL_DOMAINS, &d)
    }

    pub fn decide_flow(&self, domain: &str, ip_str: &str, port: u16, proto: &str, pkg: &str, caps: FlowCaps) -> Decision {
        let d = normalize_domain(domain);
        let pkg = pkg.trim();
        let ip = parse_addr(ip_str);
        let is_udp = proto.eq_ignore_ascii_case("udp");

        let ai_on = self.ai_enabled.unwrap_or(true);
        let domain_in_ai = ai_on && !d.is_empty() && match_domain_list(slice(&self.ai.domains), &d);
        let app_in_ai = ai_on && !pkg.is_empty() && contains_exact(slice(&self.ai.apps), pkg);
        let in_blacklist = match_list_group(&self.blacklist, &d, ip, pkg);

        // Priority 1: AI domain
        if domain_in_ai {
            if is_udp && port == 443 && self.ai_quic_drop.unwrap_or(true) {
                return Decision { action: Action::Block, reason: "ai-quic-drop".into(), use_ai_dns: true };
            }
            if caps.ai_dns_failed {
                if !in_blacklist && caps.awg_enabled && self.ai_fallback_awg.unwrap_or(true) {
                    return Decision { action: Action::Awg, reason: "ai-dns-fail->awg".into(), use_ai_dns: false };
                }
                return Decision { action: Action::Direct, reason: "ai-dns-fail-direct".into(), use_ai_dns: true };
            }
            if in_blacklist {
                return Decision { action: Action::Direct, reason: "ai+blacklist".into(), use_ai_dns: true };
            }
            if caps.awg_enabled && self.ai_route_awg.unwrap_or(true) {
                return Decision { action: Action::Awg, reason: "ai->awg".into(), use_ai_dns: true };
            }
            return Decision { action: Action::Direct, reason: "ai".into(), use_ai_dns: true };
        }

        // Priority 1.5: Supercell
        if self.supercell_enabled.unwrap_or(false) && !d.is_empty() && match_static_domain_list(SUPERCELL_DOMAINS, &d) {
            if caps.supercell_dns_failed && caps.awg_enabled && !in_blacklist {
                return Decision { action: Action::Awg, reason: "supercell-dns-fail->awg".into(), use_ai_dns: false };
            }
            return Decision { action: Action::Direct, reason: "supercell".into(), use_ai_dns: false };
        }

        // Priority 2: Other traffic from AI apps
        if app_in_ai && self.ai_apps_awg.unwrap_or(true) {
            if caps.awg_enabled {
                return Decision { action: Action::Awg, reason: "ai-app->awg".into(), use_ai_dns: false };
            }
            return Decision { action: Action::Direct, reason: "ai-app-awg-off->direct".into(), use_ai_dns: false };
        }

        // Priority 3: Blacklist
        if self.filter_mode != FilterMode::Whitelist && in_blacklist {
            return Decision { action: Action::Direct, reason: "blacklist".into(), use_ai_dns: false };
        }

        // Priority 4: Whitelist miss
        if self.filter_mode == FilterMode::Whitelist && !match_list_group(&self.whitelist, &d, ip, pkg) {
            return Decision { action: Action::Direct, reason: "whitelist-miss".into(), use_ai_dns: false };
        }

        let mut target = self.default_action.clone();
        let mut reason = "default".to_string();
        let mut matched = false;

        if let Some(rules) = &self.custom {
            for rule in rules {
                if match_custom(rule, &d, ip, pkg) {
                    target = rule.action.clone();
                    reason = "custom".into();
                    matched = true;
                    break;
                }
            }
        }
        if !matched {
            if let Some(svcs) = &self.services {
                for svc in svcs {
                    if !svc.enabled {
                        continue;
                    }
                    if (!pkg.is_empty() && contains_exact(slice(&svc.apps), pkg))
                        || (!d.is_empty() && match_domain_list(slice(&svc.domains), &d))
                        || ip.is_some_and(|a| match_cidr_list(slice(&svc.cidrs), a))
                    {
                        target = svc.action.clone();
                        reason = svc.id.clone();
                        matched = true;
                        break;
                    }
                }
            }
        }
        if !matched
            && !d.is_empty()
            && matches!(caps.github_route, Action::Direct | Action::Awg)
            && match_static_domain_list(GITHUB_DOMAINS, &d)
        {
            target = caps.github_route.clone();
            reason = format!("github-auto->{}", caps.github_route.as_str());
        }

        match target {
            Action::Dpi => {
                if !caps.dpi_enabled {
                    if caps.awg_enabled {
                        return Decision { action: Action::Awg, reason: format!("{reason}-dpi-off->awg"), use_ai_dns: false };
                    }
                    return Decision { action: Action::Direct, reason: format!("{reason}-dpi-off->direct"), use_ai_dns: false };
                }
                if is_udp {
                    if port == 443 {
                        return Decision { action: Action::Block, reason: format!("{reason}-quic-drop"), use_ai_dns: false };
                    }
                    if caps.awg_enabled {
                        return Decision { action: Action::Awg, reason: format!("{reason}-udp->awg"), use_ai_dns: false };
                    }
                    return Decision { action: Action::Direct, reason: format!("{reason}-udp->direct"), use_ai_dns: false };
                }
                Decision { action: Action::Dpi, reason, use_ai_dns: false }
            }
            Action::Awg => {
                if !caps.awg_enabled {
                    return Decision { action: Action::Direct, reason: format!("{reason}-awg-off->direct"), use_ai_dns: false };
                }
                Decision { action: Action::Awg, reason, use_ai_dns: false }
            }
            Action::Direct | Action::Block | Action::Tgws => {
                Decision { action: target, reason, use_ai_dns: false }
            }
            Action::Empty | Action::Other(_) => {
                if caps.awg_enabled {
                    Decision { action: Action::Awg, reason: "default".into(), use_ai_dns: false }
                } else {
                    Decision { action: Action::Direct, reason: "default-direct".into(), use_ai_dns: false }
                }
            }
        }
    }
}

fn match_list_group(g: &ListGroup, domain: &str, ip: Option<IpAddr>, pkg: &str) -> bool {
    if !pkg.is_empty() && contains_exact(slice(&g.apps), pkg) {
        return true;
    }
    if !domain.is_empty() && match_domain_list(slice(&g.domains), domain) {
        return true;
    }
    if let Some(a) = ip {
        if match_cidr_list(slice(&g.cidrs), a) {
            return true;
        }
    }
    false
}

fn normalize_domain(domain: &str) -> String {
    domain.trim().trim_end_matches('.').to_lowercase()
}

fn match_custom(rule: &CustomRule, domain: &str, ip: Option<IpAddr>, pkg: &str) -> bool {
    let pat = rule.pattern.trim();
    if pat.is_empty() {
        return false;
    }
    match rule.kind.to_lowercase().as_str() {
        "domain" => !domain.is_empty() && match_domain(domain, &pat.trim_end_matches('.').to_lowercase()),
        "cidr" => ip.is_some_and(|a| cidr_contains(pat, a)),
        "app" => !pkg.is_empty() && pkg == pat,
        _ => false,
    }
}

fn match_domain_list(patterns: &[String], host: &str) -> bool {
    patterns.iter().any(|p| match_domain(host, &p.trim_end_matches('.').to_lowercase()))
}

fn match_static_domain_list(patterns: &[&str], host: &str) -> bool {
    patterns.iter().any(|p| match_domain(host, p))
}

fn match_domain(host: &str, pattern: &str) -> bool {
    let p = pattern.strip_prefix("*.").unwrap_or(pattern);
    let p = p.strip_prefix('.').unwrap_or(p);
    if p.is_empty() {
        return false;
    }
    host == p || (host.len() > p.len() && host.ends_with(p) && host.as_bytes()[host.len() - p.len() - 1] == b'.')
}

fn match_cidr_list(cidrs: &[String], ip: IpAddr) -> bool {
    cidrs.iter().any(|c| cidr_contains(c, ip))
}

fn cidr_contains(raw: &str, ip: IpAddr) -> bool {
    let Some((addr_s, bits_s)) = raw.split_once('/') else { return false };
    if bits_s.is_empty()
        || !bits_s.bytes().all(|b| b.is_ascii_digit())
        || (bits_s.len() > 1 && bits_s.starts_with('0'))
    {
        return false;
    }
    let Ok(net) = addr_s.parse::<IpAddr>() else { return false };
    let Ok(bits) = bits_s.parse::<u8>() else { return false };
    match (net, ip) {
        (IpAddr::V4(n), IpAddr::V4(a)) => {
            if bits > 32 {
                return false;
            }
            if bits == 0 {
                return true;
            }
            let mask = u32::MAX << (32 - bits);
            (u32::from(n) & mask) == (u32::from(a) & mask)
        }
        (IpAddr::V6(n), IpAddr::V6(a)) => {
            if bits > 128 {
                return false;
            }
            if bits == 0 {
                return true;
            }
            let mask = u128::MAX << (128 - bits);
            (u128::from(n) & mask) == (u128::from(a) & mask)
        }
        _ => false,
    }
}

fn contains_exact(items: &[String], target: &str) -> bool {
    items.iter().any(|s| s == target)
}

fn parse_addr(raw: &str) -> Option<IpAddr> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let addr: IpAddr = s.parse().ok()?;
    Some(match addr {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    })
}
