//! Pure-Rust matte monochrome bento UI rendered via OpenGL ES 2.0 (zero WebView).
use crate::fn_game::FruitGame;
use crate::gl::{Color, Renderer};
use crate::puzzle::{self, Board, Save};
use crate::state::{normalize_domain, now_millis, split_entries, AppStore, DpiDomainBlock, DpiStrategy, ProfileMeta, APP_VERSION, DEFAULT_DC, DEFAULT_YT};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};

// Exact matte monochrome bento palette matching Kotlin colors.xml
const C_SURFACE: Color = Color::hex(0x121212);
const C_CARD: Color = Color::hex(0x1E1E1E);
const C_NAV: Color = Color::hex(0x1A1A1A);
const C_NAV_PILL: Color = Color::hex(0x282828);
const C_NAV_OFF: Color = Color::hex(0x808080);
const C_ELEV: Color = Color::hex(0x272727);
const C_DIV: Color = Color::hex(0x2A2A2A);
const C_BORDER: Color = Color::hex(0x323232);
const C_LIGHT: Color = Color::hex(0xE2E2E2);
const C_LIGHT_MUTED: Color = Color::hex(0x5C5C5C);
const C_MUTED: Color = Color::hex(0x5C5C5C);
const C_INK: Color = Color::hex(0x121212);
const C_TEXT: Color = Color::hex(0xF2F2F2);
const C_TEXT2: Color = Color::hex(0x8F8F8F);
const C_ERR: Color = Color::hex(0xE57373);
const C_OK: Color = Color::hex(0xA8D5A2);
const C_OK_DOT: Color = Color::hex(0x2E7D32);
const C_OFF_DOT: Color = Color::hex(0x8A8A8A);
const C_PILL_BG: Color = Color::hex(0x222222);
const C_PILL_B: Color = Color::hex(0x2E2E2E);

#[derive(Clone, Debug)]
pub struct BuiltinPreset {
    pub id: String,
    pub title: String,
    pub description: String,
    pub args: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Home,
    Modules,
    Tools,
    More,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ModSub {
    None,
    Ai,
    Dpi,
    DpiStrategies,
    DpiStrategyEdit,
    DpiGenerator,
    DpiDomains,
    DpiDomainBlock,
    Awg,
    Tg,
    Doh,
    Lists,
}

#[derive(Clone, PartialEq, Eq)]
pub enum Modal {
    None,
    Picker,
    Apps(String), // "blacklist" | "whitelist" | "ai"
    Update,
}

#[derive(Clone)]
pub struct AppEntry {
    pub pkg: String,
    pub label: String,
}

#[derive(Clone)]
enum HitAction {
    Page(Page),
    OpenMod(ModSub),
    ModBack,
    Power,
    CycleMode,
    SetMode(&'static str),
    Toggle(String),
    SetExt(&'static str),
    SetAiMode(&'static str),
    SetAiProv(&'static str),
    SetFilter(&'static str),
    OpenPicker,
    CloseModal,
    SelectProfile(String),
    EditProfileMenu(String),
    PingProfiles,
    ImportConf,
    ImportBase,
    Probe,
    CopyTg,
    EditField { key: String, title: String, multiline: bool },
    OpenApps(String),
    ToggleApp(String),
    AppsSearch,
    AppsRu,
    AppsSave,
    AiBest,
    AiProbe,
    AiClear,
    DpiSelectStrategy(String),
    DpiNewStrategy,
    DpiCopyStrategy { title: String, description: String, args: String },
    DpiEditStrategy(String),
    DpiDeleteStrategy(String),
    DpiSetTarget(String),
    DpiAutoStart,
    DpiAutoStop,
    DpiAutoApplyBest,
    DpiGenStart,
    DpiGenStop,
    DpiGenApplyBest,
    DpiGenSaveBest,
    DpiToggleGenAdvanced,
    DpiOpenBlock(String),
    DpiNewBlock,
    DpiToggleBlock(String),
    DpiDeleteBlock(String),
    DpiAddDomain,
    DpiRemoveDomain(usize),
    AwgTrace,
    SpeedTest,
    SetDohPreset(&'static str),
    OpenTg,
    ExportBackup,
    ImportBackup,
    SetWarpType(&'static str),
    SetWarpDns(&'static str),
    ToggleWarpV6,
    GenWarp,
    LogRef,
    LogCopy,
    LogExp,
    LogClr,
    OpenUrl(&'static str),
    OpenFruit,
    PuzzleTap(usize),
    PuzzleReset,
    PuzzleNext,
    OpenUpdate,
    CheckUpdate,
    DownloadUpdate,
    PinWidget(&'static str),
    CustomizeWidgets,
    TrafficDetails,
    CopyCfWorker,
    Feedback,
}

struct HitRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    modal_layer: bool,
    fixed_layer: bool,
    act: HitAction,
}

#[derive(Default)]
pub struct VpnInfo {
    pub running: bool,
    pub connecting: bool,
    pub label: String,
    pub endpoint: String,
    pub error: String,
    pub tgws_link: String,
    pub dpi_preset: String,
    pub ai_dns: String,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
}

pub struct UiState {
    pub store: AppStore,
    pub vpn: VpnInfo,
    pub page: Page,
    pub mod_sub: ModSub,
    pub modal: Modal,
    pub in_fruit: bool,
    pub fruit: FruitGame,
    pub save: Save,
    pub board: Board,

    pub pings: HashMap<String, i64>,
    pub apps_cache: Vec<AppEntry>,
    pub apps_selected: HashSet<String>,
    pub apps_query: String,
    pub apps_loading: bool,
    pub active_inline_key: String,

    pub warp_type: &'static str,
    pub warp_dns: &'static str,
    pub warp_v6: bool,
    pub warp_msg: String,

    pub probe_text: String,
    pub ai_out: String,

    pub dpi_presets: Vec<BuiltinPreset>,
    pub dpi_editing_strategy_id: String,
    pub dpi_editing_block_id: String,
    pub dpi_new_domain_input: String,
    pub dpi_auto_running: bool,
    pub dpi_auto_best_id: String,
    pub dpi_auto_best_name: String,
    pub dpi_auto_best_pct: u64,
    pub dpi_auto_log: String,
    pub dpi_gen_running: bool,
    pub dpi_gen_best_cmd: String,
    pub dpi_gen_best_pct: u64,
    pub dpi_gen_log: String,
    pub dpi_gen_advanced_open: bool,

    pub awg_out: String,
    pub speed_out: String,
    pub traffic_out: String,
    pub raw_log: String,

    pub upd_avail: bool,
    pub upd_latest: String,
    pub upd_url: String,
    pub upd_asset_url: String,
    pub upd_msg: String,

    pub toast: String,
    pub toast_timer: f32,

    scroll: f32,
    max_scroll: f32,
    modal_scroll: f32,
    modal_max_scroll: f32,
    view_h: f32,

    touch_down: Option<(f32, f32, bool)>, // (x, y, in_modal)
    touch_last_y: f32,
    dragging: bool,

    hits: Vec<HitRect>,
    pub dirty: bool,
    pub actions: VecDeque<Value>,
}

impl UiState {
    pub fn new(store: AppStore, data_dir: &str) -> Self {
        let save = puzzle::load_save();
        let board = Board::load(save.level);
        #[cfg(feature = "rustcore")]
        let dpi_presets = bypass_core::dpi::DEFAULT_PRESETS
            .iter()
            .map(|p| BuiltinPreset {
                id: p.id.to_string(),
                title: p.title.to_string(),
                description: p.description.to_string(),
                args: p.args.to_string(),
            })
            .collect();
        #[cfg(not(feature = "rustcore"))]
        let dpi_presets = Vec::new();
        let mut s = Self {
            store,
            vpn: VpnInfo::default(),
            page: Page::Home,
            mod_sub: ModSub::None,
            modal: Modal::None,
            in_fruit: false,
            fruit: FruitGame::new(data_dir),
            save,
            board,
            pings: HashMap::new(),
            apps_cache: Vec::new(),
            apps_selected: HashSet::new(),
            apps_query: String::new(),
            apps_loading: false,
            active_inline_key: String::new(),
            warp_type: "awg2",
            warp_dns: "1111",
            warp_v6: false,
            warp_msg: String::new(),
            probe_text: String::new(),
            ai_out: String::new(),
            dpi_presets,
            dpi_editing_strategy_id: String::new(),
            dpi_editing_block_id: String::new(),
            dpi_new_domain_input: String::new(),
            dpi_auto_running: false,
            dpi_auto_best_id: String::new(),
            dpi_auto_best_name: String::new(),
            dpi_auto_best_pct: 0,
            dpi_auto_log: String::new(),
            dpi_gen_running: false,
            dpi_gen_best_cmd: String::new(),
            dpi_gen_best_pct: 0,
            dpi_gen_log: String::new(),
            dpi_gen_advanced_open: false,
            awg_out: String::new(),
            speed_out: String::new(),
            traffic_out: String::new(),
            raw_log: String::new(),
            upd_avail: false,
            upd_latest: String::new(),
            upd_url: String::new(),
            upd_asset_url: String::new(),
            upd_msg: "Проверяю GitHub Releases…".into(),
            toast: String::new(),
            toast_timer: 0.0,
            scroll: 0.0,
            max_scroll: 0.0,
            modal_scroll: 0.0,
            modal_max_scroll: 0.0,
            view_h: 800.0,
            touch_down: None,
            touch_last_y: 0.0,
            dragging: false,
            hits: Vec::new(),
            dirty: true,
            actions: VecDeque::new(),
        };
        s.reconcile_dpi_strategy();
        s
    }

    pub fn push_toast(&mut self, msg: impl Into<String>) {
        self.toast = msg.into();
        self.toast_timer = 2.6;
        self.dirty = true;
    }

    pub fn needs_continuous(&self) -> bool {
        self.in_fruit || self.toast_timer > 0.0
    }

    pub fn tick(&mut self, dt: f32, w: f32, h: f32) {
        if self.toast_timer > 0.0 {
            self.toast_timer = (self.toast_timer - dt).max(0.0);
            if self.toast_timer == 0.0 {
                self.dirty = true;
            }
        }
        if self.in_fruit {
            self.fruit.tick(dt, w, h);
            self.dirty = true;
        }
    }

    fn emit(&mut self, v: Value) {
        self.actions.push_back(v);
    }

    fn profiles(&self) -> Vec<ProfileMeta> {
        self.store.list_profiles()
    }

    fn add_hit(&mut self, x: f32, y: f32, w: f32, h: f32, modal_layer: bool, fixed_layer: bool, act: HitAction) {
        self.hits.push(HitRect { x, y, w, h, modal_layer, fixed_layer, act });
    }

    pub fn handle_touch(&mut self, action: i32, x: f32, y: f32, w: f32, h: f32) {
        if self.in_fruit {
            if self.fruit.touch(action, x, y, w, h) {
                self.in_fruit = false;
            }
            self.dirty = true;
            return;
        }

        match action {
            0 => {
                let in_modal = self.modal != Modal::None;
                self.touch_down = Some((x, y, in_modal));
                self.touch_last_y = y;
                self.dragging = false;
            }
            2 => {
                if let Some((sx, sy, in_modal)) = self.touch_down {
                    let dy = y - self.touch_last_y;
                    self.touch_last_y = y;
                    if (x - sx).abs() > 10.0 || (y - sy).abs() > 10.0 {
                        self.dragging = true;
                    }
                    if self.dragging {
                        if !self.active_inline_key.is_empty() && self.active_inline_key != "__apps_search" {
                            self.close_inline_edit();
                        }
                        if in_modal {
                            self.modal_scroll = (self.modal_scroll - dy).clamp(0.0, self.modal_max_scroll);
                        } else {
                            self.scroll = (self.scroll - dy).clamp(0.0, self.max_scroll);
                        }
                        self.dirty = true;
                    }
                }
            }
            1 => {
                let was_drag = self.dragging;
                self.touch_down = None;
                self.dragging = false;
                if !was_drag {
                    self.handle_tap(x, y, h);
                }
            }
            _ => {
                self.touch_down = None;
                self.dragging = false;
            }
        }
    }

    fn close_inline_edit(&mut self) {
        if !self.active_inline_key.is_empty() {
            self.active_inline_key.clear();
            self.emit(json!({ "cmd": "close_inline_edit" }));
        }
    }

    fn handle_tap(&mut self, x: f32, y: f32, h: f32) {
        let modal_open = self.modal != Modal::None;
        let in_chrome = y < 58.0 || y > h - 64.0;
        let hit = self
            .hits
            .iter()
            .rev()
            .find(|hr| {
                if modal_open && !hr.modal_layer {
                    return false;
                }
                if !modal_open && hr.modal_layer {
                    return false;
                }
                if !modal_open && in_chrome && !hr.fixed_layer {
                    return false;
                }
                x >= hr.x && x <= hr.x + hr.w && y >= hr.y && y <= hr.y + hr.h
            })
            .map(|hr| (hr.act.clone(), [hr.x, hr.y, hr.w, hr.h]));

        if let Some((act, rect)) = hit {
            self.run_action(act, rect);
            self.dirty = true;
        } else if !self.active_inline_key.is_empty() && self.active_inline_key != "__apps_search" {
            self.close_inline_edit();
            self.dirty = true;
        }
    }

    fn run_action(&mut self, act: HitAction, rect: [f32; 4]) {
        match act {
            HitAction::Page(p) => {
                self.close_inline_edit();
                self.page = p;
                if p == Page::Modules {
                    self.mod_sub = ModSub::None;
                }
                if p == Page::Tools {
                    self.emit(json!({ "cmd": "flow_log" }));
                }
                self.scroll = 0.0;
            }
            HitAction::OpenMod(sub) => {
                self.close_inline_edit();
                self.page = Page::Modules;
                self.mod_sub = sub;
                self.scroll = 0.0;
            }
            HitAction::ModBack => {
                self.on_mod_back();
            }
            HitAction::Power => {
                if self.vpn.running || self.vpn.connecting {
                    self.vpn.running = false;
                    self.vpn.connecting = false;
                    self.vpn.error.clear();
                    self.emit(json!({ "cmd": "vpn_down" }));
                } else {
                    self.vpn.connecting = true;
                    self.vpn.error.clear();
                    self.emit(json!({ "cmd": "vpn_up" }));
                }
            }
            HitAction::CycleMode => {
                let next = match self.store.settings.routing_mode.as_str() {
                    "smart" => "awg_all",
                    "awg_all" => "dpi_only",
                    _ => "smart",
                };
                self.store.settings.routing_mode = next.into();
                let _ = self.store.save_settings();
            }
            HitAction::SetMode(m) => {
                self.store.settings.routing_mode = m.into();
                let _ = self.store.save_settings();
                self.push_toast(format!("Режим: {}", mode_label(m)));
            }
            HitAction::Toggle(k) => {
                let s = &mut self.store.settings;
                match k.as_str() {
                    "enable_ai" => s.enable_ai = !s.enable_ai,
                    "ai_svc_chatgpt" => s.ai_svc_chatgpt = !s.ai_svc_chatgpt,
                    "ai_svc_claude" => s.ai_svc_claude = !s.ai_svc_claude,
                    "ai_svc_gemini" => s.ai_svc_gemini = !s.ai_svc_gemini,
                    "ai_svc_others" => s.ai_svc_others = !s.ai_svc_others,
                    "ai_svc_apps" => s.ai_svc_apps = !s.ai_svc_apps,
                    "ai_plain_first" => s.ai_plain_first = !s.ai_plain_first,
                    "ai_quic_drop" => s.ai_quic_drop = !s.ai_quic_drop,
                    "ai_fallback_awg" => s.ai_fallback_awg = !s.ai_fallback_awg,
                    "ai_route_awg" => s.ai_route_awg = !s.ai_route_awg,
                    "enable_dpi" => s.enable_dpi = !s.enable_dpi,
                    "dpi_yt_enabled" => s.dpi_yt_enabled = !s.dpi_yt_enabled,
                    "dpi_dc_enabled" => s.dpi_dc_enabled = !s.dpi_dc_enabled,
                    "dpi_gen_stop_on_100" => s.dpi_gen.stop_on_100 = !s.dpi_gen.stop_on_100,
                    "dpi_gen_use_fake" => s.dpi_gen.use_fake = !s.dpi_gen.use_fake,
                    "dpi_gen_use_split" => s.dpi_gen.use_split = !s.dpi_gen.use_split,
                    "dpi_gen_use_disorder" => s.dpi_gen.use_disorder = !s.dpi_gen.use_disorder,
                    "dpi_gen_use_oob" => s.dpi_gen.use_oob = !s.dpi_gen.use_oob,
                    "dpi_gen_use_tlsrec" => s.dpi_gen.use_tlsrec = !s.dpi_gen.use_tlsrec,
                    "dpi_gen_use_chains" => s.dpi_gen.use_chains = !s.dpi_gen.use_chains,
                    "enable_awg" => s.enable_awg = !s.enable_awg,
                    "awg_auto_select" => s.awg_auto_select = !s.awg_auto_select,
                    "awg_check_loc" => s.awg_check_loc = !s.awg_check_loc,
                    "bypass_lan" => s.bypass_lan = !s.bypass_lan,
                    "enable_tgws" => s.enable_tgws = !s.enable_tgws,
                    "enable_doh" => s.enable_doh = !s.enable_doh,
                    "enable_supercell_dns" => s.enable_supercell_dns = !s.enable_supercell_dns,
                    "flow_log_enabled" => s.flow_log_enabled = !s.flow_log_enabled,
                    _ => {}
                }
                let _ = self.store.save_settings();
            }
            HitAction::SetExt(v) => {
                self.store.settings.ext_socks_mode = v.into();
                let _ = self.store.save_settings();
            }
            HitAction::SetAiMode(v) => {
                self.store.settings.ai_dns_mode = v.into();
                let _ = self.store.save_settings();
            }
            HitAction::SetAiProv(v) => {
                self.store.settings.ai_dns_provider = v.into();
                let _ = self.store.save_settings();
            }
            HitAction::SetFilter(v) => {
                self.store.settings.filter_mode = v.into();
                let _ = self.store.save_settings();
            }
            HitAction::OpenPicker => {
                self.modal = Modal::Picker;
                self.modal_scroll = 0.0;
            }
            HitAction::CloseModal => {
                self.close_inline_edit();
                self.modal = Modal::None;
                self.modal_scroll = 0.0;
            }
            HitAction::SelectProfile(name) => {
                self.store.settings.awg_auto_select = false;
                self.store.settings.selected_profile = name.clone();
                let _ = self.store.save_settings();
                self.push_toast(format!("Выбран: {}", name.trim_end_matches(".conf")));
            }
            HitAction::EditProfileMenu(name) => {
                let conf = self.store.read_profile(&name).unwrap_or_default();
                self.emit(json!({ "cmd": "profile_menu", "name": name, "content": conf }));
            }
            HitAction::PingProfiles => {
                self.push_toast("Пинг профилей…");
                self.emit(json!({ "cmd": "ping_profiles" }));
            }
            HitAction::ImportConf => self.emit(json!({ "cmd": "pick_conf" })),
            HitAction::ImportBase => self.emit(json!({ "cmd": "import_base_awg" })),
            HitAction::Probe => {
                self.probe_text = "Проверяю связь…".into();
                self.emit(json!({ "cmd": "probe" }));
            }
            HitAction::CopyTg => {
                if !self.vpn.tgws_link.is_empty() {
                    let link = self.vpn.tgws_link.clone();
                    self.emit(json!({ "cmd": "copy_text", "text": link }));
                    self.push_toast("Скопировано");
                }
            }
            HitAction::EditField { key, title, multiline } => {
                let val = self.get_field(&key);
                self.active_inline_key = key.clone();
                let mut fy = rect[1];
                let fh = rect[3];
                let kb_safe_bottom = (self.view_h * 0.50).max(220.0);
                if fy + fh > kb_safe_bottom {
                    let shift = fy + fh - kb_safe_bottom + 12.0;
                    self.scroll += shift;
                    fy -= shift;
                }
                self.emit(json!({
                    "cmd": "inline_edit",
                    "key": key,
                    "title": title,
                    "value": val,
                    "multiline": multiline,
                    "x": rect[0],
                    "y": fy,
                    "w": rect[2],
                    "h": fh,
                }));
            }
            HitAction::OpenApps(target) => {
                self.close_inline_edit();
                let raw = match target.as_str() {
                    "whitelist" => &self.store.settings.whitelist_apps,
                    "ai" => &self.store.settings.ai_apps,
                    _ => &self.store.settings.blacklist_apps,
                };
                self.apps_selected = split_entries(raw).into_iter().collect();
                self.apps_query.clear();
                self.modal = Modal::Apps(target);
                self.modal_scroll = 0.0;
                if self.apps_cache.is_empty() {
                    self.apps_loading = true;
                    self.emit(json!({ "cmd": "list_apps" }));
                }
            }
            HitAction::ToggleApp(pkg) => {
                if !self.apps_selected.insert(pkg.clone()) {
                    self.apps_selected.remove(&pkg);
                }
            }
            HitAction::AppsSearch => {
                let q = self.apps_query.clone();
                self.active_inline_key = "__apps_search".into();
                self.emit(json!({
                    "cmd": "inline_edit",
                    "key": "__apps_search",
                    "title": "Поиск приложений…",
                    "value": q,
                    "multiline": false,
                    "x": rect[0],
                    "y": rect[1],
                    "w": rect[2],
                    "h": rect[3],
                }));
            }
            HitAction::AppsRu => {
                let known = [
                    "com.idamob.tinkoff.android",
                    "com.wildberries.ru",
                    "com.avito.android",
                    "com.vkontakte.android",
                    "com.vk.vkvideo",
                    "com.yandex.browser",
                    "com.yandex.bank",
                ];
                let mut added = 0;
                for a in &self.apps_cache {
                    if (a.pkg.starts_with("ru.") || known.contains(&a.pkg.as_str())) && self.apps_selected.insert(a.pkg.clone()) {
                        added += 1;
                    }
                }
                self.push_toast(if added > 0 { format!("Добавлено RU: {added}") } else { "Все RU уже выбраны".into() });
            }
            HitAction::AppsSave => {
                self.close_inline_edit();
                if let Modal::Apps(target) = self.modal.clone() {
                    let mut list: Vec<String> = self.apps_selected.iter().cloned().collect();
                    list.sort();
                    let joined = list.join(", ");
                    match target.as_str() {
                        "whitelist" => self.store.settings.whitelist_apps = joined,
                        "ai" => self.store.settings.ai_apps = joined,
                        _ => self.store.settings.blacklist_apps = joined,
                    }
                    let _ = self.store.save_settings();
                    self.push_toast(format!("Сохранено приложений: {}", list.len()));
                }
                self.modal = Modal::None;
                self.modal_scroll = 0.0;
            }
            HitAction::AiBest => {
                self.ai_out = "Проверяю Smart DNS…".into();
                self.emit(json!({ "cmd": "ai_best_dns" }));
            }
            HitAction::AiProbe => {
                self.ai_out = "Проверяю ИИ…".into();
                self.emit(json!({ "cmd": "probe_ai_hosts" }));
            }
            HitAction::AiClear => self.emit(json!({ "cmd": "ai_clear_cache" })),
            HitAction::DpiSelectStrategy(id) => {
                self.select_dpi_strategy(&id);
                self.push_toast("Стратегия выбрана");
            }
            HitAction::DpiNewStrategy => {
                let id = format!("user_{}", now_millis());
                let name = format!("Моя стратегия {}", self.store.settings.dpi_user_strategies.len() + 1);
                self.store.settings.dpi_user_strategies.push(DpiStrategy {
                    id: id.clone(),
                    name,
                    description: String::new(),
                    args: "-s1 -r1+s -a1".into(),
                });
                let _ = self.store.save_settings();
                self.dpi_editing_strategy_id = id;
                self.mod_sub = ModSub::DpiStrategyEdit;
                self.scroll = 0.0;
            }
            HitAction::DpiCopyStrategy { title, description, args } => {
                let id = format!("user_{}", now_millis());
                self.store.settings.dpi_user_strategies.push(DpiStrategy {
                    id: id.clone(),
                    name: format!("{title} (копия)"),
                    description,
                    args,
                });
                let _ = self.store.save_settings();
                self.dpi_editing_strategy_id = id;
                self.mod_sub = ModSub::DpiStrategyEdit;
                self.scroll = 0.0;
                self.push_toast("Создана копия стратегии");
            }
            HitAction::DpiEditStrategy(id) => {
                self.close_inline_edit();
                self.dpi_editing_strategy_id = id;
                self.mod_sub = ModSub::DpiStrategyEdit;
                self.scroll = 0.0;
            }
            HitAction::DpiDeleteStrategy(id) => {
                self.close_inline_edit();
                self.store.settings.dpi_user_strategies.retain(|s| s.id != id);
                if self.store.settings.dpi_selected_strategy == id {
                    self.select_dpi_strategy("auto_chain");
                } else {
                    let _ = self.store.save_settings();
                }
                self.mod_sub = ModSub::DpiStrategies;
                self.scroll = 0.0;
                self.push_toast("Стратегия удалена");
            }
            HitAction::DpiSetTarget(id) => {
                self.store.settings.dpi_target_block = id;
                let _ = self.store.save_settings();
            }
            HitAction::DpiAutoStart => {
                let targets = self.build_dpi_targets_json();
                if targets.as_array().map(|a| a.is_empty()).unwrap_or(true) {
                    self.push_toast("В выбранном блоке нет доменов");
                } else {
                    let cands = self.build_dpi_auto_candidates_json();
                    let timeout_ms = self.store.settings.dpi_gen.timeout_ms.clamp(1500, 15000);
                    self.dpi_auto_running = true;
                    self.dpi_auto_best_id.clear();
                    self.dpi_auto_best_name.clear();
                    self.dpi_auto_best_pct = 0;
                    self.dpi_auto_log = "Подбор стратегий…".into();
                    self.emit(json!({
                        "cmd": "dpi_auto_run",
                        "candidates": cands,
                        "targets": targets,
                        "timeout_ms": timeout_ms,
                    }));
                }
            }
            HitAction::DpiAutoStop => {
                self.dpi_auto_running = false;
                self.emit(json!({ "cmd": "dpi_auto_stop" }));
                self.push_toast("Автоподбор остановлен");
            }
            HitAction::DpiAutoApplyBest => {
                if !self.dpi_auto_best_id.is_empty() {
                    let id = self.dpi_auto_best_id.clone();
                    self.select_dpi_strategy(&id);
                    let cache_val = self.store.settings.dpi_preset_or_args.clone();
                    self.emit(json!({ "cmd": "dpi_save_cache", "value": cache_val }));
                    self.push_toast("Лучшая стратегия применена");
                }
            }
            HitAction::DpiGenStart => {
                let targets = self.build_dpi_targets_json();
                if targets.as_array().map(|a| a.is_empty()).unwrap_or(true) {
                    self.push_toast("В выбранном блоке нет доменов");
                } else {
                    let g = &self.store.settings.dpi_gen;
                    if !(g.use_fake || g.use_split || g.use_disorder || g.use_oob || g.use_tlsrec || g.use_chains) {
                        self.push_toast("Включи хотя бы один метод");
                    } else {
                        let opts = json!({
                            "sni": g.sni,
                            "timeout_ms": g.timeout_ms.clamp(1500, 15000),
                            "max_checks": g.max_checks.clamp(1, 100),
                            "stop_on_100": g.stop_on_100,
                            "use_fake": g.use_fake,
                            "use_split": g.use_split,
                            "use_disorder": g.use_disorder,
                            "use_oob": g.use_oob,
                            "use_tlsrec": g.use_tlsrec,
                            "use_chains": g.use_chains,
                        });
                        self.dpi_gen_running = true;
                        self.dpi_gen_best_cmd.clear();
                        self.dpi_gen_best_pct = 0;
                        self.dpi_gen_log = "Запуск генератора…".into();
                        self.emit(json!({
                            "cmd": "dpi_gen_run",
                            "opts": opts,
                            "targets": targets,
                        }));
                    }
                }
            }
            HitAction::DpiGenStop => {
                self.dpi_gen_running = false;
                self.emit(json!({ "cmd": "dpi_gen_stop" }));
                self.push_toast("Генератор остановлен");
            }
            HitAction::DpiGenApplyBest => {
                if !self.dpi_gen_best_cmd.is_empty() {
                    let cmd_str = self.dpi_gen_best_cmd.clone();
                    let id = self.upsert_user_strategy("Генератор (лучшая)", "Подобрано генератором CiaDPI", &cmd_str);
                    self.select_dpi_strategy(&id);
                    self.emit(json!({ "cmd": "dpi_save_cache", "value": cmd_str }));
                    self.push_toast("Сохранена и применена");
                }
            }
            HitAction::DpiGenSaveBest => {
                if !self.dpi_gen_best_cmd.is_empty() {
                    let cmd_str = self.dpi_gen_best_cmd.clone();
                    let target = self.dpi_target_label(&self.store.settings.dpi_target_block);
                    let id = self.upsert_user_strategy(
                        &format!("Подбор ({target})"),
                        "Сохранено из генератора CiaDPI",
                        &cmd_str,
                    );
                    self.dpi_editing_strategy_id = id;
                    self.mod_sub = ModSub::DpiStrategyEdit;
                    self.scroll = 0.0;
                    self.push_toast("Сохранено в «Мои стратегии»");
                }
            }
            HitAction::DpiToggleGenAdvanced => {
                self.close_inline_edit();
                self.dpi_gen_advanced_open = !self.dpi_gen_advanced_open;
            }
            HitAction::DpiOpenBlock(id) => {
                self.close_inline_edit();
                self.dpi_editing_block_id = id;
                self.dpi_new_domain_input.clear();
                self.mod_sub = ModSub::DpiDomainBlock;
                self.scroll = 0.0;
            }
            HitAction::DpiNewBlock => {
                let id = format!("blk_{}", now_millis());
                let name = format!("Блок {}", self.store.settings.dpi_custom_blocks.len() + 1);
                self.store.settings.dpi_custom_blocks.push(DpiDomainBlock {
                    id: id.clone(),
                    name,
                    enabled: true,
                    domains: Vec::new(),
                });
                let _ = self.store.save_settings();
                self.dpi_editing_block_id = id;
                self.dpi_new_domain_input.clear();
                self.mod_sub = ModSub::DpiDomainBlock;
                self.scroll = 0.0;
            }
            HitAction::DpiToggleBlock(id) => {
                if id == "__yt" {
                    self.store.settings.dpi_yt_enabled = !self.store.settings.dpi_yt_enabled;
                } else if id == "__dc" {
                    self.store.settings.dpi_dc_enabled = !self.store.settings.dpi_dc_enabled;
                } else if let Some(b) = self.store.settings.dpi_custom_blocks.iter_mut().find(|b| b.id == id) {
                    b.enabled = !b.enabled;
                }
                let _ = self.store.save_settings();
            }
            HitAction::DpiDeleteBlock(id) => {
                self.close_inline_edit();
                self.store.settings.dpi_custom_blocks.retain(|b| b.id != id);
                if self.store.settings.dpi_target_block == id {
                    self.store.settings.dpi_target_block = "all".into();
                }
                let _ = self.store.save_settings();
                self.mod_sub = ModSub::DpiDomains;
                self.scroll = 0.0;
                self.push_toast("Блок удалён");
            }
            HitAction::DpiAddDomain => {
                self.close_inline_edit();
                self.commit_new_domain();
            }
            HitAction::DpiRemoveDomain(idx) => {
                let bid = self.dpi_editing_block_id.clone();
                if bid == "__extra" {
                    let mut list = split_entries(&self.store.settings.dpi_extra_domains);
                    if idx < list.len() {
                        list.remove(idx);
                        self.store.settings.dpi_extra_domains = list.join("\n");
                        let _ = self.store.save_settings();
                    }
                } else if let Some(b) = self.store.settings.dpi_custom_blocks.iter_mut().find(|b| b.id == bid) {
                    if idx < b.domains.len() {
                        b.domains.remove(idx);
                        let _ = self.store.save_settings();
                    }
                }
            }
            HitAction::AwgTrace => {
                self.awg_out = "Проверяю выходной IP / trace…".into();
                self.emit(json!({ "cmd": "awg_trace" }));
            }
            HitAction::SpeedTest => {
                self.speed_out = "Замеряю скорость AWG…".into();
                self.emit(json!({ "cmd": "speedtest" }));
            }
            HitAction::SetDohPreset(eps) => {
                self.store.settings.doh_endpoints = eps.into();
                let _ = self.store.save_settings();
                self.push_toast("DoH обновлён");
            }
            HitAction::OpenTg => {
                if !self.vpn.tgws_link.is_empty() {
                    let link = self.vpn.tgws_link.clone();
                    self.emit(json!({ "cmd": "open_url", "url": link }));
                }
            }
            HitAction::ExportBackup => self.emit(json!({ "cmd": "export_backup" })),
            HitAction::ImportBackup => self.emit(json!({ "cmd": "import_backup" })),
            HitAction::SetWarpType(v) => self.warp_type = v,
            HitAction::SetWarpDns(v) => self.warp_dns = v,
            HitAction::ToggleWarpV6 => self.warp_v6 = !self.warp_v6,
            HitAction::GenWarp => {
                self.warp_msg = "Генерирую WARP…".into();
                self.emit(json!({ "cmd": "generate_warp", "type": self.warp_type, "dns": self.warp_dns, "ipv6": self.warp_v6 }));
            }
            HitAction::LogRef => self.emit(json!({ "cmd": "flow_log" })),
            HitAction::LogCopy => {
                if self.raw_log.is_empty() {
                    self.push_toast("Лог пуст");
                } else {
                    let txt = self.raw_log.clone();
                    self.emit(json!({ "cmd": "copy_text", "text": txt }));
                    self.push_toast("Лог скопирован");
                }
            }
            HitAction::LogExp => {
                if self.raw_log.is_empty() {
                    self.push_toast("Лог пуст");
                } else {
                    let txt = self.raw_log.clone();
                    self.emit(json!({ "cmd": "export_log", "text": txt }));
                }
            }
            HitAction::LogClr => self.emit(json!({ "cmd": "clear_flow_log" })),
            HitAction::OpenUrl(url) => self.emit(json!({ "cmd": "open_url", "url": url })),
            HitAction::OpenFruit => {
                self.fruit.reset();
                self.in_fruit = true;
            }
            HitAction::PuzzleTap(i) => {
                if self.board.tap(i) && !self.board.awarded {
                    self.board.awarded = true;
                    self.save.tokens += 1;
                    puzzle::store_save(&self.save);
                }
            }
            HitAction::PuzzleReset => self.board = Board::load(self.save.level),
            HitAction::PuzzleNext => {
                self.save.level += 1;
                puzzle::store_save(&self.save);
                self.board = Board::load(self.save.level);
            }
            HitAction::OpenUpdate => {
                self.modal = Modal::Update;
                self.upd_msg = "Проверяю GitHub Releases…".into();
                self.emit(json!({ "cmd": "check_update" }));
            }
            HitAction::CheckUpdate => {
                self.upd_msg = "Проверяю GitHub Releases…".into();
                self.emit(json!({ "cmd": "check_update" }));
            }
            HitAction::DownloadUpdate => {
                if !self.upd_asset_url.is_empty() {
                    let u = self.upd_asset_url.clone();
                    self.emit(json!({ "cmd": "download_update", "url": u }));
                }
            }
            HitAction::PinWidget(kind) => {
                self.emit(json!({ "cmd": "pin_widget", "kind": kind }));
            }
            HitAction::CustomizeWidgets => {
                self.emit(json!({ "cmd": "customize_widgets" }));
            }
            HitAction::TrafficDetails => {
                self.traffic_out = "Загружаю статистику…".into();
                self.emit(json!({ "cmd": "traffic_details" }));
            }
            HitAction::CopyCfWorker => {
                self.emit(json!({ "cmd": "copy_cf_worker" }));
            }
            HitAction::Feedback => {
                self.emit(json!({ "cmd": "feedback" }));
            }
        }
    }

    pub fn get_field(&self, key: &str) -> String {
        let s = &self.store.settings;
        match key {
            "blacklist_domains" => s.blacklist_domains.clone(),
            "whitelist_domains" => s.whitelist_domains.clone(),
            "ai_custom_domains" => s.ai_custom_domains.clone(),
            "dpi_addr" => s.dpi_addr.clone(),
            "dpi_gen_sni" => s.dpi_gen.sni.clone(),
            "dpi_gen_timeout" => s.dpi_gen.timeout_ms.to_string(),
            "dpi_gen_max" => s.dpi_gen.max_checks.to_string(),
            "dpi_strat_name" => s
                .dpi_user_strategies
                .iter()
                .find(|u| u.id == self.dpi_editing_strategy_id)
                .map(|u| u.name.clone())
                .unwrap_or_default(),
            "dpi_strat_desc" => s
                .dpi_user_strategies
                .iter()
                .find(|u| u.id == self.dpi_editing_strategy_id)
                .map(|u| u.description.clone())
                .unwrap_or_default(),
            "dpi_strat_args" => s
                .dpi_user_strategies
                .iter()
                .find(|u| u.id == self.dpi_editing_strategy_id)
                .map(|u| u.args.clone())
                .unwrap_or_default(),
            "dpi_blk_name" => s
                .dpi_custom_blocks
                .iter()
                .find(|b| b.id == self.dpi_editing_block_id)
                .map(|b| b.name.clone())
                .unwrap_or_default(),
            "dpi_new_domain" => self.dpi_new_domain_input.clone(),
            "tgws_addr" => s.tgws_addr.clone(),
            "tgws_cf_workers" => s.tgws_cf_workers.clone(),
            "doh_endpoints" => s.doh_endpoints.clone(),
            "ext_socks_addr" => s.ext_socks_addr.clone(),
            _ => String::new(),
        }
    }

    pub fn set_field(&mut self, key: &str, val: String) {
        if self.active_inline_key == key {
            self.active_inline_key.clear();
        }
        if key == "dpi_new_domain" {
            self.dpi_new_domain_input = val;
            self.commit_new_domain();
            self.dirty = true;
            return;
        }
        self.set_field_inner(key, val, true);
    }

    pub fn set_field_live(&mut self, key: &str, val: String) {
        self.set_field_inner(key, val, false);
    }

    fn set_field_inner(&mut self, key: &str, val: String, show_toast: bool) {
        if key == "__apps_search" {
            self.apps_query = val;
            self.modal_scroll = 0.0;
            self.dirty = true;
            return;
        }
        if key == "dpi_new_domain" {
            self.dpi_new_domain_input = val;
            self.dirty = true;
            return;
        }
        let s = &mut self.store.settings;
        match key {
            "blacklist_domains" => s.blacklist_domains = val,
            "whitelist_domains" => s.whitelist_domains = val,
            "ai_custom_domains" => s.ai_custom_domains = val,
            "dpi_addr" => s.dpi_addr = val,
            "dpi_gen_sni" => s.dpi_gen.sni = val,
            "dpi_gen_timeout" => {
                if let Ok(v) = val.trim().parse::<u32>() {
                    s.dpi_gen.timeout_ms = v.clamp(1500, 15000);
                }
            }
            "dpi_gen_max" => {
                if let Ok(v) = val.trim().parse::<u32>() {
                    s.dpi_gen.max_checks = v.clamp(1, 100);
                }
            }
            "dpi_strat_name" => {
                if let Some(u) = s.dpi_user_strategies.iter_mut().find(|u| u.id == self.dpi_editing_strategy_id) {
                    u.name = val;
                }
            }
            "dpi_strat_desc" => {
                if let Some(u) = s.dpi_user_strategies.iter_mut().find(|u| u.id == self.dpi_editing_strategy_id) {
                    u.description = val;
                }
            }
            "dpi_strat_args" => {
                if let Some(u) = s.dpi_user_strategies.iter_mut().find(|u| u.id == self.dpi_editing_strategy_id) {
                    let is_sel = s.dpi_selected_strategy == u.id;
                    u.args = val.clone();
                    if is_sel {
                        s.dpi_preset_or_args = val.clone();
                        s.dpi_saved_fallback_args = val;
                    }
                }
            }
            "dpi_blk_name" => {
                if let Some(b) = s.dpi_custom_blocks.iter_mut().find(|b| b.id == self.dpi_editing_block_id) {
                    b.name = val;
                }
            }
            "tgws_addr" => s.tgws_addr = val,
            "tgws_cf_workers" => s.tgws_cf_workers = val,
            "doh_endpoints" => s.doh_endpoints = val,
            "ext_socks_addr" => s.ext_socks_addr = val,
            _ => return,
        }
        let _ = self.store.save_settings();
        if show_toast {
            self.push_toast("Сохранено");
        }
        self.dirty = true;
    }

    pub fn render(&mut self, r: &mut Renderer) {
        self.hits.clear();
        if self.in_fruit {
            self.fruit.render(r);
            return;
        }

        let w = r.dp_w();
        let h = r.dp_h();
        let top_h = 58.0;
        let nav_h = 64.0;
        r.clear(C_SURFACE);

        // Scrollable content clipped between topbar and bottom nav
        r.push_clip(0.0, top_h, w, h - top_h - nav_h);
        let mut y = top_h + 4.0 - self.scroll;
        let start_y = y;
        let pad = 16.0;
        let cw = w - pad * 2.0;

        match self.page {
            Page::Home => y = self.draw_home(r, pad, cw, y),
            Page::Modules => y = self.draw_modules(r, pad, cw, y),
            Page::Tools => y = self.draw_tools(r, pad, cw, y),
            Page::More => y = self.draw_more(r, pad, cw, y),
        }
        let content_h = (y - start_y) + 20.0;
        let kb_pad = if !self.active_inline_key.is_empty() && self.active_inline_key != "__apps_search" {
            (h * 0.50).max(280.0)
        } else {
            0.0
        };
        let view_h = (h - top_h - nav_h).max(1.0);
        self.view_h = h;
        self.max_scroll = (content_h + kb_pad - view_h).max(0.0);
        if self.scroll > self.max_scroll {
            self.scroll = self.max_scroll;
        }
        r.pop_clip();

        // Top header bar (fixed)
        r.rect(0.0, 0.0, w, top_h, 0.0, C_SURFACE);
        let title = match self.page {
            Page::Home => "Bypass Tunnel",
            Page::Modules => "Модули",
            Page::Tools => "Инструменты",
            Page::More => "Ещё",
        };
        r.text(title, 18.0, 38.0, 22.0, true, C_TEXT);

        let ver_label = format!("v{APP_VERSION}");
        let vw = r.measure_text(&ver_label, 11.5, true) + if self.upd_avail { 34.0 } else { 24.0 };
        let vx = w - 16.0 - vw;
        let vy = 13.0;
        let (vbg, vbd, vfg) = if self.upd_avail {
            (C_LIGHT, C_LIGHT, C_INK)
        } else {
            (C_PILL_BG, C_PILL_B, C_TEXT)
        };
        r.rect_bordered(vx, vy, vw, 32.0, 16.0, vbg, 1.0, vbd);
        let mut tx = vx + 12.0;
        if self.upd_avail {
            r.circle(tx + 3.0, vy + 16.0, 3.0, C_OK_DOT);
            tx += 10.0;
        }
        r.text(&ver_label, tx, vy + 20.5, 11.5, true, vfg);
        self.add_hit(vx, vy, vw, 32.0, false, true, HitAction::OpenUpdate);

        // Bottom navigation bar (fixed, subtle dark pill matching Kotlin)
        let ny = h - nav_h;
        r.rect(0.0, ny, w, nav_h, 0.0, C_NAV);
        let tabs = [
            (Page::Home, "Главная"),
            (Page::Modules, "Модули"),
            (Page::Tools, "Инструменты"),
            (Page::More, "Ещё"),
        ];
        let tw = w / 4.0;
        for (i, (p, lbl)) in tabs.iter().enumerate() {
            let cx = tw * (i as f32 + 0.5);
            let active = self.page == *p;
            let pill_bg = if active { C_NAV_PILL } else { C_NAV };
            let fg = if active { C_TEXT } else { C_NAV_OFF };
            if active {
                r.rect(cx - 26.0, ny + 8.0, 52.0, 28.0, 14.0, C_NAV_PILL);
            }
            match p {
                Page::Home => {
                    if !r.draw_icon(0, cx, ny + 22.0, 22.0, fg) {
                        r.icon_home(cx, ny + 22.0, fg);
                    }
                }
                Page::Modules => {
                    if !r.draw_icon(1, cx, ny + 22.0, 22.0, fg) {
                        r.icon_modules(cx, ny + 22.0, fg, pill_bg);
                    }
                }
                Page::Tools => {
                    if !r.draw_icon(2, cx, ny + 22.0, 22.0, fg) {
                        r.icon_tools(cx, ny + 22.0, fg);
                    }
                }
                Page::More => r.icon_more(cx, ny + 22.0, fg),
            }
            r.text_centered(lbl, cx, ny + 52.0, 11.0, active, fg);
            self.add_hit(tw * i as f32, ny, tw, nav_h, false, true, HitAction::Page(*p));
        }

        // Modal overlay
        if self.modal != Modal::None {
            self.draw_modal(r, w, h);
        }

        // Toast
        if self.toast_timer > 0.0 && !self.toast.is_empty() {
            let tw_b = (r.measure_text(&self.toast, 12.5, false) + 28.0).min(w - 32.0);
            let tx = (w - tw_b) * 0.5;
            let ty = ny - 46.0;
            r.rect_bordered(tx, ty, tw_b, 36.0, 12.0, C_ELEV, 1.0, C_BORDER);
            r.text_ellip(&self.toast, tx + 14.0, ty + 22.5, tw_b - 28.0, 12.5, false, C_TEXT);
        }
    }

    fn draw_home(&mut self, r: &mut Renderer, x: f32, w: f32, mut y: f32) -> f32 {
        let s = self.store.settings.clone();
        let profs = self.profiles();
        let clean_name = if !s.selected_profile.is_empty() {
            s.selected_profile.trim_end_matches(".conf").to_string()
        } else {
            profs.first().map(|p| p.name.trim_end_matches(".conf").to_string()).unwrap_or_else(|| "Нет профилей".into())
        };

        // Light matte Hero card
        let hero_h = if self.vpn.running && (self.vpn.tx_bytes > 0 || self.vpn.rx_bytes > 0) { 166.0 } else { 148.0 };
        r.rect(x, y, w, hero_h, 22.0, C_LIGHT);
        let dot_c = if self.vpn.running { C_OK_DOT } else { C_OFF_DOT };
        r.circle(x + 22.0, y + 32.0, 4.5, dot_c);
        let st_txt = if self.vpn.connecting {
            "Подключение…"
        } else if self.vpn.running {
            "Подключено"
        } else {
            "Отключено"
        };
        r.text(st_txt, x + 35.0, y + 39.0, 21.0, true, C_INK);

        let mlbl = mode_label(&s.routing_mode);
        let mw = r.measure_text(mlbl, 11.0, true) + 24.0;
        r.rect(x + w - 18.0 - mw, y + 19.0, mw, 26.0, 13.0, C_INK);
        r.text_centered(mlbl, x + w - 18.0 - mw * 0.5, y + 36.0, 11.0, true, C_TEXT);
        self.add_hit(x + w - 18.0 - mw, y + 19.0, mw, 26.0, false, false, HitAction::CycleMode);

        let detail = if self.vpn.running {
            if self.vpn.endpoint.is_empty() {
                self.vpn.label.clone()
            } else {
                format!("{} · {}", self.vpn.label, self.vpn.endpoint)
            }
        } else if !self.vpn.error.is_empty() {
            self.vpn.error.clone()
        } else {
            will_launch_text(&s)
        };
        r.text_ellip(&detail, x + 18.0, y + 65.0, w - 36.0, 12.5, false, C_LIGHT_MUTED);

        let mut btn_y = y + hero_h - 64.0;
        if self.vpn.running && (self.vpn.tx_bytes > 0 || self.vpn.rx_bytes > 0) {
            let stats = format!("↑ {}   ↓ {}", fmt_bytes(self.vpn.tx_bytes), fmt_bytes(self.vpn.rx_bytes));
            r.text(&stats, x + 18.0, y + 86.0, 11.5, false, C_LIGHT_MUTED);
            btn_y = y + hero_h - 64.0;
        }
        r.rect(x + 18.0, btn_y, w - 36.0, 48.0, 14.0, C_INK);
        let ptxt = if self.vpn.connecting { "Отмена" } else if self.vpn.running { "Выключить" } else { "Включить" };
        r.text_centered(ptxt, x + w * 0.5, btn_y + 29.0, 14.5, true, C_TEXT);
        self.add_hit(x + 18.0, btn_y, w - 36.0, 48.0, false, false, HitAction::Power);
        y += hero_h + 10.0;

        // Profile picker card
        r.rect(x, y, w, 66.0, 16.0, C_CARD);
        r.text("Профиль AmneziaWG (VPN)", x + 16.0, y + 25.0, 11.5, false, C_TEXT2);
        r.text_ellip(&clean_name, x + 16.0, y + 48.0, w - 108.0, 15.0, true, C_TEXT);
        let pchip = if s.awg_auto_select { "Авто" } else { "Выбор" };
        let pcw = r.measure_text(pchip, 11.0, true) + 22.0;
        r.rect(x + w - 16.0 - pcw, y + 20.0, pcw, 26.0, 13.0, C_LIGHT);
        r.text_centered(pchip, x + w - 16.0 - pcw * 0.5, y + 37.0, 11.0, true, C_INK);
        self.add_hit(x, y, w, 66.0, false, false, HitAction::OpenPicker);
        y += 76.0;

        if !self.vpn.tgws_link.is_empty() {
            r.rect(x, y, w, 62.0, 16.0, C_CARD);
            r.text("Telegram MTProto", x + 16.0, y + 24.0, 11.5, false, C_TEXT2);
            r.text_ellip(&self.vpn.tgws_link, x + 16.0, y + 46.0, w - 104.0, 11.5, false, C_TEXT);
            self.draw_pill(r, x + w - 78.0, y + 15.0, 62.0, 32.0, "Копия", false, false, HitAction::CopyTg);
            y += 72.0;
        }

        if !self.vpn.connecting && !self.vpn.error.is_empty() {
            y = self.draw_mono_card_col(r, x, w, y, "Ошибка", &self.vpn.error, C_ERR);
        }

        // Section label
        r.text("Активные модули", x + 2.0, y + 16.0, 12.0, false, C_TEXT2);
        y += 26.0;

        let wl = s.filter_mode == "whitelist";
        let app_cnt = split_entries(if wl { &s.whitelist_apps } else { &s.blacklist_apps }).len();
        let list_sub = format!(
            "{}{}",
            if wl { "Белый список" } else { "Чёрный список (*.ru)" },
            if app_cnt > 0 { format!(" · прилож.: {app_cnt}") } else { String::new() }
        );
        let (dpi_name, _, _) = self.active_dpi_label();
        let dpi_sub = if s.enable_dpi {
            format!("Стратегия: {dpi_name}")
        } else {
            "Быстрее VPN; если тормозит — AWG".into()
        };
        let ai_sub = if !self.vpn.ai_dns.is_empty() {
            format!("Умный DNS: {}", self.vpn.ai_dns)
        } else {
            "Умный DNS (GeoHide / DoH)".into()
        };
        let tg_sub = if s.enable_tgws { s.tgws_addr.clone() } else { "WS + Cloudflare Workers".into() };

        let rows = [
            ("Чёрный / белый список", list_sub.as_str(), if wl { "Белый" } else { "Чёрный" }, true, ModSub::Lists),
            ("AmneziaWG + DoH", if s.enable_supercell_dns { "AmneziaWG + DoH DNS" } else { "AmneziaWG + DoH" }, if s.enable_awg || s.enable_doh { "Готов" } else { "Выкл" }, s.enable_awg || s.enable_doh, ModSub::Awg),
            ("ИИ (ChatGPT / Claude / Gemini)", ai_sub.as_str(), if s.enable_ai { "Готов" } else { "Выкл" }, s.enable_ai, ModSub::Ai),
            ("CiaDPI", dpi_sub.as_str(), if s.enable_dpi { "Вкл" } else { "Выкл" }, s.enable_dpi, ModSub::Dpi),
            ("Telegram (tg-ws-proxy)", tg_sub.as_str(), if s.enable_tgws { "Вкл" } else { "Выкл" }, s.enable_tgws, ModSub::Tg),
        ];
        for (title, sub, badge, on, target) in rows {
            r.rect(x, y, w, 62.0, 16.0, C_CARD);
            let bw = r.measure_text(badge, 11.0, true) + 20.0;
            r.text_ellip(title, x + 16.0, y + 26.0, w - 42.0 - bw, 14.5, true, C_TEXT);
            r.text_ellip(sub, x + 16.0, y + 46.0, w - 42.0 - bw, 11.5, false, C_TEXT2);
            let bx = x + w - 16.0 - bw;
            r.rect(bx, y + 19.0, bw, 24.0, 12.0, if on { C_LIGHT } else { C_ELEV });
            r.text_centered(badge, bx + bw * 0.5, y + 35.0, 11.0, true, if on { C_INK } else { C_TEXT2 });
            self.add_hit(x, y, w, 62.0, false, false, HitAction::OpenMod(target));
            y += 70.0;
        }
        y
    }

    fn draw_modules(&mut self, r: &mut Renderer, x: f32, w: f32, mut y: f32) -> f32 {
        match self.mod_sub {
            ModSub::None => self.draw_mod_overview(r, x, w, y),
            sub => {
                // Back bar
                r.rect_bordered(x, y, 92.0, 34.0, 12.0, C_CARD, 1.0, C_BORDER);
                r.text_centered("← Назад", x + 46.0, y + 22.0, 12.5, true, C_TEXT);
                self.add_hit(x, y, 92.0, 34.0, false, false, HitAction::ModBack);
                let title = match sub {
                    ModSub::Ai => "ИИ-фикс",
                    ModSub::Dpi => "CiaDPI",
                    ModSub::DpiStrategies => "Стратегии",
                    ModSub::DpiStrategyEdit => "Редактор стратегии",
                    ModSub::DpiGenerator => "Генератор стратегий",
                    ModSub::DpiDomains => "Домены CiaDPI",
                    ModSub::DpiDomainBlock => "Блок доменов",
                    ModSub::Awg => "AmneziaWG (VPN)",
                    ModSub::Tg => "Telegram (tg-ws-proxy)",
                    ModSub::Doh => "DoH DNS и Supercell",
                    ModSub::Lists => "Чёрный / белый список",
                    ModSub::None => "",
                };
                r.text_ellip(title, x + 104.0, y + 23.0, w - 104.0, 17.0, true, C_TEXT);
                y += 46.0;
                match sub {
                    ModSub::Ai => self.draw_sub_ai(r, x, w, y),
                    ModSub::Dpi => self.draw_sub_dpi(r, x, w, y),
                    ModSub::DpiStrategies => self.draw_sub_dpi_strategies(r, x, w, y),
                    ModSub::DpiStrategyEdit => self.draw_sub_dpi_strategy_edit(r, x, w, y),
                    ModSub::DpiGenerator => self.draw_sub_dpi_generator(r, x, w, y),
                    ModSub::DpiDomains => self.draw_sub_dpi_domains(r, x, w, y),
                    ModSub::DpiDomainBlock => self.draw_sub_dpi_domain_block(r, x, w, y),
                    ModSub::Awg => self.draw_sub_awg(r, x, w, y),
                    ModSub::Tg => self.draw_sub_tg(r, x, w, y),
                    ModSub::Doh => self.draw_sub_doh(r, x, w, y),
                    ModSub::Lists => self.draw_sub_lists(r, x, w, y),
                    ModSub::None => y,
                }
            }
        }
    }

    fn draw_mod_overview(&mut self, r: &mut Renderer, x: f32, w: f32, mut y: f32) -> f32 {
        let s = self.store.settings.clone();
        // Routing mode card
        r.rect(x, y, w, 108.0, 18.0, C_CARD);
        r.text("Режим маршрутизации", x + 16.0, y + 26.0, 14.5, true, C_TEXT);
        let modes = [("smart", "Smart"), ("awg_all", "AWG All"), ("dpi_only", "DPI Only")];
        let mut cx = x + 16.0;
        for (id, lbl) in modes {
            let cw = r.measure_text(lbl, 12.0, true) + 26.0;
            self.draw_chip(r, cx, y + 40.0, cw, 30.0, lbl, s.routing_mode == id, HitAction::SetMode(id));
            cx += cw + 8.0;
        }
        let hint = match s.routing_mode.as_str() {
            "awg_all" => "Весь трафик (кроме исключений) через AmneziaWG.",
            "dpi_only" => "Основной трафик и выбранные домены через CiaDPI.",
            _ => "ИИ, чёрный/белый список, автовыбор маршрута.",
        };
        r.text_ellip(hint, x + 16.0, y + 92.0, w - 32.0, 11.5, false, C_TEXT2);
        y += 118.0;

        let bl_cnt = split_entries(&s.blacklist_apps).len();
        let wl_cnt = split_entries(&s.whitelist_apps).len();
        let clean = if !s.selected_profile.is_empty() {
            s.selected_profile.trim_end_matches(".conf").to_string()
        } else {
            self.profiles().first().map(|p| p.name.trim_end_matches(".conf").to_string()).unwrap_or_else(|| "Авто".into())
        };
        let ai_sub = format!("Умный DNS: {}", if !self.vpn.ai_dns.is_empty() { &self.vpn.ai_dns } else if s.ai_dns_mode == "manual" && !s.ai_dns_provider.is_empty() { &s.ai_dns_provider } else { "авто" });
        let (dpi_name, _, _) = self.active_dpi_label();
        let dpi_sub = format!("Стратегия: {dpi_name}");
        let awg_sub = format!("{} · {}", if s.awg_auto_select { "Авто" } else { "Ручной" }, clean);
        let list_sub = format!("Чёрный: {bl_cnt} · Белый: {wl_cnt} прилож.");

        y = self.draw_mcard(r, x, w, y, "ИИ-фикс", &ai_sub, Some(("enable_ai", s.enable_ai)), if s.enable_ai { "Вкл" } else { "Выкл" }, s.enable_ai, ModSub::Ai);
        y = self.draw_mcard(r, x, w, y, "CiaDPI", &dpi_sub, Some(("enable_dpi", s.enable_dpi)), if s.enable_dpi { "Вкл" } else { "Выкл" }, s.enable_dpi, ModSub::Dpi);
        y = self.draw_mcard(r, x, w, y, "AmneziaWG (VPN)", &awg_sub, Some(("enable_awg", s.enable_awg)), if s.enable_awg { "Вкл" } else { "Выкл" }, s.enable_awg, ModSub::Awg);
        y = self.draw_mcard(r, x, w, y, "Telegram (tg-ws-proxy)", "работает отдельно от VPN", Some(("enable_tgws", s.enable_tgws)), if s.enable_tgws { "Вкл" } else { "Выкл" }, s.enable_tgws, ModSub::Tg);
        y = self.draw_mcard(r, x, w, y, "DoH DNS и Supercell", "1.1.1.1 / Supercell DNS", Some(("enable_doh", s.enable_doh)), if s.enable_doh { "Вкл" } else { "Выкл" }, s.enable_doh, ModSub::Doh);
        y = self.draw_mcard(r, x, w, y, "Чёрный / белый список", &list_sub, None, if s.filter_mode == "whitelist" { "Белый" } else { "Чёрный" }, true, ModSub::Lists);
        y
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_mcard(&mut self, r: &mut Renderer, x: f32, w: f32, y: f32, title: &str, sub: &str, sw: Option<(&str, bool)>, badge: &str, on: bool, target: ModSub) -> f32 {
        let h = 114.0;
        r.rect(x, y, w, h, 18.0, C_CARD);
        let bw = r.measure_text(badge, 10.5, true) + 18.0;
        r.rect(x + 16.0, y + 14.0, bw, 20.0, 10.0, if on { C_LIGHT } else { C_ELEV });
        r.text_centered(badge, x + 16.0 + bw * 0.5, y + 27.5, 10.5, true, if on { C_INK } else { C_TEXT2 });
        let sw_space = if sw.is_some() { 64.0 } else { 16.0 };
        r.text_ellip(title, x + 16.0, y + 54.0, w - 16.0 - sw_space, 15.5, true, C_TEXT);
        r.text_ellip(sub, x + 16.0, y + 72.0, w - 16.0 - sw_space, 12.0, false, C_TEXT2);
        if let Some((key, val)) = sw {
            self.draw_switch(r, x + w - 64.0, y + 28.0, val, key);
        }
        r.rect(x, y + 80.0, w, 1.0, 0.0, C_DIV);
        r.text("Настроить", x + 16.0, y + 102.0, 13.0, true, C_TEXT);
        r.icon_chevron_right(x + w - 22.0, y + 97.0, C_TEXT2);
        self.add_hit(x, y + 80.0, w, 34.0, false, false, HitAction::OpenMod(target));
        y + h + 10.0
    }

    fn draw_sub_ai(&mut self, r: &mut Renderer, x: f32, w: f32, mut y: f32) -> f32 {
        let s = self.store.settings.clone();
        y = self.draw_switch_card(r, x, w, y, "Включить обход ИИ", "Smart DNS только для доменов ИИ", "enable_ai", s.enable_ai);
        r.rect(x, y, w, 142.0, 16.0, C_CARD);
        r.text("Сервисы ИИ", x + 16.0, y + 24.0, 14.0, true, C_TEXT);
        let svcs = [("ai_svc_chatgpt", "ChatGPT", s.ai_svc_chatgpt), ("ai_svc_claude", "Claude", s.ai_svc_claude), ("ai_svc_gemini", "Gemini", s.ai_svc_gemini), ("ai_svc_others", "Прочие", s.ai_svc_others)];
        let mut cx = x + 16.0;
        let mut ry = y + 36.0;
        for (k, lbl, on) in svcs {
            let cw = r.measure_text(lbl, 11.5, true) + 22.0;
            if cx + cw > x + w - 16.0 {
                cx = x + 16.0;
                ry += 34.0;
            }
            self.draw_chip(r, cx, ry, cw, 28.0, lbl, on, HitAction::Toggle(k.into()));
            cx += cw + 6.0;
        }
        let acnt = split_entries(&s.ai_apps).len();
        let albl = format!("Выбрать приложения ИИ ({acnt})");
        self.draw_pill(r, x + 16.0, y + 94.0, w - 32.0, 34.0, &albl, false, true, HitAction::OpenApps("ai".into()));
        y += 152.0;

        y = self.draw_field_card(r, x, w, y, "Свои домены ИИ", &s.ai_custom_domains, "ai_custom_domains", false);
        y = self.draw_switch_card(r, x, w, y, "ИИ-программы", "Antigravity, Cursor, OpenCode, Copilot", "ai_svc_apps", s.ai_svc_apps);

        let prov_h = if s.ai_dns_mode == "manual" { 196.0 } else { 126.0 };
        r.rect(x, y, w, prov_h, 16.0, C_CARD);
        let now = if self.vpn.ai_dns.is_empty() { "авто" } else { &self.vpn.ai_dns };
        r.text(&format!("Smart DNS ({now})"), x + 16.0, y + 25.0, 14.0, true, C_TEXT);
        self.draw_chip(r, x + 16.0, y + 36.0, 70.0, 28.0, "Авто", s.ai_dns_mode != "manual", HitAction::SetAiMode("auto"));
        self.draw_chip(r, x + 94.0, y + 36.0, 88.0, 28.0, "Вручную", s.ai_dns_mode == "manual", HitAction::SetAiMode("manual"));
        let mut by = y + 76.0;
        if s.ai_dns_mode == "manual" {
            let mut px = x + 16.0;
            let mut py = y + 72.0;
            for (id, lbl) in [("geohide", "GeoHide"), ("bezmezhau", "Bezmezhau"), ("geodema", "Geodema"), ("malw", "Malw"), ("comss", "Comss")] {
                let cw = r.measure_text(lbl, 11.0, true) + 20.0;
                if px + cw > x + w - 16.0 {
                    px = x + 16.0;
                    py += 32.0;
                }
                self.draw_chip(r, px, py, cw, 26.0, lbl, s.ai_dns_provider == id, HitAction::SetAiProv(id));
                px += cw + 6.0;
            }
            by = y + 144.0;
        }
        let bw3 = (w - 44.0) / 3.0;
        self.draw_pill(r, x + 16.0, by, bw3, 34.0, "Подобрать", true, false, HitAction::AiBest);
        self.draw_pill(r, x + 22.0 + bw3, by, bw3, 34.0, "Проверить", false, true, HitAction::AiProbe);
        self.draw_pill(r, x + 28.0 + bw3 * 2.0, by, bw3, 34.0, "Кэш", false, true, HitAction::AiClear);
        y += prov_h + 10.0;

        if !self.ai_out.is_empty() {
            y = self.draw_mono_card(r, x, w, y, "Результат Smart DNS", &self.ai_out);
        }
        y = self.draw_switch_card(r, x, w, y, "Plain DNS сначала", "GeoHide UDP 53 (быстрее)", "ai_plain_first", s.ai_plain_first);
        y = self.draw_switch_card(r, x, w, y, "Блокировать QUIC", "UDP 443 — переводит ИИ на TCP", "ai_quic_drop", s.ai_quic_drop);
        y = self.draw_switch_card(r, x, w, y, "Fallback на AWG", "При сбое Smart DNS", "ai_fallback_awg", s.ai_fallback_awg);
        y = self.draw_switch_card(r, x, w, y, "Трафик ИИ через AWG", "Проксировать домены ИИ", "ai_route_awg", s.ai_route_awg);
        y
    }

    pub fn on_mod_back(&mut self) -> bool {
        self.close_inline_edit();
        self.scroll = 0.0;
        match self.mod_sub {
            ModSub::None => false,
            ModSub::DpiStrategyEdit => {
                self.mod_sub = ModSub::DpiStrategies;
                self.dirty = true;
                true
            }
            ModSub::DpiStrategies | ModSub::DpiGenerator | ModSub::DpiDomains => {
                self.mod_sub = ModSub::Dpi;
                self.dirty = true;
                true
            }
            ModSub::DpiDomainBlock => {
                self.dpi_new_domain_input.clear();
                self.mod_sub = ModSub::DpiDomains;
                self.dirty = true;
                true
            }
            _ => {
                self.mod_sub = ModSub::None;
                self.dirty = true;
                true
            }
        }
    }

    pub fn reconcile_dpi_strategy(&mut self) {
        let sel = self.store.settings.dpi_selected_strategy.clone();
        if let Some(p) = self.dpi_presets.iter().find(|p| p.id == sel) {
            self.store.settings.dpi_preset_or_args = p.id.clone();
            self.store.settings.dpi_saved_fallback_args = p.args.clone();
            let _ = self.store.save_settings();
            return;
        }
        if let Some(u) = self.store.settings.dpi_user_strategies.iter().find(|u| u.id == sel) {
            self.store.settings.dpi_preset_or_args = u.args.clone();
            self.store.settings.dpi_saved_fallback_args = u.args.clone();
            let _ = self.store.save_settings();
            return;
        }
        if self.dpi_presets.is_empty() {
            return;
        }
        // Built-in strategy disappeared in an update: preserve its args as a user strategy.
        let saved = self.store.settings.dpi_saved_fallback_args.trim().to_string();
        let fallback_args = if !saved.is_empty() {
            saved
        } else if self.store.settings.dpi_preset_or_args.contains('-')
            || self.store.settings.dpi_preset_or_args.contains(' ')
        {
            self.store.settings.dpi_preset_or_args.trim().to_string()
        } else {
            String::new()
        };
        if !fallback_args.is_empty() {
            let new_id = format!("user_{}", now_millis());
            self.store.settings.dpi_user_strategies.push(DpiStrategy {
                id: new_id.clone(),
                name: format!("Сохранённая ({sel})"),
                description: "Автоматически сохранена после обновления".into(),
                args: fallback_args.clone(),
            });
            self.store.settings.dpi_selected_strategy = new_id;
            self.store.settings.dpi_preset_or_args = fallback_args;
            let _ = self.store.save_settings();
            self.push_toast("Старая стратегия сохранена как своя");
        } else {
            self.select_dpi_strategy("auto_chain");
        }
    }

    fn select_dpi_strategy(&mut self, id: &str) {
        if let Some(p) = self.dpi_presets.iter().find(|p| p.id == id) {
            self.store.settings.dpi_selected_strategy = p.id.clone();
            self.store.settings.dpi_preset_or_args = p.id.clone();
            self.store.settings.dpi_saved_fallback_args = p.args.clone();
        } else if let Some(u) = self.store.settings.dpi_user_strategies.iter().find(|u| u.id == id) {
            self.store.settings.dpi_selected_strategy = u.id.clone();
            self.store.settings.dpi_preset_or_args = u.args.clone();
            self.store.settings.dpi_saved_fallback_args = u.args.clone();
        } else {
            self.store.settings.dpi_selected_strategy = id.to_string();
            self.store.settings.dpi_preset_or_args = id.to_string();
        }
        let _ = self.store.save_settings();
    }

    fn upsert_user_strategy(&mut self, name: &str, desc: &str, args: &str) -> String {
        let trimmed = args.trim();
        if let Some(existing) = self.store.settings.dpi_user_strategies.iter().find(|u| u.args.trim() == trimmed) {
            return existing.id.clone();
        }
        let id = format!("user_{}", now_millis());
        self.store.settings.dpi_user_strategies.push(DpiStrategy {
            id: id.clone(),
            name: name.to_string(),
            description: desc.to_string(),
            args: trimmed.to_string(),
        });
        let _ = self.store.save_settings();
        id
    }

    fn active_dpi_label(&self) -> (String, String, bool) {
        let sel = &self.store.settings.dpi_selected_strategy;
        if let Some(u) = self.store.settings.dpi_user_strategies.iter().find(|u| &u.id == sel) {
            return (u.name.clone(), u.args.clone(), true);
        }
        if let Some(p) = self.dpi_presets.iter().find(|p| &p.id == sel) {
            return (p.title.clone(), p.args.clone(), false);
        }
        (self.store.settings.dpi_preset_or_args.clone(), String::new(), false)
    }

    fn dpi_target_options(&self) -> Vec<(String, String)> {
        let mut out = vec![
            ("all".into(), "Все включённые блоки".into()),
            ("youtube".into(), "YouTube".into()),
            ("discord".into(), "Discord".into()),
            ("extra".into(), "Доп. домены".into()),
        ];
        for b in &self.store.settings.dpi_custom_blocks {
            out.push((b.id.clone(), b.name.clone()));
        }
        out
    }

    fn dpi_target_label(&self, id: &str) -> String {
        self.dpi_target_options()
            .into_iter()
            .find(|(k, _)| k == id)
            .map(|(_, v)| v)
            .unwrap_or_else(|| "Все включённые".into())
    }

    fn push_domain_targets(out: &mut Vec<Value>, domains: &[String]) {
        for raw in domains {
            let clean = raw.trim().trim_start_matches("*.").trim_start_matches('.');
            if clean.is_empty() || clean.contains(' ') {
                continue;
            }
            let url = format!("https://{clean}/");
            if !out.iter().any(|v| v.get("url").and_then(|x| x.as_str()) == Some(url.as_str())) {
                out.push(json!({
                    "label": clean,
                    "url": url,
                    "min_bytes": 0,
                    "any_status": true,
                }));
            }
        }
    }

    fn push_yt_targets(out: &mut Vec<Value>) {
        out.push(json!({ "label": "youtube", "url": "https://www.youtube.com/", "min_bytes": 16384, "any_status": false }));
        out.push(json!({ "label": "ytimg", "url": "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg", "min_bytes": 8192, "any_status": false }));
        out.push(json!({ "label": "googlevideo", "url": "https://redirector.googlevideo.com/report_mapping?di=no", "min_bytes": 16, "any_status": false }));
        out.push(json!({ "label": "youtubei", "url": "https://youtubei.googleapis.com/generate_204", "min_bytes": 0, "any_status": true }));
    }

    fn push_dc_targets(out: &mut Vec<Value>) {
        out.push(json!({ "label": "discord", "url": "https://discord.com/api/v9/experiments", "min_bytes": 100, "any_status": false }));
        out.push(json!({ "label": "dc-cdn", "url": "https://cdn.discordapp.com/embed/avatars/0.png", "min_bytes": 500, "any_status": false }));
    }

    fn build_dpi_targets_json(&self) -> Value {
        let s = &self.store.settings;
        let mut out: Vec<Value> = Vec::new();
        match s.dpi_target_block.as_str() {
            "youtube" => Self::push_yt_targets(&mut out),
            "discord" => Self::push_dc_targets(&mut out),
            "extra" => {
                let list = split_entries(&s.dpi_extra_domains);
                Self::push_domain_targets(&mut out, &list);
            }
            "all" => {
                if s.dpi_yt_enabled {
                    Self::push_yt_targets(&mut out);
                }
                if s.dpi_dc_enabled {
                    Self::push_dc_targets(&mut out);
                }
                let extra = split_entries(&s.dpi_extra_domains);
                Self::push_domain_targets(&mut out, &extra);
                for b in &s.dpi_custom_blocks {
                    if b.enabled {
                        Self::push_domain_targets(&mut out, &b.domains);
                    }
                }
            }
            custom_id => {
                if let Some(b) = s.dpi_custom_blocks.iter().find(|b| b.id == custom_id) {
                    Self::push_domain_targets(&mut out, &b.domains);
                }
            }
        }
        // Limit to 12 probes per strategy to keep checks responsive.
        out.truncate(12);
        Value::Array(out)
    }

    fn build_dpi_auto_candidates_json(&self) -> Value {
        let mut cands = Vec::new();
        for u in &self.store.settings.dpi_user_strategies {
            if !u.args.trim().is_empty() {
                cands.push(json!({
                    "id": u.id,
                    "name": u.name,
                    "preset_or_args": u.args,
                }));
            }
        }
        for p in &self.dpi_presets {
            if p.id == "direct" {
                continue;
            }
            cands.push(json!({
                "id": p.id,
                "name": p.title,
                "preset_or_args": p.id,
            }));
        }
        Value::Array(cands)
    }

    fn commit_new_domain(&mut self) {
        let raw = self.dpi_new_domain_input.clone();
        self.dpi_new_domain_input.clear();
        let mut added = 0usize;
        let bid = self.dpi_editing_block_id.clone();
        for part in raw.split(|c: char| matches!(c, '\n' | '\r' | ',' | ';' | ' ' | '\t')) {
            let Some(dom) = normalize_domain(part) else { continue };
            if bid == "__extra" {
                let mut list = split_entries(&self.store.settings.dpi_extra_domains);
                if !list.iter().any(|x| x.eq_ignore_ascii_case(&dom)) {
                    list.push(dom);
                    self.store.settings.dpi_extra_domains = list.join("\n");
                    added += 1;
                }
            } else if let Some(b) = self.store.settings.dpi_custom_blocks.iter_mut().find(|b| b.id == bid) {
                if !b.domains.iter().any(|x| x.eq_ignore_ascii_case(&dom)) {
                    b.domains.push(dom);
                    added += 1;
                }
            }
        }
        if added > 0 {
            let _ = self.store.save_settings();
            self.push_toast(if added == 1 { "Домен добавлен".into() } else { format!("Добавлено: {added}") });
        }
    }

    fn draw_nav_row(&mut self, r: &mut Renderer, x: f32, w: f32, y: f32, title: &str, sub: &str, act: HitAction) -> f32 {
        r.rect(x, y, w, 66.0, 16.0, C_CARD);
        r.text_ellip(title, x + 16.0, y + 27.0, w - 56.0, 14.5, true, C_TEXT);
        r.text_ellip(sub, x + 16.0, y + 47.0, w - 56.0, 11.5, false, C_TEXT2);
        r.icon_chevron_right(x + w - 24.0, y + 33.0, C_TEXT2);
        self.add_hit(x, y, w, 66.0, false, false, act);
        y + 74.0
    }

    fn draw_dpi_target_list(&mut self, r: &mut Renderer, x: f32, w: f32, y: f32) -> f32 {
        let opts = self.dpi_target_options();
        let row_h = 40.0;
        let card_h = 38.0 + opts.len() as f32 * row_h + 6.0;
        r.rect(x, y, w, card_h, 16.0, C_CARD);
        r.text("Цель проверки", x + 16.0, y + 24.0, 13.5, true, C_TEXT);
        let sel = self.store.settings.dpi_target_block.clone();
        let mut ry = y + 36.0;
        for (i, (id, lbl)) in opts.iter().enumerate() {
            let on = &sel == id;
            r.circle(x + 24.0, ry + row_h * 0.5, 5.0, if on { C_LIGHT } else { Color::hex(0x444444) });
            r.text_ellip(lbl, x + 38.0, ry + row_h * 0.5 + 4.5, w - 56.0, 13.0, on, if on { C_TEXT } else { C_TEXT2 });
            if i + 1 < opts.len() {
                r.rect(x + 38.0, ry + row_h - 1.0, w - 54.0, 1.0, 0.0, C_DIV);
            }
            self.add_hit(x + 12.0, ry, w - 24.0, row_h, false, false, HitAction::DpiSetTarget(id.clone()));
            ry += row_h;
        }
        y + card_h + 10.0
    }

    fn draw_sub_dpi(&mut self, r: &mut Renderer, x: f32, w: f32, mut y: f32) -> f32 {
        let s = self.store.settings.clone();
        let (strat_name, _, is_user) = self.active_dpi_label();
        let strat_sub = format!("{} · {}", if is_user { "Своя" } else { "Встроенная" }, strat_name);
        let sw_sub = if self.vpn.running && !self.vpn.dpi_preset.is_empty() {
            format!("Активно: {}", self.vpn.dpi_preset)
        } else {
            "Обход DPI для выбранных блоков доменов".into()
        };
        y = self.draw_switch_card(r, x, w, y, "Включить CiaDPI", &sw_sub, "enable_dpi", s.enable_dpi);

        y = self.draw_nav_row(r, x, w, y, "Стратегии", &strat_sub, HitAction::OpenMod(ModSub::DpiStrategies));

        let g = &s.dpi_gen;
        let mut methods = Vec::new();
        if g.use_fake { methods.push("Fake"); }
        if g.use_split { methods.push("Split"); }
        if g.use_disorder { methods.push("Disorder"); }
        if g.use_oob { methods.push("OOB"); }
        if g.use_tlsrec { methods.push("TLSRec"); }
        if g.use_chains { methods.push("Цепочки"); }
        let gen_sub = format!("SNI: {} · {} мс · {}", g.sni, g.timeout_ms, if methods.is_empty() { "—" } else { methods.first().copied().unwrap_or("") });
        let gen_sub = if methods.len() > 1 {
            format!("{} +{} · {} мс", gen_sub, methods.len() - 1, g.timeout_ms)
        } else {
            gen_sub
        };
        y = self.draw_nav_row(r, x, w, y, "Генератор стратегий", &gen_sub, HitAction::OpenMod(ModSub::DpiGenerator));

        let extra_cnt = split_entries(&s.dpi_extra_domains).len();
        let custom_cnt = s.dpi_custom_blocks.len();
        let dom_sub = format!(
            "YT: {} · DC: {} · блоков: {} · доп.: {}",
            if s.dpi_yt_enabled { "вкл" } else { "выкл" },
            if s.dpi_dc_enabled { "вкл" } else { "выкл" },
            custom_cnt,
            extra_cnt
        );
        y = self.draw_nav_row(r, x, w, y, "Домены", &dom_sub, HitAction::OpenMod(ModSub::DpiDomains));

        y = self.draw_field_card(r, x, w, y, "Адрес локального прокси", &s.dpi_addr, "dpi_addr", false);
        y
    }

    fn draw_sub_dpi_strategies(&mut self, r: &mut Renderer, x: f32, w: f32, mut y: f32) -> f32 {
        let sel = self.store.settings.dpi_selected_strategy.clone();

        // Autoselect block
        y = self.draw_dpi_target_list(r, x, w, y);
        let has_best = !self.dpi_auto_best_id.is_empty() && !self.dpi_auto_running;
        let auto_h = if has_best { 126.0 } else { 84.0 };
        r.rect(x, y, w, auto_h, 16.0, C_CARD);
        r.text("Автоподбор по стратегиям", x + 16.0, y + 24.0, 13.5, true, C_TEXT);
        if self.dpi_auto_running {
            self.draw_pill(r, x + 16.0, y + 38.0, w - 32.0, 36.0, "Остановить подбор", false, true, HitAction::DpiAutoStop);
        } else {
            self.draw_pill(r, x + 16.0, y + 38.0, w - 32.0, 36.0, "Запустить автоподбор", true, false, HitAction::DpiAutoStart);
        }
        if has_best {
            let lbl = format!("Применить: {} ({}%)", self.dpi_auto_best_name, self.dpi_auto_best_pct);
            self.draw_pill(r, x + 16.0, y + 80.0, w - 32.0, 34.0, &lbl, false, true, HitAction::DpiAutoApplyBest);
        }
        y += auto_h + 10.0;
        if !self.dpi_auto_log.is_empty() {
            y = self.draw_mono_card(r, x, w, y, "Результат автоподбора", &self.dpi_auto_log);
        }

        // Create new strategy button
        self.draw_pill(r, x, y, w, 42.0, "+ Создать свою стратегию", false, true, HitAction::DpiNewStrategy);
        y += 52.0;

        // User strategies (vertical)
        let user_list = self.store.settings.dpi_user_strategies.clone();
        if !user_list.is_empty() {
            let row_h = 58.0;
            let card_h = 36.0 + user_list.len() as f32 * row_h + 6.0;
            r.rect(x, y, w, card_h, 16.0, C_CARD);
            r.text(&format!("Мои стратегии ({})", user_list.len()), x + 16.0, y + 24.0, 13.5, true, C_TEXT);
            let mut ry = y + 34.0;
            for (i, u) in user_list.iter().enumerate() {
                let on = u.id == sel;
                r.circle(x + 24.0, ry + row_h * 0.5, 5.0, if on { C_LIGHT } else { Color::hex(0x444444) });
                r.text_ellip(&u.name, x + 38.0, ry + 23.0, w - 108.0, 13.5, on, C_TEXT);
                r.text_ellip(&u.args, x + 38.0, ry + 41.0, w - 108.0, 10.5, false, C_TEXT2);
                self.add_hit(x + 12.0, ry, w - 76.0, row_h, false, false, HitAction::DpiSelectStrategy(u.id.clone()));
                self.draw_pill(r, x + w - 62.0, ry + 14.0, 48.0, 30.0, "Изм.", false, true, HitAction::DpiEditStrategy(u.id.clone()));
                if i + 1 < user_list.len() {
                    r.rect(x + 38.0, ry + row_h - 1.0, w - 54.0, 1.0, 0.0, C_DIV);
                }
                ry += row_h;
            }
            y += card_h + 10.0;
        }

        // Built-in presets (vertical, read-only, copyable)
        let presets = self.dpi_presets.clone();
        if !presets.is_empty() {
            let row_h = 62.0;
            let card_h = 36.0 + presets.len() as f32 * row_h + 6.0;
            r.rect(x, y, w, card_h, 16.0, C_CARD);
            r.text(&format!("Предложенные ({})", presets.len()), x + 16.0, y + 24.0, 13.5, true, C_TEXT);
            let mut ry = y + 34.0;
            for (i, p) in presets.iter().enumerate() {
                let on = p.id == sel;
                r.circle(x + 24.0, ry + row_h * 0.5, 5.0, if on { C_LIGHT } else { Color::hex(0x444444) });
                r.text_ellip(&p.title, x + 38.0, ry + 24.0, w - 118.0, 13.0, on, C_TEXT);
                let sub = if p.description.is_empty() { &p.args } else { &p.description };
                r.text_ellip(sub, x + 38.0, ry + 43.0, w - 118.0, 10.5, false, C_TEXT2);
                self.add_hit(x + 12.0, ry, w - 86.0, row_h, false, false, HitAction::DpiSelectStrategy(p.id.clone()));
                self.draw_pill(
                    r,
                    x + w - 72.0,
                    ry + 16.0,
                    58.0,
                    30.0,
                    "Копия",
                    false,
                    true,
                    HitAction::DpiCopyStrategy {
                        title: p.title.clone(),
                        description: p.description.clone(),
                        args: p.args.clone(),
                    },
                );
                if i + 1 < presets.len() {
                    r.rect(x + 38.0, ry + row_h - 1.0, w - 54.0, 1.0, 0.0, C_DIV);
                }
                ry += row_h;
            }
            y += card_h + 10.0;
        }
        y
    }

    fn draw_sub_dpi_strategy_edit(&mut self, r: &mut Renderer, x: f32, w: f32, mut y: f32) -> f32 {
        let Some(u) = self
            .store
            .settings
            .dpi_user_strategies
            .iter()
            .find(|u| u.id == self.dpi_editing_strategy_id)
            .cloned()
        else {
            r.rect(x, y, w, 64.0, 16.0, C_CARD);
            r.text("Стратегия не найдена", x + 16.0, y + 36.0, 13.5, false, C_TEXT2);
            return y + 74.0;
        };
        let is_active = self.store.settings.dpi_selected_strategy == u.id;
        y = self.draw_field_card(r, x, w, y, "Название", &u.name, "dpi_strat_name", false);
        y = self.draw_field_card(r, x, w, y, "Описание", &u.description, "dpi_strat_desc", false);
        y = self.draw_field_card(r, x, w, y, "Аргументы ciadpi", &u.args, "dpi_strat_args", true);

        self.draw_pill(
            r,
            x,
            y,
            w,
            40.0,
            if is_active { "Активная стратегия" } else { "Сделать активной" },
            !is_active,
            is_active,
            HitAction::DpiSelectStrategy(u.id.clone()),
        );
        y += 48.0;
        let bw2 = (w - 8.0) * 0.5;
        self.draw_pill(
            r,
            x,
            y,
            bw2,
            38.0,
            "Дублировать",
            false,
            true,
            HitAction::DpiCopyStrategy {
                title: u.name.clone(),
                description: u.description.clone(),
                args: u.args.clone(),
            },
        );
        self.draw_pill(r, x + bw2 + 8.0, y, bw2, 38.0, "Удалить", false, true, HitAction::DpiDeleteStrategy(u.id));
        y + 48.0
    }

    fn draw_sub_dpi_generator(&mut self, r: &mut Renderer, x: f32, w: f32, mut y: f32) -> f32 {
        let g = self.store.settings.dpi_gen.clone();

        y = self.draw_dpi_target_list(r, x, w, y);

        let has_best = !self.dpi_gen_best_cmd.is_empty();
        let card_h = if has_best { 126.0 } else { 84.0 };
        r.rect(x, y, w, card_h, 16.0, C_CARD);
        r.text("Запуск генератора", x + 16.0, y + 24.0, 13.5, true, C_TEXT);
        if self.dpi_gen_running {
            self.draw_pill(r, x + 16.0, y + 38.0, w - 32.0, 36.0, "Остановить", false, true, HitAction::DpiGenStop);
        } else {
            self.draw_pill(r, x + 16.0, y + 38.0, w - 32.0, 36.0, "Запустить перебор", true, false, HitAction::DpiGenStart);
        }
        if has_best {
            let bw2 = (w - 40.0) * 0.5;
            self.draw_pill(r, x + 16.0, y + 82.0, bw2, 34.0, "Применить лучшую", true, false, HitAction::DpiGenApplyBest);
            self.draw_pill(r, x + 24.0 + bw2, y + 82.0, bw2, 34.0, "Сохранить в свои", false, true, HitAction::DpiGenSaveBest);
        }
        y += card_h + 10.0;

        if !self.dpi_gen_log.is_empty() {
            y = self.draw_mono_card(r, x, w, y, "Результаты перебора", &self.dpi_gen_log);
        }

        // Collapsible advanced settings accordion
        let active_methods = [g.use_fake, g.use_split, g.use_disorder, g.use_oob, g.use_tlsrec, g.use_chains]
            .iter()
            .filter(|&&b| b)
            .count();
        let adv_sub = format!("SNI: {} · {} мс · методов: {active_methods}/6", g.sni, g.timeout_ms);
        r.rect(x, y, w, 62.0, 16.0, C_CARD);
        r.text_ellip("Доп. параметры", x + 16.0, y + 26.0, w - 56.0, 14.5, true, C_TEXT);
        r.text_ellip(&adv_sub, x + 16.0, y + 45.0, w - 56.0, 11.5, false, C_TEXT2);
        if self.dpi_gen_advanced_open {
            r.icon_chevron_up(x + w - 24.0, y + 31.0, C_TEXT2);
        } else {
            r.icon_chevron_down(x + w - 24.0, y + 31.0, C_TEXT2);
        }
        self.add_hit(x, y, w, 62.0, false, false, HitAction::DpiToggleGenAdvanced);
        y += 70.0;

        if self.dpi_gen_advanced_open {
            y = self.draw_field_card(r, x, w, y, "Fake SNI", &g.sni, "dpi_gen_sni", false);
            y = self.draw_field_card(r, x, w, y, "Таймаут проверки (мс)", &g.timeout_ms.to_string(), "dpi_gen_timeout", false);
            y = self.draw_field_card(r, x, w, y, "Макс. число проверок", &g.max_checks.to_string(), "dpi_gen_max", false);
            y = self.draw_switch_card(r, x, w, y, "Стоп при 100%", "Завершить после рабочей стратегии", "dpi_gen_stop_on_100", g.stop_on_100);

            r.rect(x, y, w, 30.0, 10.0, C_SURFACE);
            r.text("Методы перебора", x + 6.0, y + 20.0, 12.5, true, C_TEXT2);
            y += 30.0;
            y = self.draw_switch_card(r, x, w, y, "Fake / TTL", "Фейковые пакеты (-f / -t)", "dpi_gen_use_fake", g.use_fake);
            y = self.draw_switch_card(r, x, w, y, "Split", "Дробление TCP-потока (-s)", "dpi_gen_use_split", g.use_split);
            y = self.draw_switch_card(r, x, w, y, "Disorder", "Обратный порядок сегментов (-d / -q)", "dpi_gen_use_disorder", g.use_disorder);
            y = self.draw_switch_card(r, x, w, y, "OOB", "Out-Of-Band байты (-o / -q)", "dpi_gen_use_oob", g.use_oob);
            y = self.draw_switch_card(r, x, w, y, "TLSRec", "Разрез TLS record (-r)", "dpi_gen_use_tlsrec", g.use_tlsrec);
            y = self.draw_switch_card(r, x, w, y, "Цепочки (-A)", "Авто-переключение стратегий при сбое", "dpi_gen_use_chains", g.use_chains);
        }
        y
    }

    fn draw_dpi_block_row(&mut self, r: &mut Renderer, x: f32, w: f32, y: f32, id: &str, title: &str, sub: &str, on: bool) -> f32 {
        r.rect(x, y, w, 66.0, 16.0, C_CARD);
        r.text_ellip(title, x + 16.0, y + 27.0, w - 96.0, 14.5, true, C_TEXT);
        r.text_ellip(sub, x + 16.0, y + 47.0, w - 96.0, 11.5, false, C_TEXT2);
        self.add_hit(x, y, w - 76.0, 66.0, false, false, HitAction::DpiOpenBlock(id.to_string()));
        let sx = x + w - 64.0;
        let sy = y + 20.0;
        r.rect(sx, sy, 48.0, 26.0, 13.0, if on { C_LIGHT } else { C_DIV });
        let kx = if on { sx + 26.0 } else { sx + 4.0 };
        r.circle(kx + 9.0, sy + 13.0, 9.0, if on { C_INK } else { C_MUTED });
        self.add_hit(sx - 6.0, sy - 6.0, 60.0, 38.0, false, false, HitAction::DpiToggleBlock(id.to_string()));
        y + 74.0
    }

    fn draw_sub_dpi_domains(&mut self, r: &mut Renderer, x: f32, w: f32, mut y: f32) -> f32 {
        let s = self.store.settings.clone();
        let yt_cnt = split_entries(DEFAULT_YT).len();
        let dc_cnt = split_entries(DEFAULT_DC).len();
        let extra_cnt = split_entries(&s.dpi_extra_domains).len();

        y = self.draw_dpi_block_row(r, x, w, y, "__yt", "YouTube", &format!("Встроенный · доменов: {yt_cnt}"), s.dpi_yt_enabled);
        y = self.draw_dpi_block_row(r, x, w, y, "__dc", "Discord", &format!("Встроенный · доменов: {dc_cnt}"), s.dpi_dc_enabled);

        for b in &s.dpi_custom_blocks {
            let sub = format!("Свой блок · доменов: {}", b.domains.len());
            y = self.draw_dpi_block_row(r, x, w, y, &b.id, &b.name, &sub, b.enabled);
        }

        y = self.draw_nav_row(r, x, w, y, "Доп. домены", &format!("Общий список · доменов: {extra_cnt}"), HitAction::DpiOpenBlock("__extra".into()));

        self.draw_pill(r, x, y, w, 42.0, "+ Создать свой блок доменов", false, true, HitAction::DpiNewBlock);
        y + 52.0
    }

    fn draw_sub_dpi_domain_block(&mut self, r: &mut Renderer, x: f32, w: f32, mut y: f32) -> f32 {
        let bid = self.dpi_editing_block_id.clone();
        let is_yt = bid == "__yt";
        let is_dc = bid == "__dc";
        let is_extra = bid == "__extra";
        let readonly = is_yt || is_dc;

        let (title, enabled, domains) = if is_yt {
            ("YouTube".into(), self.store.settings.dpi_yt_enabled, split_entries(DEFAULT_YT))
        } else if is_dc {
            ("Discord".into(), self.store.settings.dpi_dc_enabled, split_entries(DEFAULT_DC))
        } else if is_extra {
            ("Доп. домены".into(), true, split_entries(&self.store.settings.dpi_extra_domains))
        } else if let Some(b) = self.store.settings.dpi_custom_blocks.iter().find(|b| b.id == bid) {
            (b.name.clone(), b.enabled, b.domains.clone())
        } else {
            r.rect(x, y, w, 64.0, 16.0, C_CARD);
            r.text("Блок не найден", x + 16.0, y + 36.0, 13.5, false, C_TEXT2);
            return y + 74.0;
        };

        if readonly {
            r.rect(x, y, w, 72.0, 16.0, C_CARD);
            r.text_ellip(&title, x + 16.0, y + 28.0, w - 92.0, 15.0, true, C_TEXT);
            r.text("Встроенный блок — можно только выключить", x + 16.0, y + 50.0, 11.5, false, C_TEXT2);
            let sx = x + w - 64.0;
            let sy = y + 22.0;
            r.rect(sx, sy, 48.0, 26.0, 13.0, if enabled { C_LIGHT } else { C_DIV });
            let kx = if enabled { sx + 26.0 } else { sx + 4.0 };
            r.circle(kx + 9.0, sy + 13.0, 9.0, if enabled { C_INK } else { C_MUTED });
            self.add_hit(sx - 6.0, sy - 6.0, 60.0, 38.0, false, false, HitAction::DpiToggleBlock(bid.clone()));
            y += 82.0;
        } else if !is_extra {
            y = self.draw_field_card(r, x, w, y, "Название блока", &title, "dpi_blk_name", false);
            r.rect(x, y, w, 58.0, 16.0, C_CARD);
            r.text("Блок активен", x + 16.0, y + 34.0, 14.0, true, C_TEXT);
            let sx = x + w - 64.0;
            let sy = y + 16.0;
            r.rect(sx, sy, 48.0, 26.0, 13.0, if enabled { C_LIGHT } else { C_DIV });
            let kx = if enabled { sx + 26.0 } else { sx + 4.0 };
            r.circle(kx + 9.0, sy + 13.0, 9.0, if enabled { C_INK } else { C_MUTED });
            self.add_hit(sx - 6.0, sy - 6.0, 60.0, 38.0, false, false, HitAction::DpiToggleBlock(bid.clone()));
            y += 66.0;
        }

        if !readonly {
            let active = self.active_inline_key == "dpi_new_domain";
            r.rect(x, y, w, 78.0, 16.0, C_CARD);
            r.text("Добавить домен", x + 16.0, y + 22.0, 12.0, false, C_TEXT2);
            let bx = x + 12.0;
            let by = y + 32.0;
            let bw = w - 76.0;
            let bh = 36.0;
            r.rect_bordered(bx, by, bw, bh, 11.0, C_ELEV, 1.0, if active { Color::hex(0x5A5A5A) } else { C_DIV });
            if !active {
                let disp = if self.dpi_new_domain_input.trim().is_empty() { "example.com" } else { self.dpi_new_domain_input.trim() };
                r.text_ellip(disp, bx + 12.0, by + 22.5, bw - 24.0, 13.0, false, if self.dpi_new_domain_input.trim().is_empty() { C_MUTED } else { C_TEXT });
            }
            self.add_hit(bx, by, bw, bh, false, false, HitAction::EditField { key: "dpi_new_domain".into(), title: "example.com".into(), multiline: false });
            self.draw_pill(r, x + w - 58.0, by, 46.0, bh, "+", true, false, HitAction::DpiAddDomain);
            y += 86.0;
        }

        // Vertical domain list (one per line)
        let row_h = 44.0;
        let list_h = if domains.is_empty() {
            76.0
        } else {
            36.0 + domains.len() as f32 * row_h + 6.0
        };
        r.rect(x, y, w, list_h, 16.0, C_CARD);
        r.text(&format!("Домены ({})", domains.len()), x + 16.0, y + 24.0, 13.5, true, C_TEXT);
        if domains.is_empty() {
            r.text("Список пуст", x + 16.0, y + 52.0, 12.5, false, C_TEXT2);
        } else {
            let mut ry = y + 34.0;
            for (i, d) in domains.iter().enumerate() {
                r.text_ellip(d, x + 16.0, ry + 27.0, w - if readonly { 32.0 } else { 66.0 }, 13.0, false, C_TEXT);
                if !readonly {
                    self.draw_pill(r, x + w - 48.0, ry + 8.0, 34.0, 28.0, "×", false, true, HitAction::DpiRemoveDomain(i));
                }
                if i + 1 < domains.len() {
                    r.rect(x + 16.0, ry + row_h - 1.0, w - 32.0, 1.0, 0.0, C_DIV);
                }
                ry += row_h;
            }
        }
        y += list_h + 10.0;

        if !readonly && !is_extra {
            self.draw_pill(r, x, y, w, 40.0, "Удалить блок", false, true, HitAction::DpiDeleteBlock(bid));
            y += 48.0;
        }
        y
    }

    fn draw_sub_awg(&mut self, r: &mut Renderer, x: f32, w: f32, mut y: f32) -> f32 {
        let s = self.store.settings.clone();
        y = self.draw_switch_card(r, x, w, y, "Включить AmneziaWG", "Зашифрованный туннель (netstack)", "enable_awg", s.enable_awg);
        y = self.draw_switch_card(r, x, w, y, "Автовыбор (мин. пинг)", "Выбирает быстрый профиль", "awg_auto_select", s.awg_auto_select);
        y = self.draw_switch_card(r, x, w, y, "Отсекать RU-выход", "Проверяет /cdn-cgi/trace", "awg_check_loc", s.awg_check_loc);
        y = self.draw_switch_card(r, x, w, y, "Локальная сеть мимо VPN", "192.168/16 и другие LAN", "bypass_lan", s.bypass_lan);

        r.rect(x, y, w, 92.0, 16.0, C_CARD);
        let cnt = self.profiles().len();
        r.text(&format!("Профили ({cnt})"), x + 16.0, y + 26.0, 14.0, true, C_TEXT);
        let bw3 = (w - 44.0) / 3.0;
        self.draw_pill(r, x + 16.0, y + 42.0, bw3, 34.0, "Выбрать", true, false, HitAction::OpenPicker);
        self.draw_pill(r, x + 22.0 + bw3, y + 42.0, bw3, 34.0, "База ZIP", false, true, HitAction::ImportBase);
        self.draw_pill(r, x + 28.0 + bw3 * 2.0, y + 42.0, bw3, 34.0, "Импорт", false, true, HitAction::ImportConf);
        y += 102.0;

        // AWG Diagnostics (Trace / Speedtest)
        r.rect(x, y, w, 92.0, 16.0, C_CARD);
        r.text("Диагностика туннеля", x + 16.0, y + 25.0, 14.0, true, C_TEXT);
        let bw2 = (w - 40.0) * 0.5;
        self.draw_pill(r, x + 16.0, y + 42.0, bw2, 34.0, "Trace / IP", false, false, HitAction::AwgTrace);
        self.draw_pill(r, x + 24.0 + bw2, y + 42.0, bw2, 34.0, "Спидтест", false, true, HitAction::SpeedTest);
        y += 102.0;
        if !self.awg_out.is_empty() {
            y = self.draw_mono_card(r, x, w, y, "Выходной узел", &self.awg_out);
        }
        if !self.speed_out.is_empty() {
            y = self.draw_mono_card(r, x, w, y, "Спидтест", &self.speed_out);
        }

        r.rect(x, y, w, 120.0, 16.0, C_CARD);
        r.text("Внешний SOCKS5", x + 16.0, y + 24.0, 14.0, true, C_TEXT);
        let mut cx = x + 16.0;
        for (id, lbl) in [("off", "Выкл"), ("ai", "Только ИИ"), ("awg", "Вместо AWG")] {
            let cw = r.measure_text(lbl, 11.5, true) + 22.0;
            self.draw_chip(r, cx, y + 36.0, cw, 28.0, lbl, s.ext_socks_mode == id, HitAction::SetExt(id));
            cx += cw + 6.0;
        }
        let active_ext = self.active_inline_key == "ext_socks_addr";
        let bx = x + 12.0;
        let by = y + 74.0;
        let bw = w - 24.0;
        r.rect_bordered(bx, by, bw, 36.0, 11.0, C_ELEV, 1.0, if active_ext { Color::hex(0x5A5A5A) } else { C_DIV });
        if !active_ext {
            let addr_lbl = if s.ext_socks_addr.is_empty() { "Задать адрес…" } else { &s.ext_socks_addr };
            r.text_ellip(addr_lbl, bx + 12.0, by + 22.5, bw - 24.0, 13.0, false, if s.ext_socks_addr.is_empty() { C_MUTED } else { C_TEXT });
        }
        self.add_hit(bx, by, bw, 36.0, false, false, HitAction::EditField { key: "ext_socks_addr".into(), title: "Внешний SOCKS5".into(), multiline: false });
        y += 130.0;
        y
    }

    fn draw_sub_tg(&mut self, r: &mut Renderer, x: f32, w: f32, mut y: f32) -> f32 {
        let s = self.store.settings.clone();
        y = self.draw_switch_card(r, x, w, y, "Включить Telegram WS", "MTProto/WebSocket прокси", "enable_tgws", s.enable_tgws);
        y = self.draw_field_card(r, x, w, y, "Локальный адрес", &s.tgws_addr, "tgws_addr", false);
        y = self.draw_field_card(r, x, w, y, "Cloudflare Worker", &s.tgws_cf_workers, "tgws_cf_workers", false);
        r.rect(x, y, w, 92.0, 16.0, C_CARD);
        r.text("Свой Cloudflare Worker", x + 16.0, y + 25.0, 14.0, true, C_TEXT);
        let bw2 = (w - 40.0) * 0.5;
        self.draw_pill(r, x + 16.0, y + 40.0, bw2, 36.0, "Код Worker", false, false, HitAction::CopyCfWorker);
        self.draw_pill(r, x + 24.0 + bw2, y + 40.0, bw2, 36.0, "Гайд CF", false, true, HitAction::OpenUrl("https://github.com/Flowseal/tg-ws-proxy/blob/main/docs/RU/CfWorker.md"));
        y += 102.0;
        if !self.vpn.tgws_link.is_empty() {
            y = self.draw_mono_card(r, x, w, y, "MTProto ссылка", &self.vpn.tgws_link);
            let bw = (w - 8.0) * 0.5;
            self.draw_pill(r, x, y, bw, 38.0, "Копировать", true, false, HitAction::CopyTg);
            self.draw_pill(r, x + bw + 8.0, y, bw, 38.0, "Открыть в TG", false, true, HitAction::OpenTg);
            y += 48.0;
        }
        y
    }

    fn draw_sub_doh(&mut self, r: &mut Renderer, x: f32, w: f32, mut y: f32) -> f32 {
        let s = self.store.settings.clone();
        y = self.draw_switch_card(r, x, w, y, "Включить DoH", "Защищённый DNS через HTTPS", "enable_doh", s.enable_doh);
        r.rect(x, y, w, 82.0, 16.0, C_CARD);
        r.text("Быстрые пресеты DoH", x + 16.0, y + 25.0, 13.5, true, C_TEXT);
        let presets = [
            ("Cloudflare", "https://1.1.1.1/dns-query,https://1.0.0.1/dns-query"),
            ("Google", "https://dns.google/dns-query"),
            ("Quad9", "https://dns.quad9.net/dns-query"),
            ("Все", crate::state::DEFAULT_DOH),
        ];
        let mut cx = x + 16.0;
        for (lbl, eps) in presets {
            let cw = r.measure_text(lbl, 11.5, true) + 20.0;
            self.draw_chip(r, cx, y + 38.0, cw, 28.0, lbl, s.doh_endpoints == eps, HitAction::SetDohPreset(eps));
            cx += cw + 6.0;
        }
        y += 92.0;
        y = self.draw_field_card(r, x, w, y, "DoH серверы", &s.doh_endpoints, "doh_endpoints", true);
        y = self.draw_switch_card(r, x, w, y, "Supercell DNS", "Для Brawl Stars / Clash", "enable_supercell_dns", s.enable_supercell_dns);
        y
    }

    fn draw_sub_lists(&mut self, r: &mut Renderer, x: f32, w: f32, mut y: f32) -> f32 {
        let s = self.store.settings.clone();
        r.rect(x, y, w, 82.0, 16.0, C_CARD);
        r.text("Режим фильтрации", x + 16.0, y + 25.0, 14.0, true, C_TEXT);
        self.draw_chip(r, x + 16.0, y + 38.0, 130.0, 30.0, "Чёрный список", s.filter_mode != "whitelist", HitAction::SetFilter("blacklist"));
        self.draw_chip(r, x + 154.0, y + 38.0, 126.0, 30.0, "Белый список", s.filter_mode == "whitelist", HitAction::SetFilter("whitelist"));
        y += 92.0;

        let blc = split_entries(&s.blacklist_apps).len();
        let wlc = split_entries(&s.whitelist_apps).len();
        r.rect(x, y, w, 92.0, 16.0, C_CARD);
        r.text("Приложения", x + 16.0, y + 25.0, 14.0, true, C_TEXT);
        let bw2 = (w - 40.0) * 0.5;
        self.draw_pill(r, x + 16.0, y + 40.0, bw2, 36.0, &format!("Чёрный ({blc})"), true, false, HitAction::OpenApps("blacklist".into()));
        self.draw_pill(r, x + 24.0 + bw2, y + 40.0, bw2, 36.0, &format!("Белый ({wlc})"), false, true, HitAction::OpenApps("whitelist".into()));
        y += 102.0;

        y = self.draw_field_card(r, x, w, y, "Домены — чёрный список", &s.blacklist_domains, "blacklist_domains", true);
        y = self.draw_field_card(r, x, w, y, "Домены — белый список", &s.whitelist_domains, "whitelist_domains", true);
        y
    }

    fn draw_tools(&mut self, r: &mut Renderer, x: f32, w: f32, mut y: f32) -> f32 {
        let bw2 = (w - 40.0) * 0.5;
        let bw3 = (w - 44.0) / 3.0;

        // Widgets card (with Customize dialog!)
        r.rect(x, y, w, 134.0, 18.0, C_CARD);
        r.text("Виджеты на рабочий стол", x + 16.0, y + 26.0, 14.5, true, C_TEXT);
        self.draw_pill(r, x + 16.0, y + 42.0, bw3, 34.0, "Мини 1×1", true, false, HitAction::PinWidget("mini"));
        self.draw_pill(r, x + 22.0 + bw3, y + 42.0, bw3, 34.0, "Кнопка", false, true, HitAction::PinWidget("toggle"));
        self.draw_pill(r, x + 28.0 + bw3 * 2.0, y + 42.0, bw3, 34.0, "Статус", false, true, HitAction::PinWidget("status"));
        self.draw_pill(r, x + 16.0, y + 84.0, w - 32.0, 34.0, "Настроить внешний вид виджетов", false, true, HitAction::CustomizeWidgets);
        y += 144.0;

        // Backup card
        r.rect(x, y, w, 92.0, 18.0, C_CARD);
        r.text("Бэкап (настройки и профили)", x + 16.0, y + 26.0, 14.5, true, C_TEXT);
        self.draw_pill(r, x + 16.0, y + 42.0, bw2, 34.0, "Экспорт JSON", false, false, HitAction::ExportBackup);
        self.draw_pill(r, x + 24.0 + bw2, y + 42.0, bw2, 34.0, "Импорт JSON", false, true, HitAction::ImportBackup);
        y += 102.0;

        // WARP generator card
        let wh = if self.warp_msg.is_empty() { 166.0 } else { 196.0 };
        r.rect(x, y, w, wh, 18.0, C_CARD);
        r.text("Генератор Cloudflare WARP", x + 16.0, y + 26.0, 14.5, true, C_TEXT);

        let mut cx = x + 16.0;
        for (id, lbl) in [("awg2", "AWG 2.0"), ("awg1", "AWG 1.0"), ("wg", "WG")] {
            let cw = r.measure_text(lbl, 11.5, true) + 24.0;
            self.draw_chip(r, cx, y + 40.0, cw, 30.0, lbl, self.warp_type == id, HitAction::SetWarpType(id));
            cx += cw + 8.0;
        }
        let mut dx = x + 16.0;
        for (id, lbl) in [("1111", "1.1.1.1"), ("adguard", "AdGuard"), ("google", "Google")] {
            let cw = r.measure_text(lbl, 11.5, true) + 22.0;
            self.draw_chip(r, dx, y + 78.0, cw, 30.0, lbl, self.warp_dns == id, HitAction::SetWarpDns(id));
            dx += cw + 6.0;
        }
        self.draw_chip(r, dx, y + 78.0, 56.0, 30.0, "IPv6", self.warp_v6, HitAction::ToggleWarpV6);

        self.draw_pill(r, x + 16.0, y + 118.0, 132.0, 34.0, "Сгенерировать", true, false, HitAction::GenWarp);
        self.draw_pill(r, x + 156.0, y + 118.0, 116.0, 34.0, "Базовый ZIP", false, true, HitAction::ImportBase);
        if !self.warp_msg.is_empty() {
            r.text_ellip(&self.warp_msg, x + 16.0, y + 178.0, w - 32.0, 12.0, false, C_OK);
        }
        y += wh + 10.0;

        // Traffic & Diagnostics (single combined card above Flow Log)
        let mut sections: Vec<(&str, Vec<String>, Color)> = Vec::new();
        if !self.speed_out.is_empty() {
            let col = if self.speed_out.starts_with("Ошибка") { C_ERR } else { C_OK };
            sections.push(("Спидтест AWG", self.speed_out.lines().take(3).map(|s| s.to_string()).collect(), col));
        }
        if !self.awg_out.is_empty() {
            let col = if self.awg_out.starts_with("Ошибка") { C_ERR } else { C_TEXT2 };
            sections.push(("Выходной узел (IP)", self.awg_out.lines().take(3).map(|s| s.to_string()).collect(), col));
        }
        if !self.traffic_out.is_empty() {
            sections.push(("Расход по маршрутам и приложениям", self.traffic_out.lines().take(12).map(|s| s.to_string()).collect(), C_TEXT2));
        }
        if !self.probe_text.is_empty() {
            sections.push(("Доступность сайтов", self.probe_text.lines().take(12).map(|s| s.to_string()).collect(), C_TEXT2));
        }

        let extra_h: f32 = if sections.is_empty() {
            0.0
        } else {
            let mut h_acc = 12.0;
            for (_, lines, _) in &sections {
                h_acc += 20.0 + lines.len() as f32 * 14.5 + 10.0;
            }
            h_acc + 6.0
        };
        let th = 166.0 + extra_h;
        r.rect(x, y, w, th, 18.0, C_CARD);
        r.text("Трафик и диагностика", x + 16.0, y + 26.0, 14.5, true, C_TEXT);
        r.text_ellip("Расход, скорость AWG, выходной IP и тест сайтов", x + 16.0, y + 44.0, w - 32.0, 11.0, false, C_TEXT2);
        let tr_txt = if self.vpn.running {
            format!(
                "↑ {}   ↓ {}   Всего: {}",
                fmt_bytes(self.vpn.tx_bytes),
                fmt_bytes(self.vpn.rx_bytes),
                fmt_bytes(self.vpn.tx_bytes + self.vpn.rx_bytes)
            )
        } else {
            "Туннель выключен — включи для статистики".into()
        };
        r.text_ellip(&tr_txt, x + 16.0, y + 64.0, w - 32.0, 12.0, false, C_TEXT2);
        self.draw_pill(r, x + 16.0, y + 78.0, bw2, 34.0, "Трафик", true, false, HitAction::TrafficDetails);
        self.draw_pill(r, x + 24.0 + bw2, y + 78.0, bw2, 34.0, "Спидтест AWG", false, true, HitAction::SpeedTest);
        self.draw_pill(r, x + 16.0, y + 120.0, bw2, 34.0, "Выходной IP", false, true, HitAction::AwgTrace);
        self.draw_pill(r, x + 24.0 + bw2, y + 120.0, bw2, 34.0, "Тест сайтов", false, true, HitAction::Probe);

        if !sections.is_empty() {
            let mut sy = y + 166.0;
            r.rect(x + 16.0, sy, w - 32.0, 1.0, 0.0, C_DIV);
            sy += 12.0;
            let inner_h = extra_h - 14.0;
            r.push_clip(x + 14.0, sy - 4.0, w - 28.0, inner_h);
            for (title, lines, col) in sections {
                r.text_ellip(title, x + 16.0, sy + 11.0, w - 32.0, 11.5, true, C_TEXT);
                sy += 20.0;
                for line in lines {
                    r.text_ellip(&line, x + 16.0, sy + 10.0, w - 32.0, 10.8, false, col);
                    sy += 14.5;
                }
                sy += 10.0;
            }
            r.pop_clip();
        }
        y += th + 10.0;

        // Flow log card with Copy & Export (newest entries first, strictly clipped)
        let log_lines: Vec<String> = if self.raw_log.is_empty() {
            vec!["Лог пуст.".into()]
        } else {
            self.raw_log.lines().rev().take(20).map(|s| s.to_string()).collect()
        };
        let row_h = 14.5;
        let box_h = (log_lines.len() as f32 * row_h + 18.0).clamp(58.0, 320.0);
        let lh = 136.0 + box_h;
        r.rect(x, y, w, lh, 18.0, C_CARD);
        r.text("Лог маршрутов", x + 16.0, y + 26.0, 14.5, true, C_TEXT);
        r.text("Запись лога", x + 16.0, y + 56.0, 13.0, true, C_TEXT);
        r.text("Показывать домены и решения", x + 16.0, y + 72.0, 11.0, false, C_TEXT2);
        self.draw_switch(r, x + w - 64.0, y + 46.0, self.store.settings.flow_log_enabled, "flow_log_enabled");

        let bw4 = (w - 50.0) / 4.0;
        self.draw_pill(r, x + 16.0, y + 86.0, bw4, 30.0, "Обнов.", true, false, HitAction::LogRef);
        self.draw_pill(r, x + 22.0 + bw4, y + 86.0, bw4, 30.0, "Копия", false, false, HitAction::LogCopy);
        self.draw_pill(r, x + 28.0 + bw4 * 2.0, y + 86.0, bw4, 30.0, "Экспорт", false, true, HitAction::LogExp);
        self.draw_pill(r, x + 34.0 + bw4 * 3.0, y + 86.0, bw4, 30.0, "Очист.", false, true, HitAction::LogClr);

        let box_x = x + 16.0;
        let box_y = y + 124.0;
        let box_w = w - 32.0;
        r.rect(box_x, box_y, box_w, box_h, 12.0, C_ELEV);
        r.push_clip(box_x + 4.0, box_y + 4.0, box_w - 8.0, box_h - 8.0);
        for (i, line) in log_lines.iter().enumerate() {
            let ly = box_y + 18.0 + i as f32 * row_h;
            if ly - row_h > box_y + box_h - 4.0 {
                break;
            }
            r.text_ellip(line, box_x + 10.0, ly, box_w - 20.0, 10.2, false, C_TEXT2);
        }
        r.pop_clip();
        y + lh + 10.0
    }

    fn draw_more(&mut self, r: &mut Renderer, x: f32, w: f32, mut y: f32) -> f32 {
        // About card
        r.rect(x, y, w, 198.0, 18.0, C_CARD);
        r.text("Bypass Tunnel · Rust", x + 16.0, y + 26.0, 15.0, true, C_TEXT);
        let vb = format!("v{APP_VERSION}");
        let vbw = r.measure_text(&vb, 10.5, true) + 18.0;
        r.rect(x + w - 16.0 - vbw, y + 12.0, vbw, 22.0, 11.0, C_LIGHT);
        r.text_centered(&vb, x + w - 16.0 - vbw * 0.5, y + 26.5, 10.5, true, C_INK);

        r.text("Pure Rust UI (OpenGL ES 2.0, 0 WebView)", x + 16.0, y + 54.0, 12.0, false, C_TEXT2);
        r.text("Pure Rust Fruit Ninja · ядро: core.aar", x + 16.0, y + 72.0, 12.0, false, C_TEXT2);
        let bw2 = (w - 40.0) * 0.5;
        self.draw_pill(r, x + 16.0, y + 96.0, bw2, 36.0, "Fruit Ninja", true, false, HitAction::OpenFruit);
        self.draw_pill(r, x + 24.0 + bw2, y + 96.0, bw2, 36.0, "Отзыв", false, true, HitAction::Feedback);
        self.draw_pill(r, x + 16.0, y + 142.0, bw2, 36.0, "GitHub", false, true, HitAction::OpenUrl("https://github.com/Korsany/bypass-tunnel"));
        self.draw_pill(r, x + 24.0 + bw2, y + 142.0, bw2, 36.0, "Донат", false, false, HitAction::OpenUrl("https://www.donationalerts.com/r/korsanys"));
        y += 208.0;

        // Puzzle card (Трубы)
        let sz = self.board.size;
        let tile_s = ((w - 56.0 - (sz as f32 - 1.0) * 6.0) / sz as f32).min(60.0);
        let grid_w = sz as f32 * tile_s + (sz as f32 - 1.0) * 6.0;
        let card_h = 102.0 + grid_w + 18.0;
        r.rect(x, y, w, card_h, 18.0, C_CARD);
        r.text("Трубы", x + 16.0, y + 26.0, 15.0, true, C_TEXT);
        let meta = format!("Уровень {} · Баллы: {}{}", self.save.level, self.save.tokens, if self.board.solved { " · Решено!" } else { "" });
        r.text_ellip(&meta, x + 16.0, y + 50.0, w - 180.0, 12.0, false, C_TEXT2);
        r.text_ellip("Нажимай на клетки — соедини вход слева с выходом справа", x + 16.0, y + 72.0, w - 32.0, 11.0, false, C_TEXT2);
        if self.board.solved {
            self.draw_pill(r, x + w - 166.0, y + 24.0, 72.0, 30.0, "Заново", false, true, HitAction::PuzzleReset);
            self.draw_pill(r, x + w - 88.0, y + 24.0, 72.0, 30.0, "Дальше", true, false, HitAction::PuzzleNext);
        } else {
            self.draw_pill(r, x + w - 88.0, y + 24.0, 72.0, 30.0, "Заново", false, true, HitAction::PuzzleReset);
        }

        let gx0 = x + (w - grid_w) * 0.5;
        let gy0 = y + 92.0;
        // Entry arrow (left of top-left tile)
        let in_y = gy0 + tile_s * 0.5;
        r.triangle(gx0 - 12.0, in_y - 5.5, gx0 - 12.0, in_y + 5.5, gx0 - 3.0, in_y, C_OK);
        // Exit arrow (right of bottom-right tile)
        let out_x = gx0 + grid_w;
        let out_y = gy0 + (sz - 1) as f32 * (tile_s + 6.0) + tile_s * 0.5;
        let out_c = if self.board.solved { C_OK } else { C_LIGHT_MUTED };
        r.triangle(out_x + 3.0, out_y - 5.5, out_x + 3.0, out_y + 5.5, out_x + 12.0, out_y, out_c);

        for row in 0..sz {
            for col in 0..sz {
                let i = row * sz + col;
                let tx = gx0 + col as f32 * (tile_s + 6.0);
                let ty = gy0 + row as f32 * (tile_s + 6.0);
                let lit = self.board.lit[i];
                let mask = self.board.tiles[i];
                r.rect_bordered(
                    tx,
                    ty,
                    tile_s,
                    tile_s,
                    10.0,
                    if lit { Color::hex(0x202B1F) } else { C_ELEV },
                    1.0,
                    if lit { C_OK } else { C_BORDER },
                );
                let stroke = if lit { C_OK } else { C_LIGHT };
                let cx = tx + tile_s * 0.5;
                let cy = ty + tile_s * 0.5;
                let half = tile_s * 0.5 - 2.0;
                if mask & 1 != 0 { r.line(cx, cy, cx, cy - half, 5.5, stroke); }
                if mask & 2 != 0 { r.line(cx, cy, cx + half, cy, 5.5, stroke); }
                if mask & 4 != 0 { r.line(cx, cy, cx, cy + half, 5.5, stroke); }
                if mask & 8 != 0 { r.line(cx, cy, cx - half, cy, 5.5, stroke); }
                if mask != 0 { r.circle(cx, cy, 3.8, stroke); }
                self.add_hit(tx, ty, tile_s, tile_s, false, false, HitAction::PuzzleTap(i));
            }
        }
        y += card_h + 10.0;

        // FAQ section
        r.text("Справка (FAQ)", x + 2.0, y + 16.0, 12.0, false, C_TEXT2);
        y += 26.0;
        let faqs = [
            ("Режимы работы", "Smart объединяет ИИ, списки, AWG и CiaDPI.\nAWG All пускает весь трафик через VPN.\nDPI Only — без VPN, только CiaDPI."),
            ("ИИ и Smart DNS", "Smart DNS сверяет ответы с 1.1.1.1.\nВыбери нужные сервисы и приложения\nв Модули → ИИ-фикс."),
            ("Списки и локальная сеть", "Чёрный список пускает *.ru и выбранные\nприложения напрямую мимо туннеля.\nLAN-подсети исключаются в AWG."),
        ];
        for (t, body) in faqs {
            y = self.draw_mono_card(r, x, w, y, t, body);
        }
        y
    }

    fn draw_modal(&mut self, r: &mut Renderer, w: f32, h: f32) {
        r.rect(0.0, 0.0, w, h, 0.0, Color::rgba(0, 0, 0, 175));
        let mw = (w - 32.0).min(410.0);
        let mx = (w - mw) * 0.5;
        let modal = self.modal.clone();

        match modal {
            Modal::None => {}
            Modal::Update => {
                let mh = 186.0;
                let my = (h - mh) * 0.5;
                r.rect_bordered(mx, my, mw, mh, 24.0, C_CARD, 1.0, C_BORDER);
                r.text("Обновление", mx + 20.0, my + 36.0, 18.0, true, C_TEXT);
                let vb = if self.upd_latest.is_empty() { format!("v{APP_VERSION}") } else { format!("v{}", self.upd_latest) };
                let vw = r.measure_text(&vb, 11.0, true) + 20.0;
                r.rect(mx + mw - 20.0 - vw, my + 18.0, vw, 24.0, 12.0, if self.upd_avail { C_LIGHT } else { C_ELEV });
                r.text_centered(&vb, mx + mw - 20.0 - vw * 0.5, my + 34.0, 11.0, true, if self.upd_avail { C_INK } else { C_TEXT2 });
                r.text_ellip(&self.upd_msg, mx + 20.0, my + 78.0, mw - 40.0, 13.0, false, C_TEXT2);
                self.draw_modal_pill(r, mx + 20.0, my + mh - 52.0, 92.0, 34.0, "Проверить", false, true, HitAction::CheckUpdate);
                if !self.upd_asset_url.is_empty() {
                    self.draw_modal_pill(r, mx + mw - 196.0, my + mh - 52.0, 92.0, 34.0, "Установить", true, false, HitAction::DownloadUpdate);
                } else if !self.upd_url.is_empty() {
                    self.draw_modal_pill(r, mx + mw - 188.0, my + mh - 52.0, 82.0, 34.0, "Открыть", true, false, HitAction::OpenUrl("https://github.com/Korsany/bypass-tunnel/releases/latest"));
                }
                self.draw_modal_pill(r, mx + mw - 98.0, my + mh - 52.0, 78.0, 34.0, "Закрыть", false, false, HitAction::CloseModal);
            }
            Modal::Picker => {
                let profs = self.profiles();
                let mh = (h * 0.78).min(560.0);
                let my = (h - mh) * 0.5;
                r.rect_bordered(mx, my, mw, mh, 26.0, C_CARD, 1.0, C_BORDER);
                r.text(&format!("Профили AmneziaWG ({})", profs.len()), mx + 20.0, my + 36.0, 19.0, true, C_TEXT);
                // Auto-select row
                r.text("Автовыбор (мин. пинг)", mx + 20.0, my + 66.0, 13.5, true, C_TEXT);
                r.text("Выбирает профиль с мин. пингом", mx + 20.0, my + 82.0, 11.0, false, C_TEXT2);
                let sx = mx + mw - 66.0;
                let sy = my + 52.0;
                r.rect(sx, sy, 46.0, 26.0, 13.0, if self.store.settings.awg_auto_select { C_LIGHT } else { C_DIV });
                let kx = if self.store.settings.awg_auto_select { sx + 24.0 } else { sx + 4.0 };
                r.circle(kx + 9.0, sy + 13.0, 9.0, if self.store.settings.awg_auto_select { C_INK } else { C_MUTED });
                self.add_hit(sx - 6.0, sy - 6.0, 58.0, 38.0, true, false, HitAction::Toggle("awg_auto_select".into()));

                let list_top = my + 98.0;
                let list_h = mh - 154.0;
                r.rect(mx + 16.0, list_top - 4.0, mw - 32.0, 1.0, 0.0, C_DIV);
                r.push_clip(mx + 10.0, list_top, mw - 20.0, list_h);
                let mut ly = list_top - self.modal_scroll;
                let row_h = 46.0;
                self.modal_max_scroll = (profs.len() as f32 * row_h - list_h).max(0.0);
                for p in &profs {
                    if ly + row_h >= list_top && ly <= list_top + list_h {
                        let sel = p.name == self.store.settings.selected_profile;
                        r.circle(mx + 26.0, ly + 23.0, 5.0, if sel { C_LIGHT } else { Color::hex(0x444444) });
                        r.text_ellip(p.name.trim_end_matches(".conf"), mx + 40.0, ly + 28.0, mw - 146.0, 14.5, sel, C_TEXT);
                        let ptxt = match self.pings.get(&p.name).copied() {
                            Some(ms) if ms > 0 => format!("{ms} ms"),
                            Some(-1) => "офф".into(),
                            _ => "—".into(),
                        };
                        let pw = r.measure_text(&ptxt, 12.0, false);
                        r.text(&ptxt, mx + mw - 54.0 - pw, ly + 27.5, 12.0, false, C_TEXT2);
                        r.text_centered("⋮", mx + mw - 32.0, ly + 28.0, 18.0, true, C_TEXT2);
                        r.rect(mx + 20.0, ly + row_h - 1.0, mw - 40.0, 1.0, 0.0, C_DIV);
                        self.add_hit(mx + 16.0, ly, mw - 66.0, row_h, true, false, HitAction::SelectProfile(p.name.clone()));
                        self.add_hit(mx + mw - 48.0, ly, 36.0, row_h, true, false, HitAction::EditProfileMenu(p.name.clone()));
                    }
                    ly += row_h;
                }
                r.pop_clip();

                r.rect(mx + 16.0, my + mh - 54.0, mw - 32.0, 1.0, 0.0, C_DIV);
                self.draw_modal_pill(r, mx + 20.0, my + mh - 46.0, 74.0, 34.0, "Пинг", false, true, HitAction::PingProfiles);
                self.draw_modal_pill(r, mx + mw - 98.0, my + mh - 46.0, 78.0, 34.0, "Закрыть", false, false, HitAction::CloseModal);
            }
            Modal::Apps(target) => {
                let searching = self.active_inline_key == "__apps_search";
                let mh = (h * 0.80).min(580.0);
                let my = (h * 0.07).max(36.0).min((h - mh) * 0.5);
                r.rect_bordered(mx, my, mw, mh, 26.0, C_CARD, 1.0, C_BORDER);
                let ttl = match target.as_str() {
                    "whitelist" => "Белый список",
                    "ai" => "Приложения ИИ",
                    _ => "Чёрный список",
                };
                r.text(ttl, mx + 20.0, my + 36.0, 18.0, true, C_TEXT);
                if target == "blacklist" {
                    self.draw_modal_pill(r, mx + mw - 66.0, my + 16.0, 46.0, 28.0, "RU", false, true, HitAction::AppsRu);
                }
                // Inline search input box (native EditText overlays this exact rect while active)
                let s_border = if searching { Color::hex(0x5A5A5A) } else { C_DIV };
                r.rect_bordered(mx + 18.0, my + 52.0, mw - 36.0, 38.0, 12.0, C_ELEV, 1.0, s_border);
                if !searching {
                    let s_lbl = if self.apps_query.is_empty() { "Поиск приложений…" } else { &self.apps_query };
                    r.text_ellip(s_lbl, mx + 30.0, my + 76.0, mw - 60.0, 13.5, false, if self.apps_query.is_empty() { C_TEXT2 } else { C_TEXT });
                }
                self.add_hit(mx + 18.0, my + 52.0, mw - 36.0, 38.0, true, false, HitAction::AppsSearch);

                let list_top = my + 100.0;
                let list_h = mh - 158.0;
                let q = self.apps_query.to_lowercase();
                let mut filtered: Vec<AppEntry> = self
                    .apps_cache
                    .iter()
                    .filter(|a| q.is_empty() || a.label.to_lowercase().contains(&q) || a.pkg.to_lowercase().contains(&q))
                    .cloned()
                    .collect();
                filtered.sort_by(|a, b| {
                    let sa = self.apps_selected.contains(&a.pkg);
                    let sb = self.apps_selected.contains(&b.pkg);
                    sb.cmp(&sa).then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
                });

                r.push_clip(mx + 12.0, list_top, mw - 24.0, list_h);
                if self.apps_loading {
                    r.text("Загружаю список…", mx + 24.0, list_top + 28.0, 13.0, false, C_TEXT2);
                } else {
                    let row_h = 52.0;
                    self.modal_max_scroll = (filtered.len() as f32 * row_h - list_h).max(0.0);
                    let mut ly = list_top - self.modal_scroll;
                    for a in &filtered {
                        if ly + row_h >= list_top && ly <= list_top + list_h {
                            let chk = self.apps_selected.contains(&a.pkg);
                            r.rect_bordered(
                                mx + 18.0,
                                ly + 17.0,
                                18.0,
                                18.0,
                                5.0,
                                if chk { C_LIGHT } else { C_ELEV },
                                1.0,
                                if chk { C_LIGHT } else { C_BORDER },
                            );
                            if chk {
                                r.text_centered("✓", mx + 27.0, ly + 31.0, 12.0, true, C_INK);
                            }
                            if !r.draw_app_icon(&a.pkg, mx + 44.0, ly + 10.0, 32.0) {
                                r.rect_bordered(mx + 44.0, ly + 10.0, 32.0, 32.0, 8.0, C_ELEV, 1.0, C_DIV);
                                let init = a.label.chars().next().unwrap_or('?').to_uppercase().to_string();
                                r.text_centered(&init, mx + 60.0, ly + 31.0, 14.0, true, C_TEXT2);
                            }
                            r.text_ellip(&a.label, mx + 86.0, ly + 23.0, mw - 108.0, 13.5, true, C_TEXT);
                            r.text_ellip(&a.pkg, mx + 86.0, ly + 39.0, mw - 108.0, 10.5, false, C_TEXT2);
                            r.rect(mx + 20.0, ly + row_h - 1.0, mw - 40.0, 1.0, 0.0, C_DIV);
                            self.add_hit(mx + 16.0, ly, mw - 32.0, row_h, true, false, HitAction::ToggleApp(a.pkg.clone()));
                        }
                        ly += row_h;
                    }
                }
                r.pop_clip();

                r.rect(mx + 16.0, my + mh - 54.0, mw - 32.0, 1.0, 0.0, C_DIV);
                self.draw_modal_pill(r, mx + 20.0, my + mh - 46.0, 82.0, 34.0, "Отмена", false, false, HitAction::CloseModal);
                self.draw_modal_pill(r, mx + mw - 118.0, my + mh - 46.0, 98.0, 34.0, "Сохранить", true, false, HitAction::AppsSave);
            }
        }
    }

    fn draw_switch(&mut self, r: &mut Renderer, x: f32, y: f32, on: bool, key: &str) {
        r.rect(x, y, 48.0, 26.0, 13.0, if on { C_LIGHT } else { C_DIV });
        let kx = if on { x + 26.0 } else { x + 4.0 };
        r.circle(kx + 9.0, y + 13.0, 9.0, if on { C_INK } else { C_MUTED });
        self.add_hit(x - 6.0, y - 6.0, 60.0, 38.0, false, false, HitAction::Toggle(key.into()));
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_switch_card(&mut self, r: &mut Renderer, x: f32, w: f32, y: f32, title: &str, sub: &str, key: &str, on: bool) -> f32 {
        r.rect(x, y, w, 62.0, 16.0, C_CARD);
        r.text_ellip(title, x + 16.0, y + 26.0, w - 84.0, 14.0, true, C_TEXT);
        r.text_ellip(sub, x + 16.0, y + 45.0, w - 84.0, 11.5, false, C_TEXT2);
        self.draw_switch(r, x + w - 64.0, y + 18.0, on, key);
        y + 70.0
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_field_card(&mut self, r: &mut Renderer, x: f32, w: f32, y: f32, title: &str, val: &str, key: &str, multiline: bool) -> f32 {
        let active = self.active_inline_key == key;
        let box_h = if multiline { 66.0 } else { 36.0 };
        let card_h = 36.0 + box_h + 10.0;
        r.rect(x, y, w, card_h, 16.0, C_CARD);
        r.text(title, x + 16.0, y + 22.0, 12.0, false, C_TEXT2);
        let bx = x + 12.0;
        let by = y + 32.0;
        let bw = w - 24.0;
        r.rect_bordered(bx, by, bw, box_h, 11.0, C_ELEV, 1.0, if active { Color::hex(0x5A5A5A) } else { C_DIV });
        if !active {
            let disp = if val.trim().is_empty() { "Нажми для ввода…" } else { val.trim() };
            r.text_ellip(disp, bx + 12.0, by + box_h * 0.5 + 4.5, bw - 24.0, 13.0, false, if val.trim().is_empty() { C_MUTED } else { C_TEXT });
        }
        self.add_hit(bx, by, bw, box_h, false, false, HitAction::EditField { key: key.into(), title: title.into(), multiline });
        y + card_h + 8.0
    }

    fn draw_mono_card(&self, r: &mut Renderer, x: f32, w: f32, y: f32, title: &str, text: &str) -> f32 {
        self.draw_mono_card_col(r, x, w, y, title, text, C_TEXT)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_mono_card_col(&self, r: &mut Renderer, x: f32, w: f32, y: f32, title: &str, text: &str, title_col: Color) -> f32 {
        let lines: Vec<&str> = text.lines().take(10).collect();
        let h = 44.0 + lines.len() as f32 * 14.5 + 12.0;
        r.rect(x, y, w, h, 16.0, C_CARD);
        r.text(title, x + 16.0, y + 24.0, 13.5, true, title_col);
        for (i, line) in lines.iter().enumerate() {
            r.text_ellip(line, x + 16.0, y + 44.0 + i as f32 * 14.5, w - 32.0, 10.5, false, C_TEXT2);
        }
        y + h + 10.0
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_chip(&mut self, r: &mut Renderer, x: f32, y: f32, w: f32, h: f32, label: &str, on: bool, act: HitAction) {
        r.rect(x, y, w, h, h * 0.5, if on { C_LIGHT } else { C_ELEV });
        r.text_centered(label, x + w * 0.5, y + h * 0.5 + 4.0, 11.5, true, if on { C_INK } else { C_TEXT2 });
        self.add_hit(x, y, w, h, false, false, act);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_pill(&mut self, r: &mut Renderer, x: f32, y: f32, w: f32, h: f32, label: &str, primary: bool, outlined: bool, act: HitAction) {
        if outlined {
            r.rect_bordered(x, y, w, h, 11.0, C_SURFACE, 1.0, C_BORDER);
        } else {
            r.rect(x, y, w, h, 11.0, if primary { C_LIGHT } else { C_ELEV });
        }
        r.text_centered(label, x + w * 0.5, y + h * 0.5 + 4.0, 12.0, true, if primary { C_INK } else { C_TEXT });
        self.add_hit(x, y, w, h, false, false, act);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_modal_pill(&mut self, r: &mut Renderer, x: f32, y: f32, w: f32, h: f32, label: &str, primary: bool, outlined: bool, act: HitAction) {
        if outlined {
            r.rect_bordered(x, y, w, h, 11.0, C_CARD, 1.0, C_BORDER);
        } else {
            r.rect(x, y, w, h, 11.0, if primary { C_LIGHT } else { C_ELEV });
        }
        r.text_centered(label, x + w * 0.5, y + h * 0.5 + 4.0, 12.0, true, if primary { C_INK } else { C_TEXT });
        self.add_hit(x, y, w, h, true, false, act);
    }
}

fn mode_label(m: &str) -> &'static str {
    match m {
        "awg_all" => "AWG All",
        "dpi_only" => "DPI Only",
        _ => "Smart",
    }
}

fn will_launch_text(s: &crate::state::Settings) -> String {
    let mut parts = Vec::new();
    if s.enable_awg { parts.push("VPN"); }
    if s.enable_ai { parts.push("ИИ"); }
    if s.enable_doh { parts.push("DoH"); }
    if s.enable_dpi { parts.push("CiaDPI"); }
    if s.enable_tgws { parts.push("TG"); }
    if parts.is_empty() {
        "Включи хотя бы один модуль".into()
    } else {
        format!("Будет запущено: {}", parts.join(" + "))
    }
}

fn fmt_bytes(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1_048_576 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{:.1} MB", n as f64 / 1_048_576.0)
    }
}
