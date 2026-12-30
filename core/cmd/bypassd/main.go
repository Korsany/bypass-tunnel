//go:build !android

// bypassd is the desktop daemon and its command line client.
//
//	bypassd serve
//	bypassd ctl up [-tun] [-conf file.conf] [-dpi=false] [-tgws=false]
//	bypassd ctl down | status | log | scan | stop <id> | quit
//
// Protocol (for GUI/TUI): one JSON Request line over 127.0.0.1:47811, one JSON Response line back.
package main

import (
	"bufio"
	"crypto/rand"
	"crypto/subtle"
	"encoding/hex"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"net"
	"os"
	"os/signal"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"syscall"
	"time"

	"bypass-tunnel/core"
	"bypass-tunnel/core/desktop"
)

const addr = "127.0.0.1:47811"

type Request struct {
	Token    string    `json:"token"`
	Cmd      string    `json:"cmd"`
	Tun      bool      `json:"tun,omitempty"`
	DPI      bool      `json:"dpi,omitempty"`
	TGWS     bool      `json:"tgws,omitempty"`
	Force    bool      `json:"force,omitempty"`
	Conf     string    `json:"conf,omitempty"`
	ID       string    `json:"id,omitempty"`
	Path     string    `json:"path,omitempty"`
	Name     string    `json:"name,omitempty"`
	Service  string    `json:"service,omitempty"`
	Text     string    `json:"text,omitempty"`
	Enabled  bool      `json:"enabled,omitempty"`
	WarpType string    `json:"warp_type,omitempty"`
	WarpDNS  string    `json:"warp_dns,omitempty"`
	WarpIPv6 bool      `json:"warp_ipv6,omitempty"`
	Settings *Settings `json:"settings,omitempty"`
}

type Status struct {
	Running        bool     `json:"running"`
	Elevated       bool     `json:"elevated"`
	Version        string   `json:"version"`
	Tun            bool     `json:"tun"`
	DPI            bool     `json:"dpi"`
	TGWS           bool     `json:"tgws"`
	AWG            bool     `json:"awg"`
	DoH            bool     `json:"doh"`
	DPIAddr        string   `json:"dpi_addr,omitempty"`
	DPIPreset      string   `json:"dpi_preset,omitempty"`
	TGWSLink       string   `json:"tgws_link,omitempty"`
	AIDNS          string   `json:"ai_dns,omitempty"`
	ProfileName    string   `json:"profile_name,omitempty"`
	Endpoint       string   `json:"endpoint,omitempty"`
	ExitLoc        string   `json:"exit_loc,omitempty"`
	NetKey         string   `json:"net_key,omitempty"`
	PausedServices []string `json:"paused_services,omitempty"`
	EngineInfo     string   `json:"engine_info,omitempty"`
}

type Response struct {
	OK             bool               `json:"ok"`
	Error          string             `json:"error,omitempty"`
	Message        string             `json:"message,omitempty"`
	Status         Status             `json:"status"`
	Settings       *Settings          `json:"settings,omitempty"`
	Profiles       []ProfileMeta      `json:"profiles,omitempty"`
	Text           string             `json:"text,omitempty"`
	Log            json.RawMessage    `json:"log,omitempty"`
	Data           json.RawMessage    `json:"data,omitempty"`
	Conflicts      []desktop.Conflict `json:"conflicts,omitempty"`
	PausedServices []string           `json:"paused_services,omitempty"`
}

type daemon struct {
	mu         sync.Mutex
	tun        *desktop.Tunnel
	settings   Settings
	status     Status
	lastNetKey string
}

func (d *daemon) syncStatus() {
	d.status.Elevated = isElevated()
	d.status.Version = appVersion
	d.status.DoH = core.IsDoHRunning()
	d.status.DPI = core.IsDPIRunning()
	if d.status.DPI {
		d.status.DPIAddr = core.DPIListenAddr()
		d.status.DPIPreset = core.DPIActivePreset()
	} else {
		d.status.DPIAddr = ""
		d.status.DPIPreset = ""
	}
	d.status.TGWS = core.IsTGWSRunning()
	if d.status.TGWS {
		d.status.TGWSLink = core.TGWSProxyLink()
	} else {
		d.status.TGWSLink = ""
	}
	d.status.AWG = core.IsAWGRunning()
	if d.status.AWG {
		d.status.ProfileName = core.CurrentProfile()
	}
	d.status.AIDNS = core.ActiveAIDNSProvider()
	d.status.NetKey = detectNetworkKey()
	d.status.PausedServices = loadPausedServices()
	d.status.EngineInfo = fmt.Sprintf(
		"engine: Go + gVisor netstack + amneziawg-go/v3 + ciadpi v17.3\n"+
			"mode:   %s\n"+
			"router: %s\n"+
			"awg:    %s\n"+
			"doh:    %s\n"+
			"tgws:   %s\n"+
			"dpi:    %s\n"+
			"ai_dns: %s\n"+
			"net:    %s\n"+
			"elevated: %v",
		core.CurrentMode(),
		onOff(core.IsRouterRunning()),
		awgLabel(),
		onOff(core.IsDoHRunning()),
		onOff(core.IsTGWSRunning()),
		dpiLabel(),
		nonEmpty(core.ActiveAIDNSProvider(), "auto"),
		d.status.NetKey,
		d.status.Elevated,
	)
}

func onOff(v bool) string {
	if v {
		return "up"
	}
	return "down"
}

func nonEmpty(v, fallback string) string {
	if strings.TrimSpace(v) == "" {
		return fallback
	}
	return v
}

func awgLabel() string {
	if core.IsAWGRunning() {
		return "up (" + core.CurrentProfile() + ")"
	}
	return "down"
}

func dpiLabel() string {
	if core.IsDPIRunning() {
		return "up (" + core.DPIActivePreset() + ")"
	}
	return "down"
}

func (d *daemon) applyPolicyLive() error {
	polJSON, err := d.settings.buildPolicyJSON()
	if err != nil {
		return err
	}
	if err := core.SetPolicyJSON(polJSON); err != nil {
		return err
	}
	core.SetAIConfig(d.settings.AiPlainFirst, d.settings.preferredAiDNS())
	core.SetExternalSOCKS(d.settings.ExtSocksAddr, d.settings.ExtSocksMode)
	core.SetFlowLogEnabled(d.settings.FlowLogEnabled)
	return nil
}

func (d *daemon) stopEngine() {
	if d.tun != nil {
		d.tun.Close()
		d.tun = nil
	}
	_ = core.Stop()
	d.status = Status{Elevated: isElevated(), Version: appVersion}
}

func restorePausedServices() (restored []string, failed []string, err error) {
	paused := loadPausedServices()
	if len(paused) == 0 {
		return nil, nil, nil
	}
	var errs []error
	for _, svc := range paused {
		if rErr := desktop.Restore([]string{svc}); rErr != nil {
			failed = append(failed, svc)
			errs = append(errs, rErr)
		} else {
			restored = append(restored, svc)
		}
	}
	_ = savePausedServices(failed)
	return restored, failed, errors.Join(errs...)
}

func (d *daemon) down() {
	stopZapret()
	d.stopEngine()
	_, _, _ = restorePausedServices()
}

func pickFreeUDPAndTCP(preferred string) string {
	if pc, err := net.ListenPacket("udp", preferred); err == nil {
		_ = pc.Close()
		if ln, err := net.Listen("tcp", preferred); err == nil {
			_ = ln.Close()
			return preferred
		}
	}
	return "127.0.0.1:0"
}

func pickFreeTCP(preferred, fallback string) string {
	cand := strings.TrimSpace(preferred)
	if cand == "" {
		cand = fallback
	}
	if ln, err := net.Listen("tcp", cand); err == nil {
		_ = ln.Close()
		return cand
	}
	host, _, err := net.SplitHostPort(cand)
	if err != nil || host == "" {
		host = "127.0.0.1"
	}
	if ln, err := net.Listen("tcp", net.JoinHostPort(host, "0")); err == nil {
		addr := ln.Addr().String()
		_ = ln.Close()
		return addr
	}
	return cand
}

func (d *daemon) up(r Request) (err error) {
	d.stopEngine()
	s := d.settings
	if r.Settings != nil {
		s = *r.Settings
		normalizeSettings(&s)
		d.settings = s
		_ = saveSettings(s)
	}

	netKey := detectNetworkKey()
	if netKey != d.lastNetKey {
		d.lastNetKey = netKey
		if cached := strings.TrimSpace(s.DpiNetworkCache[netKey]); cached != "" && cached != s.DpiPresetOrArgs && r.Settings == nil {
			s.DpiPresetOrArgs = cached
			d.settings.DpiPresetOrArgs = cached
			_ = saveSettings(d.settings)
		}
	}

	useTun := r.Tun || s.EnableTun
	useDPI := r.DPI || s.EnableDpi
	useTGWS := r.TGWS || s.EnableTgws
	confText := strings.TrimSpace(r.Conf)
	profileName := ""
	useAwgFromProfiles := confText == "" && s.EnableAwg && useTun
	if useAwgFromProfiles && s.SelectedProfile != "" {
		if raw, rErr := readProfile(s.SelectedProfile); rErr == nil {
			confText = raw
			profileName = s.SelectedProfile
		}
	}
	if confText != "" {
		useTun = true
		if profileName == "" {
			profileName = "desktop"
		}
	}
	if !useTun && !useDPI && !useTGWS {
		return errors.New("включите хотя бы один модуль (TUN, ciadpi или Telegram)")
	}
	defer func() {
		if err != nil {
			d.down()
		}
	}()

	if err = d.applyPolicyLive(); err != nil {
		return err
	}

	// Auto-pause conflicting bypass/VPN services before opening TUN (restored automatically on down/quit).
	if useTun && s.AutoPauseConflicts && isElevated() {
		if stopped, _ := desktop.StopAll(); len(stopped) > 0 {
			appendPausedServices(stopped)
		}
	}

	type awgCandidate struct {
		name     string
		confText string
		endpoint string
	}
	var candidates []awgCandidate
	if confText != "" && !useAwgFromProfiles {
		var info struct{ Endpoint string }
		raw, pErr := core.ParseAwgConfigJSON(profileName, confText)
		if pErr != nil {
			return pErr
		}
		if err = json.Unmarshal([]byte(raw), &info); err != nil {
			return err
		}
		ep, rErr := core.ResolveEndpoint(info.Endpoint)
		if rErr != nil {
			return rErr
		}
		candidates = append(candidates, awgCandidate{name: profileName, confText: confText, endpoint: ep})
	} else if useAwgFromProfiles {
		profiles := listProfiles()
		if s.AwgAutoSelect && len(profiles) > 1 {
			hasCached := false
			for _, p := range profiles {
				if p.PingMs > 0 {
					hasCached = true
					break
				}
			}
			if !hasCached {
				var prot core.Protector
				if d.tun != nil {
					prot = d.tun.Protector
				}
				profiles = measureProfilePings(profiles, false, prot)
			}
			profiles = sortProfilesByPing(profiles)
		}
		orderedNames := make([]string, 0, len(profiles)+1)
		seen := map[string]struct{}{}
		if s.SelectedProfile != "" {
			orderedNames = append(orderedNames, s.SelectedProfile)
			seen[s.SelectedProfile] = struct{}{}
		}
		if s.AwgAutoSelect {
			for _, p := range profiles {
				if p.PingMs < 0 {
					continue
				}
				if _, ok := seen[p.Name]; ok {
					continue
				}
				orderedNames = append(orderedNames, p.Name)
				seen[p.Name] = struct{}{}
				if len(orderedNames) >= 5 {
					break
				}
			}
		}
		var lastErr error
		for _, name := range orderedNames {
			rawConf, rErr := readProfile(name)
			if rErr != nil {
				lastErr = rErr
				continue
			}
			infoRaw, pErr := core.ParseAwgConfigJSON(name, rawConf)
			if pErr != nil {
				lastErr = pErr
				continue
			}
			var info struct{ Endpoint string }
			if err = json.Unmarshal([]byte(infoRaw), &info); err != nil {
				lastErr = err
				continue
			}
			ep, rErr := core.ResolveEndpoint(info.Endpoint)
			if rErr != nil {
				lastErr = rErr
				continue
			}
			candidates = append(candidates, awgCandidate{name: name, confText: rawConf, endpoint: ep})
		}
		if len(candidates) == 0 && lastErr != nil {
			return lastErr
		}
	}

	var protector core.Protector
	if useTun {
		if d.tun, err = desktop.Open(); err != nil {
			return fmt.Errorf("не удалось открыть TUN (запусти с правами root/администратора): %w", err)
		}
		protector = d.tun.Protector
		d.status.Tun = true
		if s.EnableDoh {
			// Always bind to an ephemeral loopback port in TUN mode so systemd-resolved
			// (which may point at 127.0.0.1:5335 from zapret/doh-resolver) cannot bypass
			// 10.0.0.1 and the AI Smart DNS router.
			if _, err = core.StartDoH("127.0.0.1:0", s.DohEndpoints, protector); err != nil {
				return err
			}
		}
	}
	if useDPI && (!useTun || desktop.DPIInTunnel) {
		dpiBind := pickFreeTCP(s.DpiAddr, "127.0.0.1:1080")
		if err = checkDPIArgs(s.DpiPresetOrArgs, isElevated()); err != nil {
			return err
		}
		if err = core.StartDPI(dpiBind, s.DpiPresetOrArgs, os.TempDir(), protector); err != nil {
			return err
		}
	}
	if useTGWS {
		secret, sErr := tgwsSecret()
		if sErr != nil {
			return sErr
		}
		tgBind := pickFreeTCP(s.TgwsAddr, "127.0.0.1:1443")
		if _, err = core.StartTGWS(tgBind, secret, s.TgwsCfWorkers, protector); err != nil {
			return err
		}
	}
	if len(candidates) > 0 {
		var awgErr error
		connected := false
		for idx, c := range candidates {
			if startErr := core.StartAWGNetstack(c.name, c.confText, c.endpoint, protector); startErr != nil {
				awgErr = startErr
				continue
			}
			exitLoc := ""
			if s.AwgCheckLoc && s.AwgAutoSelect && len(candidates) > 1 {
				var trace struct {
					OK    bool   `json:"ok"`
					Loc   string `json:"loc"`
					Error string `json:"error"`
				}
				_ = json.Unmarshal([]byte(core.ProbeAWGTraceJSON(5000)), &trace)
				if !trace.OK {
					awgErr = fmt.Errorf("%s: %s", c.name, trace.Error)
					if idx < len(candidates)-1 {
						continue
					}
				} else if trace.Loc == "RU" && idx < len(candidates)-1 {
					awgErr = fmt.Errorf("%s: exit loc=RU", c.name)
					continue
				}
				exitLoc = trace.Loc
			} else if s.AwgCheckLoc {
				var trace struct {
					OK  bool   `json:"ok"`
					Loc string `json:"loc"`
				}
				if json.Unmarshal([]byte(core.ProbeAWGTraceJSON(3500)), &trace) == nil && trace.OK {
					exitLoc = trace.Loc
				}
			}
			d.status.ProfileName = c.name
			d.status.Endpoint = c.endpoint
			d.status.ExitLoc = exitLoc
			if s.SelectedProfile != c.name {
				d.settings.SelectedProfile = c.name
				_ = saveSettings(d.settings)
			}
			connected = true
			break
		}
		if !connected {
			if awgErr != nil {
				return fmt.Errorf("не удалось подключить AmneziaWG: %w", awgErr)
			}
			return errors.New("не удалось подключить AmneziaWG")
		}
	}
	if d.tun != nil {
		if err = d.tun.Activate("1.1.1.1:53"); err != nil {
			return err
		}
	}
	d.status.Running = true
	return nil
}

func (d *daemon) handle(r Request) Response {
	d.mu.Lock()
	defer d.mu.Unlock()
	res := Response{OK: true}
	switch r.Cmd {
	case "status":
		res.Settings = copySettings(d.settings)
		res.Profiles = listProfiles()

	case "up":
		if err := d.up(r); err != nil {
			res.OK, res.Error = false, err.Error()
		}
		res.Settings = copySettings(d.settings)

	case "down", "quit":
		d.down()

	case "save_settings":
		if r.Settings == nil {
			res.OK, res.Error = false, "missing settings"
			break
		}
		s := *r.Settings
		if len(s.DpiNetworkCache) == 0 && len(d.settings.DpiNetworkCache) > 0 {
			s.DpiNetworkCache = copyStringMap(d.settings.DpiNetworkCache)
		}
		if s.BlacklistMigV == 0 {
			s.BlacklistMigV = d.settings.BlacklistMigV
		}
		normalizeSettings(&s)
		if s.DpiPresetOrArgs != d.settings.DpiPresetOrArgs {
			s.DpiNetworkCache[detectNetworkKey()] = s.DpiPresetOrArgs
		}
		if err := saveSettings(s); err != nil {
			res.OK, res.Error = false, err.Error()
			break
		}
		d.settings = s
		if err := d.applyPolicyLive(); err != nil {
			res.OK, res.Error = false, err.Error()
		}
		res.Settings = copySettings(d.settings)
		res.Message = "Настройки сохранены"

	case "profiles_list":
		res.Profiles = listProfiles()
		res.Settings = copySettings(d.settings)

	case "profiles_ping":
		var prot core.Protector
		if d.tun != nil {
			prot = d.tun.Protector
		}
		profiles := measureProfilePings(listProfiles(), r.Force, prot)
		profiles = sortProfilesByPing(profiles)
		res.Profiles = profiles
		reachable := 0
		for _, p := range profiles {
			if p.PingMs > 0 {
				reachable++
			}
		}
		res.Message = fmt.Sprintf("Пинг готов: %d/%d доступны", reachable, len(profiles))

	case "profile_select":
		d.settings.SelectedProfile = r.Name
		_ = saveSettings(d.settings)
		res.Settings = copySettings(d.settings)
		res.Profiles = listProfiles()

	case "profile_import":
		names, err := importProfilesFromPath(r.Path)
		if err != nil {
			res.OK, res.Error = false, err.Error()
			break
		}
		if len(names) > 0 && d.settings.SelectedProfile == "" {
			d.settings.SelectedProfile = names[0]
			_ = saveSettings(d.settings)
		}
		res.Message = fmt.Sprintf("Импортировано: %s", strings.Join(names, ", "))
		res.Profiles = listProfiles()
		res.Settings = copySettings(d.settings)

	case "import_base_awg":
		names, err := importBaseAwgProfiles()
		if err != nil {
			res.OK, res.Error = false, err.Error()
			break
		}
		if d.settings.SelectedProfile == "" && len(names) > 0 {
			d.settings.SelectedProfile = names[0]
			_ = saveSettings(d.settings)
		}
		res.Message = fmt.Sprintf("Импортировано %d базовых профилей AWG", len(names))
		res.Profiles = listProfiles()
		res.Settings = copySettings(d.settings)

	case "profile_read":
		txt, err := readProfile(r.Name)
		if err != nil {
			res.OK, res.Error = false, err.Error()
			break
		}
		res.Text = txt

	case "profile_export":
		if err := exportProfile(r.Name, r.Path); err != nil {
			res.OK, res.Error = false, err.Error()
			break
		}
		res.Message = "Экспортировано: " + r.Path

	case "profile_save":
		saved, err := saveProfile(r.Name, r.Text)
		if err != nil {
			res.OK, res.Error = false, err.Error()
			break
		}
		d.settings.SelectedProfile = saved
		_ = saveSettings(d.settings)
		res.Message = "Профиль сохранён: " + saved
		res.Profiles = listProfiles()
		res.Settings = copySettings(d.settings)

	case "profile_delete":
		if err := deleteProfile(r.Name); err != nil {
			res.OK, res.Error = false, err.Error()
			break
		}
		if d.settings.SelectedProfile == r.Name {
			d.settings.SelectedProfile = ""
			if list := listProfiles(); len(list) > 0 {
				d.settings.SelectedProfile = list[0].Name
			}
			_ = saveSettings(d.settings)
		}
		res.Profiles = listProfiles()
		res.Settings = copySettings(d.settings)
		res.Message = "Профиль удалён"

	case "warp_generate":
		pType := nonEmpty(r.WarpType, "awg2")
		dns := nonEmpty(r.WarpDNS, "1111")
		var prot core.Protector
		if d.tun != nil {
			prot = d.tun.Protector
		}
		raw, err := core.GenerateWarpConfigJSON(pType, dns, r.WarpIPv6, prot)
		if err != nil {
			res.OK, res.Error = false, err.Error()
			break
		}
		var obj struct {
			Name   string `json:"name"`
			Config string `json:"config"`
		}
		if err := json.Unmarshal([]byte(raw), &obj); err != nil {
			res.OK, res.Error = false, err.Error()
			break
		}
		saved, err := saveProfile(obj.Name, obj.Config)
		if err != nil {
			res.OK, res.Error = false, err.Error()
			break
		}
		d.settings.SelectedProfile = saved
		d.settings.EnableAwg = true
		_ = saveSettings(d.settings)
		res.Message = "Создан профиль: " + saved
		res.Profiles = listProfiles()
		res.Settings = copySettings(d.settings)

	case "probe":
		socks := ""
		if core.IsDPIRunning() {
			socks = core.DPIListenAddr()
		}
		var prot core.Protector
		if d.tun != nil {
			prot = d.tun.Protector
		}
		raw, err := core.ProbeServicesJSON(socks, 4000, prot)
		if err != nil {
			res.OK, res.Error = false, err.Error()
			break
		}
		res.Data = json.RawMessage(raw)

	case "probe_ai_hosts":
		var prot core.Protector
		if d.tun != nil {
			prot = d.tun.Protector
		}
		raw := core.ProbeAIHostsJSON("", 10000, prot)
		res.Data = json.RawMessage(raw)

	case "dpi_presets":
		raw, err := core.DPIPresetsJSON()
		if err != nil {
			res.OK, res.Error = false, err.Error()
			break
		}
		res.Data = json.RawMessage(raw)

	case "dpi_autoselect":
		svc := nonEmpty(r.Service, "all")
		var prot core.Protector
		if d.tun != nil {
			prot = d.tun.Protector
		}
		netKey := detectNetworkKey()
		if svc == "all" {
			raw, err := core.AutoSelectDPIJSON(d.settings.DpiAddr, os.TempDir(), 4000, prot)
			res.Data = json.RawMessage(raw)
			var parsed struct {
				Winner string `json:"winner"`
			}
			if json.Unmarshal([]byte(raw), &parsed) == nil && parsed.Winner != "" {
				d.settings.DpiPresetOrArgs = parsed.Winner
				d.settings.EnableDpi = true
				if d.settings.DpiNetworkCache == nil {
					d.settings.DpiNetworkCache = map[string]string{}
				}
				d.settings.DpiNetworkCache[netKey] = parsed.Winner
				_ = saveSettings(d.settings)
				res.Message = "Найдено и применено: " + parsed.Winner
			} else if err != nil {
				res.OK, res.Error = false, err.Error()
			} else {
				res.OK, res.Error = false, "рабочая стратегия не найдена"
			}
		} else {
			raw := core.AutoSelectDPIForServiceJSON(svc, d.settings.DpiAddr, os.TempDir(), prot)
			res.Data = json.RawMessage(raw)
			var parsed struct {
				OK     bool   `json:"ok"`
				Preset string `json:"preset"`
				Error  string `json:"error"`
			}
			if json.Unmarshal([]byte(raw), &parsed) == nil && parsed.OK && parsed.Preset != "" {
				d.settings.DpiPresetOrArgs = parsed.Preset
				d.settings.EnableDpi = true
				if d.settings.DpiNetworkCache == nil {
					d.settings.DpiNetworkCache = map[string]string{}
				}
				d.settings.DpiNetworkCache[netKey] = parsed.Preset
				_ = saveSettings(d.settings)
				res.Message = fmt.Sprintf("%s: применено %s", svc, parsed.Preset)
			} else {
				res.OK = false
				res.Error = nonEmpty(parsed.Error, "не найдено")
			}
		}
		res.Settings = copySettings(d.settings)

	case "ai_best_dns":
		var prot core.Protector
		if d.tun != nil {
			prot = d.tun.Protector
		}
		raw := core.SelectBestAIDNSJSON("chatgpt.com", prot)
		res.Data = json.RawMessage(raw)
		var parsed struct {
			Active string `json:"active"`
		}
		if json.Unmarshal([]byte(raw), &parsed) == nil && parsed.Active != "" {
			d.settings.AiDnsProvider = parsed.Active
			if parsed.Active != "geohide" {
				d.settings.AiPlainFirst = false
			}
			_ = saveSettings(d.settings)
			core.ClearAIDNSCache()
			core.SetAIConfig(d.settings.AiPlainFirst, d.settings.preferredAiDNS())
			res.Message = "Активный Smart DNS: " + parsed.Active
		}
		res.Settings = copySettings(d.settings)

	case "ai_clear_cache":
		core.ClearAIDNSCache()
		res.Message = "Кэш Smart DNS очищен"

	case "log", "flow_log":
		res.Log = json.RawMessage(core.GetFlowLogJSON())

	case "flow_log_clear":
		core.ClearFlowLog()
		res.Log = json.RawMessage("[]")
		res.Message = "Лог очищен"

	case "flow_log_enable":
		d.settings.FlowLogEnabled = r.Enabled
		core.SetFlowLogEnabled(r.Enabled)
		_ = saveSettings(d.settings)
		res.Settings = copySettings(d.settings)

	case "export_backup":
		if err := exportBackup(r.Path); err != nil {
			res.OK, res.Error = false, err.Error()
		} else {
			res.Message = "Бэкап сохранён: " + r.Path
		}

	case "import_backup":
		s, err := importBackup(r.Path)
		if err != nil {
			res.OK, res.Error = false, err.Error()
			break
		}
		d.settings = s
		_ = d.applyPolicyLive()
		res.Settings = copySettings(d.settings)
		res.Profiles = listProfiles()
		res.Message = "Бэкап импортирован"

	case "check_update":
		info, err := checkLatestRelease(appVersion)
		if err != nil {
			res.OK, res.Error = false, err.Error()
			break
		}
		raw, err := json.Marshal(info)
		if err != nil {
			res.OK, res.Error = false, err.Error()
			break
		}
		res.Data = json.RawMessage(raw)
		if info.Available {
			res.Message = "Доступно обновление: v" + info.Latest
		} else {
			res.Message = "Установлена актуальная версия: v" + info.Current
		}

	case "zapret_status", "zapret_install", "zapret_pick", "zapret_up":
		st, err := zapretCommand(r.Cmd, d.status.Tun || d.status.DPI)
		if err != nil {
			res.OK, res.Error = false, err.Error()
		}
		raw, _ := json.Marshal(st)
		res.Data = raw

	case "scan", "stop":
		var stopErr, err error
		if r.Cmd == "stop" {
			var stopped []string
			stopped, stopErr = desktop.Stop(r.ID)
			res.PausedServices = appendPausedServices(stopped)
			if len(stopped) > 0 {
				res.Message = fmt.Sprintf("Остановлено и запомнено: %d", len(stopped))
			}
		} else {
			res.PausedServices = loadPausedServices()
		}
		res.Conflicts, err = desktop.Scan()
		if err = errors.Join(stopErr, err); err != nil {
			res.OK, res.Error = false, err.Error()
		}

	case "stop_all":
		stopped, stopErr := desktop.StopAll()
		res.PausedServices = appendPausedServices(stopped)
		var scanErr error
		res.Conflicts, scanErr = desktop.Scan()
		if len(stopped) > 0 {
			res.Message = fmt.Sprintf("Остановлено служб: %d (можно вернуть позже)", len(stopped))
		} else {
			res.Message = "Автопауза: активных конфликтов не найдено"
		}
		if err := errors.Join(stopErr, scanErr); err != nil {
			res.OK, res.Error = false, err.Error()
		}

	case "restore_conflicts":
		restored, failed, rErr := restorePausedServices()
		res.PausedServices = failed
		var scanErr error
		res.Conflicts, scanErr = desktop.Scan()
		if len(restored) > 0 {
			res.Message = fmt.Sprintf("Возвращено служб: %d", len(restored))
		} else if rErr == nil {
			res.Message = "Нет приостановленных служб"
		}
		if err := errors.Join(rErr, scanErr); err != nil {
			res.OK, res.Error = false, err.Error()
		}

	default:
		res.OK, res.Error = false, "unknown command"
	}
	d.syncStatus()
	res.Status = d.status
	return res
}

func copyStringMap(in map[string]string) map[string]string {
	out := make(map[string]string, len(in))
	for k, v := range in {
		out[k] = v
	}
	return out
}

func copySettings(s Settings) *Settings {
	cp := s
	if s.DpiNetworkCache != nil {
		cp.DpiNetworkCache = copyStringMap(s.DpiNetworkCache)
	}
	return &cp
}

func tgwsSecret() (string, error) {
	dir, err := configDir()
	if err != nil {
		return "", err
	}
	path := filepath.Join(dir, "tgws_secret")
	if b, err := os.ReadFile(path); err == nil && len(strings.TrimSpace(string(b))) == 32 {
		return strings.TrimSpace(string(b)), nil
	}
	s := randomHex()
	if err := os.WriteFile(path, []byte(s), 0o600); err != nil {
		return "", err
	}
	return s, nil
}

func randomHex() string {
	b := make([]byte, 16)
	if _, err := rand.Read(b); err != nil {
		panic(err)
	}
	return hex.EncodeToString(b)
}

const rootToken = "/run/bypass-tunnel.token"

func userToken() (string, error) {
	if x := os.Getenv("XDG_RUNTIME_DIR"); x != "" {
		return filepath.Join(x, "bypass-tunnel.token"), nil
	}
	dir, err := configDir()
	return filepath.Join(dir, "token"), err
}

func tokenPath(server bool) (string, error) {
	// An elevated daemon must not be told where to write.
	if p := os.Getenv("BYPASS_TOKEN_FILE"); p != "" && !(server && isElevated()) {
		return p, nil
	}
	if runtime.GOOS == "windows" {
		if server && isElevated() {
			dir, err := configDir()
			return filepath.Join(dir, "token"), err
		}
		if base := os.Getenv("ProgramFiles"); !server && base != "" {
			p := filepath.Join(base, "BypassTunnel", "data", "token")
			if _, err := os.ReadFile(p); err == nil {
				return p, nil
			}
		}
	}
	if runtime.GOOS == "linux" {
		if server && os.Geteuid() == 0 {
			return rootToken, nil
		}
		if !server {
			if _, err := os.ReadFile(rootToken); err == nil {
				return rootToken, nil
			}
		}
	}
	return userToken()
}

func serve() error {
	ln, err := net.Listen("tcp", addr)
	if err != nil {
		return fmt.Errorf("is the daemon already running? %w", err)
	}
	path, err := tokenPath(true)
	if err != nil {
		return err
	}
	token := randomHex()
	_ = os.Remove(path)
	if err := os.WriteFile(path, []byte(token), 0o600); err != nil {
		return err
	}
	chownToInvoker(path)

	s := loadSettings()
	if len(listProfiles()) == 0 {
		if names, err := importBaseAwgProfiles(); err == nil && len(names) > 0 && s.SelectedProfile == "" {
			s.SelectedProfile = names[0]
			_ = saveSettings(s)
		}
	}
	core.SetFlowLogEnabled(s.FlowLogEnabled)
	d := &daemon{settings: s}
	d.syncStatus()

	quit := make(chan os.Signal, 1)
	signal.Notify(quit, os.Interrupt, syscall.SIGTERM)
	go func() {
		<-quit
		_ = ln.Close()
	}()
	defer func() {
		d.mu.Lock()
		d.down()
		d.mu.Unlock()
		_ = os.Remove(path)
	}()
	fmt.Println("bypassd listening on", addr)

	for {
		conn, err := ln.Accept()
		if err != nil {
			return nil
		}
		go func() {
			defer conn.Close()
			_ = conn.SetDeadline(time.Now().Add(90 * time.Second))
			var r Request
			if json.NewDecoder(io.LimitReader(conn, 2<<20)).Decode(&r) != nil {
				return
			}
			if subtle.ConstantTimeCompare([]byte(r.Token), []byte(token)) != 1 {
				_ = json.NewEncoder(conn).Encode(Response{Error: "bad token"})
				return
			}
			res := d.handle(r)
			_ = json.NewEncoder(conn).Encode(res)
			if r.Cmd == "quit" {
				_ = ln.Close()
			}
		}()
	}
}

func ctl(args []string) error {
	if len(args) == 0 {
		return errors.New("usage: bypassd ctl up|down|status|log|scan|stop <id>|quit")
	}
	fs := flag.NewFlagSet("ctl", flag.ExitOnError)
	tunMode := fs.Bool("tun", false, "route the whole system through TUN")
	dpi := fs.Bool("dpi", false, "start ciadpi (SOCKS5 127.0.0.1:1080)")
	tgws := fs.Bool("tgws", false, "start the Telegram proxy")
	conf := fs.String("conf", "", "AmneziaWG .conf (implies -tun)")
	_ = fs.Parse(args[1:])

	r := Request{Cmd: args[0], Tun: *tunMode, DPI: *dpi, TGWS: *tgws}
	if r.Cmd == "stop" {
		if r.ID = fs.Arg(0); r.ID == "" {
			return errors.New("usage: bypassd ctl stop <id from scan>")
		}
	}
	if *conf != "" {
		b, err := os.ReadFile(*conf)
		if err != nil {
			return err
		}
		r.Conf, r.Tun = string(b), true
	}
	path, err := tokenPath(false)
	if err != nil {
		return err
	}
	token, err := os.ReadFile(path)
	if err != nil {
		return fmt.Errorf("daemon is not running (%w)", err)
	}
	r.Token = strings.TrimSpace(string(token))

	conn, err := net.DialTimeout("tcp", addr, time.Second)
	if err != nil {
		return fmt.Errorf("daemon is not running (%w)", err)
	}
	defer conn.Close()
	if err := json.NewEncoder(conn).Encode(r); err != nil {
		return err
	}
	line, err := bufio.NewReader(conn).ReadString('\n')
	if err != nil {
		return err
	}
	fmt.Print(line)
	var res Response
	if err := json.Unmarshal([]byte(line), &res); err != nil {
		return err
	}
	if !res.OK {
		return errors.New(res.Error)
	}
	return nil
}

func main() {
	var err error
	switch {
	case len(os.Args) > 1 && os.Args[1] == "serve":
		err = serve()
	case len(os.Args) > 1 && os.Args[1] == "ctl":
		err = ctl(os.Args[2:])
	default:
		err = errors.New("usage: bypassd serve | bypassd ctl <command>")
	}
	if err != nil {
		fmt.Fprintln(os.Stderr, "bypassd:", err)
		os.Exit(1)
	}
}
