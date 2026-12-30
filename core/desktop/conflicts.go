//go:build !android

package desktop

import (
	"errors"
	"sort"
	"strconv"
	"strings"

	"bypass-tunnel/core/desktop/zapret"
)

// Conflict is another bypass or VPN tool that is running right now.
type Conflict struct {
	ID       string   `json:"id"`
	Name     string   `json:"name"`
	Details  []string `json:"details"` // "процесс winws (pid 42)", "служба zapret"
	pids     []int
	services []string
}

type tool struct {
	id, name  string
	processes []string // executable names, lower case, without .exe
	services  []string // lower case; a trailing * matches any suffix
	autoPause bool     // safe to auto-pause when starting TUN
}

// catalog is the only source of what may ever be stopped: clients pass an ID, never a PID or a name.
var catalog = []tool{
	{"zapret", "zapret", []string{"nfqws", "nfqws2", "tpws", "winws", "winws2"}, []string{"zapret*", "winws", "winws1"}, true},
	{"doh-resolver", "DoH Resolver (zapret)", nil, []string{"doh-resolver"}, true},
	{"goodbyedpi", "GoodbyeDPI", []string{"goodbyedpi"}, []string{"goodbyedpi"}, true},
	{"byedpi", "ByeDPI", []string{"ciadpi", "byedpi"}, []string{"ciadpi", "byedpi"}, true},
	{"tg-ws-proxy", "tg-ws-proxy", []string{"tg-ws-proxy"}, []string{"tg-ws-proxy", "*tg\\x2dws\\x2dproxy*", "*tg-ws-proxy*"}, true},
	{"spoofdpi", "SpoofDPI", []string{"spoofdpi", "spoof-dpi"}, []string{"spoofdpi"}, true},
	{"amnezia", "AmneziaVPN / AmneziaWG", []string{"amneziavpn", "amneziavpn-service", "amneziawg", "amneziawg-go"},
		[]string{"amneziavpn", "amneziavpn-service", "amneziawgtunnel$*", "awg-quick@*"}, true},
	{"wireguard", "WireGuard", []string{"wireguard", "wireguard-go"}, []string{"wireguardtunnel$*", "wg-quick@*"}, true},
	{"openvpn", "OpenVPN", []string{"openvpn", "openvpn-gui"}, []string{"openvpnservice", "openvpn@*", "openvpn-client@*"}, true},
	// Tailscale is shown in scan results but NOT auto-paused so LAN/game mesh stays intact.
	{"tailscale", "Tailscale", []string{"tailscaled"}, []string{"tailscaled"}, false},
	{"warp", "Cloudflare WARP", []string{"warp-svc", "cloudflare warp"}, []string{"cloudflarewarp", "warp-svc"}, true},
	{"singbox", "sing-box", []string{"sing-box"}, []string{"sing-box", "sing-box@*"}, true},
	{"xray", "Xray / V2Ray", []string{"xray", "v2ray"}, []string{"xray", "xray@*", "v2ray", "v2ray@*"}, true},
	{"clients", "NekoRay / Hiddify / v2rayN / Throne / Happ", []string{"nekoray", "nekobox", "nekobox_core", "hiddify", "hiddifycli", "v2rayn", "throne", "happ", "happd"}, []string{"happd"}, true},
	{"tun2socks", "tun2socks", []string{"tun2socks"}, nil, true},
}

func normalize(name string) string {
	return strings.TrimSuffix(strings.ToLower(strings.TrimSpace(name)), ".exe")
}

func matches(name string, patterns []string) bool {
	for _, p := range patterns {
		if strings.HasPrefix(p, "*") && strings.HasSuffix(p, "*") && len(p) > 2 {
			if strings.Contains(name, p[1:len(p)-1]) {
				return true
			}
		} else if prefix, wild := strings.CutSuffix(p, "*"); wild {
			if strings.HasPrefix(name, prefix) {
				return true
			}
		} else if name == p {
			return true
		}
	}
	return false
}

// stripScope removes an optional "user:" prefix before pattern matching.
func stripScope(unit string) string {
	if u, ok := strings.CutPrefix(unit, "user:"); ok {
		return u
	}
	return unit
}

// Scan lists running tools from the catalog. It is called only on request: no background polling.
func Scan() ([]Conflict, error) {
	processes, err := listProcesses()
	if err != nil {
		return nil, err
	}
	services := listServices()
	for pid := range processes {
		if zapret.Owns(pid) || isOwnProcess(pid) {
			delete(processes, pid)
		}
	}
	found := []Conflict{}
	for _, t := range catalog {
		c := Conflict{ID: t.id, Name: t.name}
		for _, s := range services {
			low := strings.ToLower(stripScope(s))
			if isOwnService(low) {
				continue
			}
			if matches(low, t.services) {
				c.services = append(c.services, s)
				c.Details = append(c.Details, "служба "+s)
			}
		}
		for pid, name := range processes {
			if matches(normalize(name), t.processes) {
				c.pids = append(c.pids, pid)
				c.Details = append(c.Details, "процесс "+name+" (pid "+strconv.Itoa(pid)+")")
			}
		}
		if len(c.Details) > 0 {
			sort.Strings(c.Details)
			found = append(found, c)
		}
	}
	return found, nil
}

// Stop stops everything belonging to one catalog entry and returns the list of stopped services
// (so the caller can remember and restore them later). Autostart settings are left untouched.
func Stop(id string) ([]string, error) {
	found, err := Scan()
	if err != nil {
		return nil, err
	}
	for _, c := range found {
		if c.ID != id {
			continue
		}
		return stopConflict(c)
	}
	return nil, errors.New("уже не запущено")
}

// StopAll stops all detected conflicts marked autoPause=true (skipping Tailscale unless stopped manually)
// and returns the list of stopped service identifiers so they can be restored on disconnect.
func StopAll() ([]string, error) {
	found, err := Scan()
	if err != nil {
		return nil, err
	}
	var paused []string
	var errs []error
	for _, c := range found {
		if !toolByID(c.ID).autoPause {
			continue
		}
		svcs, err := stopConflict(c)
		paused = append(paused, svcs...)
		if err != nil {
			errs = append(errs, err)
		}
	}
	return dedupeStrings(paused), errors.Join(errs...)
}

// Restore starts back services previously returned by Stop or StopAll.
// Services are started before timers so watchdogs do not race ahead of the services they monitor.
func Restore(services []string) error {
	var svcs, timers []string
	for _, s := range dedupeStrings(services) {
		if strings.TrimSpace(s) == "" {
			continue
		}
		if strings.HasSuffix(s, ".timer") {
			timers = append(timers, s)
		} else {
			svcs = append(svcs, s)
		}
	}
	var errs []error
	for _, s := range append(svcs, timers...) {
		if err := startService(s); err != nil {
			errs = append(errs, err)
		}
	}
	return errors.Join(errs...)
}

func stopConflict(c Conflict) ([]string, error) {
	// Timers first, then watchdog oneshots (prevents respawns), then services, then leftover processes.
	var timers, watchdogs, svcs []string
	for _, s := range c.services {
		switch {
		case strings.HasSuffix(s, ".timer"):
			timers = append(timers, s)
		case strings.Contains(strings.ToLower(s), "watchdog"):
			watchdogs = append(watchdogs, s)
		default:
			svcs = append(svcs, s)
		}
	}
	ordered := append(append(timers, watchdogs...), svcs...)
	var stopped []string
	var errs []error
	for _, s := range ordered {
		if err := stopService(s); err != nil {
			errs = append(errs, err)
		} else {
			stopped = append(stopped, s)
		}
	}
	t := toolByID(c.ID)
	for _, pid := range c.pids {
		if err := stopProcess(pid, t.processes); err != nil {
			errs = append(errs, err)
		}
	}
	if c.ID == "zapret" {
		cleanupZapretResiduals()
	}
	return stopped, errors.Join(errs...)
}

func dedupeStrings(in []string) []string {
	seen := map[string]struct{}{}
	out := make([]string, 0, len(in))
	for _, s := range in {
		if _, ok := seen[s]; ok {
			continue
		}
		seen[s] = struct{}{}
		out = append(out, s)
	}
	return out
}

func toolByID(id string) tool {
	for _, t := range catalog {
		if t.id == id {
			return t
		}
	}
	return tool{}
}
