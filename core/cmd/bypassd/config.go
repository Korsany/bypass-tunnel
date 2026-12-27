//go:build !android

package main

import (
	"archive/zip"
	"bytes"
	_ "embed"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"os/user"
	"path/filepath"
	"runtime"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"bypass-tunnel/core"
)

//go:embed awg-configs-base.zip
var baseAwgZip []byte

const (
	appVersion = "1.3.6"

	defaultDoHEndpoints = "https://1.1.1.1/dns-query,https://1.0.0.1/dns-query,https://cloudflare-dns.com/dns-query,https://dns.google/dns-query"
	defaultBlacklist    = "*.ru, *.su, *.рф"
	defaultDpiYt        = "youtube.com, youtu.be, ytimg.com, googlevideo.com, youtubei.googleapis.com, youtube.googleapis.com, youtube-nocookie.com, ggpht.com"
	defaultDpiDc        = "discord.com, discordapp.com, discordapp.net, discord.gg, discord.media, discordcdn.com, discord.co, discordstatus.com, dis.gd"
	aiChatGpt           = "openai.com, chatgpt.com, oaistatic.com, oaiusercontent.com"
	aiClaude            = "claude.ai, anthropic.com, claudeusercontent.com"
	aiGemini            = "gemini.google.com, bard.google.com, gemini.google, aistudio.google.com, generativelanguage.googleapis.com, ai.google.dev, makersuite.google.com, notebooklm.google.com, jules.google.com, labs.google, robinfrontend-pa.googleapis.com, proactivebackend-pa.googleapis.com, alkalimakersuite-pa.clients6.google.com, geller-pa.googleapis.com"
	aiOthers            = "perplexity.ai, x.ai, grok.com, z.ai, kimi.com, copilot.microsoft.com, cursor.com"
	defaultAiApps       = "com.openai.chatgpt, com.anthropic.claude, com.google.android.apps.bard, ai.perplexity.app.android, ai.x.grok"
)

// Settings mirrors Android AppSettings so desktop and mobile share identical behavior.
type Settings struct {
	RoutingMode        string            `json:"routing_mode"` // "smart", "awg_all", "dpi_only"
	FilterMode         string            `json:"filter_mode"`  // "blacklist", "whitelist"
	BlacklistDomains   string            `json:"blacklist_domains"`
	WhitelistDomains   string            `json:"whitelist_domains"`
	EnableTun          bool              `json:"enable_tun"`
	EnableAwg          bool              `json:"enable_awg"`
	AwgAutoSelect      bool              `json:"awg_auto_select"`
	AutoPauseConflicts bool              `json:"auto_pause_conflicts"`
	EnableDoh          bool              `json:"enable_doh"`
	DohEndpoints       string            `json:"doh_endpoints"`
	EnableSupercellDns bool              `json:"enable_supercell_dns"`
	EnableAi           bool              `json:"enable_ai"`
	AiSvcChatGpt       bool              `json:"ai_svc_chatgpt"`
	AiSvcClaude        bool              `json:"ai_svc_claude"`
	AiSvcGemini        bool              `json:"ai_svc_gemini"`
	AiSvcOthers        bool              `json:"ai_svc_others"`
	AiCustomDomains    string            `json:"ai_custom_domains"`
	AiDnsMode          string            `json:"ai_dns_mode"` // "auto", "manual"
	AiDnsProvider      string            `json:"ai_dns_provider"`
	AiPlainFirst       bool              `json:"ai_plain_first"`
	AiQuicDrop         bool              `json:"ai_quic_drop"`
	AiFallbackAwg      bool              `json:"ai_fallback_awg"`
	AiRouteAwg         bool              `json:"ai_route_awg"`
	EnableDpi          bool              `json:"enable_dpi"`
	DpiAddr            string            `json:"dpi_addr"`
	DpiPresetOrArgs    string            `json:"dpi_preset_or_args"`
	DpiNetworkCache    map[string]string `json:"dpi_network_cache,omitempty"`
	DpiYtDomains       string            `json:"dpi_yt_domains"`
	DpiDcDomains       string            `json:"dpi_dc_domains"`
	DpiExtraDomains    string            `json:"dpi_extra_domains"`
	EnableTgws         bool              `json:"enable_tgws"`
	TgwsAddr           string            `json:"tgws_addr"`
	TgwsCfWorkers      string            `json:"tgws_cf_workers"`
	SelectedProfile    string            `json:"selected_profile"`
	FlowLogEnabled     bool              `json:"flow_log_enabled"`
}

func defaultSettings() Settings {
	return Settings{
		RoutingMode:        "smart",
		FilterMode:         "blacklist",
		BlacklistDomains:   defaultBlacklist,
		EnableTun:          true,
		EnableAwg:          true,
		AwgAutoSelect:      true,
		AutoPauseConflicts: true,
		EnableDoh:          true,
		DohEndpoints:       defaultDoHEndpoints,
		EnableSupercellDns: true,
		EnableAi:           true,
		AiSvcChatGpt:       true,
		AiSvcClaude:        true,
		AiSvcGemini:        true,
		AiSvcOthers:        true,
		AiDnsMode:          "auto",
		AiDnsProvider:      "bezmezhau",
		AiPlainFirst:       false,
		AiQuicDrop:         true,
		AiFallbackAwg:      true,
		AiRouteAwg:         true,
		EnableDpi:          false,
		DpiAddr:            "127.0.0.1:1080",
		DpiPresetOrArgs:    "fake_ttl4_s1",
		DpiNetworkCache:    map[string]string{},
		DpiYtDomains:       defaultDpiYt,
		DpiDcDomains:       defaultDpiDc,
		EnableTgws:         true,
		TgwsAddr:           "127.0.0.1:1443",
		FlowLogEnabled:     true,
	}
}

func normalizeSettings(s *Settings) {
	if s.RoutingMode != "awg_all" && s.RoutingMode != "dpi_only" {
		s.RoutingMode = "smart"
	}
	if s.FilterMode != "whitelist" {
		s.FilterMode = "blacklist"
	}
	if strings.TrimSpace(s.DohEndpoints) == "" {
		s.DohEndpoints = defaultDoHEndpoints
	}
	if strings.TrimSpace(s.DpiAddr) == "" {
		s.DpiAddr = "127.0.0.1:1080"
	}
	if strings.TrimSpace(s.DpiPresetOrArgs) == "" {
		s.DpiPresetOrArgs = "fake_ttl4_s1"
	}
	if s.DpiNetworkCache == nil {
		s.DpiNetworkCache = map[string]string{}
	}
	if strings.TrimSpace(s.TgwsAddr) == "" {
		s.TgwsAddr = "127.0.0.1:1443"
	}
	if s.AiDnsMode != "manual" {
		s.AiDnsMode = "auto"
	}
	if strings.TrimSpace(s.AiDnsProvider) == "" {
		s.AiDnsProvider = "geohide"
	}
}

type ProfileMeta struct {
	Name       string `json:"name"`
	Endpoint   string `json:"endpoint"`
	AwgVersion string `json:"awg_version"`
	MTU        int    `json:"mtu"`
	PingMs     int    `json:"ping_ms"`
}

// configDir resolves the invoking user's config dir even when running elevated via sudo/pkexec.
func configDir() (string, error) {
	if p := strings.TrimSpace(os.Getenv("BYPASS_CONFIG_DIR")); p != "" {
		return p, os.MkdirAll(p, 0o700)
	}
	if uidStr := strings.TrimSpace(os.Getenv("PKEXEC_UID")); uidStr != "" {
		if u, err := user.LookupId(uidStr); err == nil && u.HomeDir != "" {
			dir := filepath.Join(u.HomeDir, ".config", "bypass-tunnel")
			return dir, os.MkdirAll(dir, 0o700)
		}
	}
	if uidStr := strings.TrimSpace(os.Getenv("SUDO_UID")); uidStr != "" {
		if u, err := user.LookupId(uidStr); err == nil && u.HomeDir != "" {
			dir := filepath.Join(u.HomeDir, ".config", "bypass-tunnel")
			return dir, os.MkdirAll(dir, 0o700)
		}
	}
	base, err := os.UserConfigDir()
	if err != nil {
		return "", err
	}
	dir := filepath.Join(base, "bypass-tunnel")
	return dir, os.MkdirAll(dir, 0o700)
}

func chownToInvoker(path string) {
	for _, key := range []string{"PKEXEC_UID", "SUDO_UID"} {
		if uid, err := strconv.Atoi(strings.TrimSpace(os.Getenv(key))); err == nil && uid > 0 {
			gid, _ := strconv.Atoi(strings.TrimSpace(os.Getenv("SUDO_GID")))
			if gid <= 0 {
				if u, err := user.LookupId(strconv.Itoa(uid)); err == nil {
					gid, _ = strconv.Atoi(u.Gid)
				}
			}
			_ = os.Chown(path, uid, gid)
			return
		}
	}
}

func settingsPath() (string, error) {
	dir, err := configDir()
	if err != nil {
		return "", err
	}
	return filepath.Join(dir, "settings.json"), nil
}

func profilesDir() (string, error) {
	dir, err := configDir()
	if err != nil {
		return "", err
	}
	p := filepath.Join(dir, "profiles")
	if err := os.MkdirAll(p, 0o700); err != nil {
		return "", err
	}
	chownToInvoker(p)
	return p, nil
}

func loadSettings() Settings {
	s := defaultSettings()
	path, err := settingsPath()
	if err != nil {
		return s
	}
	if raw, err := os.ReadFile(path); err == nil {
		_ = json.Unmarshal(raw, &s)
	}
	normalizeSettings(&s)
	return s
}

func saveSettings(s Settings) error {
	normalizeSettings(&s)
	path, err := settingsPath()
	if err != nil {
		return err
	}
	data, err := json.MarshalIndent(s, "", "  ")
	if err != nil {
		return err
	}
	if err := os.WriteFile(path, data, 0o600); err != nil {
		return err
	}
	chownToInvoker(path)
	return nil
}

func sanitizeProfileName(name string) string {
	name = strings.TrimSpace(name)
	name = strings.TrimSuffix(name, ".conf")
	name = strings.Map(func(r rune) rune {
		switch {
		case r >= 'a' && r <= 'z', r >= 'A' && r <= 'Z', r >= '0' && r <= '9', r == '-', r == '_', r == '.':
			return r
		default:
			return '_'
		}
	}, name)
	name = strings.Trim(name, "._")
	if name == "" {
		name = "profile"
	}
	return name
}

func listProfiles() []ProfileMeta {
	dir, err := profilesDir()
	if err != nil {
		return []ProfileMeta{}
	}
	entries, err := os.ReadDir(dir)
	if err != nil {
		return []ProfileMeta{}
	}
	out := []ProfileMeta{}
	for _, e := range entries {
		if e.IsDir() || !strings.HasSuffix(strings.ToLower(e.Name()), ".conf") {
			continue
		}
		name := strings.TrimSuffix(e.Name(), filepath.Ext(e.Name()))
		meta := ProfileMeta{Name: name}
		if raw, err := os.ReadFile(filepath.Join(dir, e.Name())); err == nil {
			if infoJSON, err := core.ParseAwgConfigJSON(name, string(raw)); err == nil {
				var parsed struct {
					Endpoint   string `json:"endpoint"`
					AwgVersion string `json:"awg_version"`
					MTU        int    `json:"mtu"`
				}
				if json.Unmarshal([]byte(infoJSON), &parsed) == nil {
					meta.Endpoint = parsed.Endpoint
					meta.AwgVersion = parsed.AwgVersion
					meta.MTU = parsed.MTU
				}
			}
		}
		out = append(out, meta)
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Name < out[j].Name })
	return applyCachedPings(out)
}

func saveProfile(name, confText string) (string, error) {
	clean := sanitizeProfileName(name)
	if strings.TrimSpace(confText) == "" {
		return "", errors.New("пустой конфиг AmneziaWG")
	}
	if _, err := core.ParseAwgConfigJSON(clean, confText); err != nil {
		return "", fmt.Errorf("ошибка конфига: %w", err)
	}
	dir, err := profilesDir()
	if err != nil {
		return "", err
	}
	path := filepath.Join(dir, clean+".conf")
	if err := os.WriteFile(path, []byte(confText), 0o600); err != nil {
		return "", err
	}
	chownToInvoker(path)
	return clean, nil
}

func readProfile(name string) (string, error) {
	clean := sanitizeProfileName(name)
	dir, err := profilesDir()
	if err != nil {
		return "", err
	}
	b, err := os.ReadFile(filepath.Join(dir, clean+".conf"))
	if err != nil {
		return "", err
	}
	return string(b), nil
}

func exportProfile(name, destPath string) error {
	destPath = strings.TrimSpace(destPath)
	if destPath == "" {
		return errors.New("путь не указан")
	}
	txt, err := readProfile(name)
	if err != nil {
		return err
	}
	if err := os.WriteFile(destPath, []byte(txt), 0o600); err != nil {
		return err
	}
	chownToInvoker(destPath)
	return nil
}

func deleteProfile(name string) error {
	clean := sanitizeProfileName(name)
	dir, err := profilesDir()
	if err != nil {
		return err
	}
	return os.Remove(filepath.Join(dir, clean+".conf"))
}

func pausedServicesPath() (string, error) {
	dir, err := configDir()
	if err != nil {
		return "", err
	}
	return filepath.Join(dir, "paused_services.json"), nil
}

func dedupeNonEmpty(in []string) []string {
	seen := map[string]struct{}{}
	out := make([]string, 0, len(in))
	for _, s := range in {
		s = strings.TrimSpace(s)
		if s == "" {
			continue
		}
		if _, ok := seen[s]; ok {
			continue
		}
		seen[s] = struct{}{}
		out = append(out, s)
	}
	return out
}

func loadPausedServices() []string {
	path, err := pausedServicesPath()
	if err != nil {
		return nil
	}
	raw, err := os.ReadFile(path)
	if err != nil {
		return nil
	}
	var list []string
	if json.Unmarshal(raw, &list) != nil {
		return nil
	}
	return dedupeNonEmpty(list)
}

func savePausedServices(list []string) error {
	path, err := pausedServicesPath()
	if err != nil {
		return err
	}
	clean := dedupeNonEmpty(list)
	if len(clean) == 0 {
		_ = os.Remove(path)
		return nil
	}
	data, err := json.MarshalIndent(clean, "", "  ")
	if err != nil {
		return err
	}
	if err := os.WriteFile(path, data, 0o600); err != nil {
		return err
	}
	chownToInvoker(path)
	return nil
}

func appendPausedServices(added []string) []string {
	if len(added) == 0 {
		return loadPausedServices()
	}
	merged := dedupeNonEmpty(append(loadPausedServices(), added...))
	_ = savePausedServices(merged)
	return merged
}

var (
	netKeyMu  sync.Mutex
	netKeyVal string
	netKeyAt  time.Time
)

func detectNetworkKey() string {
	netKeyMu.Lock()
	if netKeyVal != "" && time.Since(netKeyAt) < 15*time.Second {
		v := netKeyVal
		netKeyMu.Unlock()
		return v
	}
	netKeyMu.Unlock()

	key := "default"
	if runtime.GOOS == "linux" {
		if out, err := exec.Command("nmcli", "-t", "-f", "NAME,TYPE", "connection", "show", "--active").Output(); err == nil {
			for _, line := range strings.Split(string(out), "\n") {
				line = strings.TrimSpace(line)
				if line == "" {
					continue
				}
				idx := strings.LastIndex(line, ":")
				if idx <= 0 {
					continue
				}
				name, typ := strings.TrimSpace(line[:idx]), strings.TrimSpace(line[idx+1:])
				if typ == "loopback" || typ == "tun" || typ == "wireguard" || typ == "bridge" {
					continue
				}
				if name != "" {
					key = typ + ":" + name
					break
				}
			}
		}
		if key == "default" {
			if out, err := exec.Command("ip", "route", "show", "default").Output(); err == nil {
				fields := strings.Fields(string(out))
				for i := 0; i+1 < len(fields); i++ {
					if fields[i] == "dev" && fields[i+1] != "" {
						key = "iface:" + fields[i+1]
						break
					}
				}
			}
		}
	}

	netKeyMu.Lock()
	netKeyVal = key
	netKeyAt = time.Now()
	netKeyMu.Unlock()
	return key
}

func importProfilesFromPath(src string) ([]string, error) {
	src = strings.TrimSpace(src)
	if src == "" {
		return nil, errors.New("путь к файлу не указан")
	}
	if strings.HasSuffix(strings.ToLower(src), ".zip") {
		listJSON, err := core.ListProfilesFromZip(src)
		if err != nil {
			return nil, err
		}
		var infos []struct {
			Name string `json:"name"`
		}
		if err := json.Unmarshal([]byte(listJSON), &infos); err != nil {
			return nil, err
		}
		zr, err := zip.OpenReader(src)
		if err != nil {
			return nil, err
		}
		defer zr.Close()
		var imported []string
		for _, f := range zr.File {
			if f.FileInfo().IsDir() || !strings.HasSuffix(strings.ToLower(f.Name), ".conf") {
				continue
			}
			rc, err := f.Open()
			if err != nil {
				continue
			}
			raw, err := io.ReadAll(io.LimitReader(rc, 512<<10))
			_ = rc.Close()
			if err != nil {
				continue
			}
			name := strings.TrimSuffix(filepath.Base(f.Name), filepath.Ext(f.Name))
			if saved, err := saveProfile(name, string(raw)); err == nil {
				imported = append(imported, saved)
			}
		}
		if len(imported) == 0 {
			return nil, errors.New("в архиве не найдено валидных .conf")
		}
		return imported, nil
	}
	raw, err := os.ReadFile(src)
	if err != nil {
		return nil, err
	}
	name := strings.TrimSuffix(filepath.Base(src), filepath.Ext(src))
	saved, err := saveProfile(name, string(raw))
	if err != nil {
		return nil, err
	}
	return []string{saved}, nil
}

func importBaseAwgProfiles() ([]string, error) {
	zr, err := zip.NewReader(bytes.NewReader(baseAwgZip), int64(len(baseAwgZip)))
	if err != nil {
		return nil, err
	}
	var imported []string
	for _, f := range zr.File {
		base := filepath.Base(f.Name)
		if f.FileInfo().IsDir() || !strings.HasSuffix(strings.ToLower(base), ".conf") {
			continue
		}
		if !strings.HasSuffix(base, "_1111.conf") && !strings.HasSuffix(base, "_8888.conf") {
			continue
		}
		rc, err := f.Open()
		if err != nil {
			continue
		}
		raw, err := io.ReadAll(io.LimitReader(rc, 512<<10))
		_ = rc.Close()
		if err != nil {
			continue
		}
		name := strings.TrimSuffix(filepath.Base(f.Name), filepath.Ext(f.Name))
		if saved, err := saveProfile(name, string(raw)); err == nil {
			imported = append(imported, saved)
		}
	}
	if len(imported) == 0 {
		return nil, errors.New("не удалось импортировать базовые профили")
	}
	sort.Strings(imported)
	return imported, nil
}

func exportBackup(destPath string) error {
	destPath = strings.TrimSpace(destPath)
	if destPath == "" {
		return errors.New("путь не указан")
	}
	s := loadSettings()
	sBytes, err := json.MarshalIndent(s, "", "  ")
	if err != nil {
		return err
	}
	f, err := os.Create(destPath)
	if err != nil {
		return err
	}
	defer f.Close()
	zw := zip.NewWriter(f)
	w, err := zw.Create("settings.json")
	if err != nil {
		return err
	}
	if _, err := w.Write(sBytes); err != nil {
		return err
	}
	dir, err := profilesDir()
	if err == nil {
		if entries, err := os.ReadDir(dir); err == nil {
			for _, e := range entries {
				if e.IsDir() || !strings.HasSuffix(strings.ToLower(e.Name()), ".conf") {
					continue
				}
				raw, err := os.ReadFile(filepath.Join(dir, e.Name()))
				if err != nil {
					continue
				}
				pw, err := zw.Create("profiles/" + e.Name())
				if err != nil {
					continue
				}
				_, _ = pw.Write(raw)
			}
		}
	}
	if err := zw.Close(); err != nil {
		return err
	}
	chownToInvoker(destPath)
	return nil
}

func importBackup(srcPath string) (Settings, error) {
	zr, err := zip.OpenReader(strings.TrimSpace(srcPath))
	if err != nil {
		return Settings{}, err
	}
	defer zr.Close()
	s := loadSettings()
	for _, f := range zr.File {
		if f.FileInfo().IsDir() {
			continue
		}
		rc, err := f.Open()
		if err != nil {
			continue
		}
		raw, err := io.ReadAll(io.LimitReader(rc, 2<<20))
		_ = rc.Close()
		if err != nil {
			continue
		}
		switch {
		case f.Name == "settings.json":
			_ = json.Unmarshal(raw, &s)
		case strings.HasPrefix(f.Name, "profiles/") && strings.HasSuffix(strings.ToLower(f.Name), ".conf"):
			name := strings.TrimSuffix(filepath.Base(f.Name), filepath.Ext(f.Name))
			_, _ = saveProfile(name, string(raw))
		}
	}
	normalizeSettings(&s)
	if err := saveSettings(s); err != nil {
		return s, err
	}
	return s, nil
}

func splitEntries(raw string) []string {
	replacer := strings.NewReplacer("\r", "\n", ",", "\n", ";", "\n", " ", "\n")
	lines := strings.Split(replacer.Replace(raw), "\n")
	seen := map[string]struct{}{}
	out := []string{}
	for _, line := range lines {
		item := strings.TrimSpace(line)
		if item == "" {
			continue
		}
		if _, ok := seen[item]; ok {
			continue
		}
		seen[item] = struct{}{}
		out = append(out, item)
	}
	return out
}

func (s Settings) effectiveAiDomains() []string {
	parts := []string{}
	if s.AiSvcChatGpt {
		parts = append(parts, aiChatGpt)
	}
	if s.AiSvcClaude {
		parts = append(parts, aiClaude)
	}
	if s.AiSvcGemini {
		parts = append(parts, aiGemini)
	}
	if s.AiSvcOthers {
		parts = append(parts, aiOthers)
	}
	if s.AiCustomDomains != "" {
		parts = append(parts, s.AiCustomDomains)
	}
	return splitEntries(strings.Join(parts, ","))
}

func (s Settings) buildPolicyJSON() (string, error) {
	baseRaw, err := core.GetPolicyJSON(s.RoutingMode)
	if err != nil {
		return "", err
	}
	obj := map[string]any{}
	if err := json.Unmarshal([]byte(baseRaw), &obj); err != nil {
		return "", err
	}
	obj["filter_mode"] = s.FilterMode
	obj["blacklist"] = map[string]any{
		"domains": splitEntries(s.BlacklistDomains),
		"apps":    []string{},
	}
	obj["whitelist"] = map[string]any{
		"domains": splitEntries(s.WhitelistDomains),
		"apps":    []string{},
	}
	obj["ai_enabled"] = s.EnableAi
	obj["ai_quic_drop"] = s.AiQuicDrop
	obj["ai_fallback_awg"] = s.AiFallbackAwg
	obj["ai_route_awg"] = s.AiRouteAwg
	obj["ai_apps_awg"] = true
	obj["supercell_enabled"] = s.EnableSupercellDns
	obj["ai"] = map[string]any{
		"domains": s.effectiveAiDomains(),
		"apps":    splitEntries(defaultAiApps),
	}

	ytList := splitEntries(s.DpiYtDomains)
	dcList := splitEntries(s.DpiDcDomains)
	if rawSvcs, ok := obj["services"].([]any); ok {
		for _, item := range rawSvcs {
			svc, ok := item.(map[string]any)
			if !ok {
				continue
			}
			id, _ := svc["id"].(string)
			switch id {
			case "youtube":
				if len(ytList) > 0 {
					svc["domains"] = ytList
				}
				if s.EnableDpi && (!s.EnableAwg || s.RoutingMode == "dpi_only") {
					svc["action"] = "dpi"
				}
			case "discord":
				if len(dcList) > 0 {
					svc["domains"] = dcList
				}
				if s.EnableDpi && (!s.EnableAwg || s.RoutingMode == "dpi_only") {
					svc["action"] = "dpi"
				}
			}
		}
	}

	extraList := splitEntries(s.DpiExtraDomains)
	if len(extraList) > 0 {
		action := "awg"
		if s.EnableDpi && (!s.EnableAwg || s.RoutingMode == "dpi_only") {
			action = "dpi"
		}
		custom := make([]map[string]any, 0, len(extraList))
		for _, pat := range extraList {
			custom = append(custom, map[string]any{
				"pattern": pat,
				"kind":    "domain",
				"action":  action,
			})
		}
		obj["custom"] = custom
	}

	data, err := json.Marshal(obj)
	if err != nil {
		return "", err
	}
	return string(data), nil
}

func (s Settings) preferredAiDNS() string {
	if s.AiDnsMode == "manual" || !s.AiPlainFirst {
		return s.AiDnsProvider
	}
	return ""
}
