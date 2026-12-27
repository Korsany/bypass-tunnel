//go:build !android

package desktop

import (
	"errors"
	"sort"
	"strconv"
	"strings"
)

// Conflict is another bypass or VPN tool that is running right now.
type Conflict struct {
	ID       string   `json:"id"`
	Name     string   `json:"name"`
	Details  []string `json:"details"` // "process winws (pid 42)", "service zapret"
	pids     []int
	services []string
}

type tool struct {
	id, name  string
	processes []string // executable names, lower case, without .exe
	services  []string // lower case; a trailing * matches any suffix
}

// catalog is the only source of what may ever be stopped: clients pass an ID, never a PID or a name.
var catalog = []tool{
	{"zapret", "zapret", []string{"nfqws", "nfqws2", "tpws", "winws", "winws2"}, []string{"zapret", "zapret2", "winws", "winws1"}},
	{"goodbyedpi", "GoodbyeDPI", []string{"goodbyedpi"}, []string{"goodbyedpi"}},
	{"byedpi", "ByeDPI", []string{"ciadpi", "byedpi"}, []string{"ciadpi", "byedpi"}},
	{"spoofdpi", "SpoofDPI", []string{"spoofdpi", "spoof-dpi"}, []string{"spoofdpi"}},
	{"amnezia", "AmneziaVPN / AmneziaWG", []string{"amneziavpn", "amneziavpn-service", "amneziawg", "amneziawg-go"},
		[]string{"amneziavpn", "amneziavpn-service", "amneziawgtunnel$*", "awg-quick@*"}},
	{"wireguard", "WireGuard", []string{"wireguard", "wireguard-go"}, []string{"wireguardtunnel$*", "wg-quick@*"}},
	{"openvpn", "OpenVPN", []string{"openvpn", "openvpn-gui"}, []string{"openvpnservice", "openvpn@*", "openvpn-client@*"}},
	{"warp", "Cloudflare WARP", []string{"warp-svc", "cloudflare warp"}, []string{"cloudflarewarp", "warp-svc"}},
	{"singbox", "sing-box", []string{"sing-box"}, []string{"sing-box", "sing-box@*"}},
	{"xray", "Xray / V2Ray", []string{"xray", "v2ray"}, []string{"xray", "xray@*", "v2ray", "v2ray@*"}},
	{"clients", "NekoRay / Hiddify / v2rayN / Throne / Happ", []string{"nekoray", "nekobox", "nekobox_core", "hiddify", "hiddifycli", "v2rayn", "throne", "happ", "happd"}, []string{"happd"}},
	{"tun2socks", "tun2socks", []string{"tun2socks"}, nil},
}

func normalize(name string) string {
	return strings.TrimSuffix(strings.ToLower(strings.TrimSpace(name)), ".exe")
}

func matches(name string, patterns []string) bool {
	for _, p := range patterns {
		if prefix, wild := strings.CutSuffix(p, "*"); wild && strings.HasPrefix(name, prefix) || name == p {
			return true
		}
	}
	return false
}

// Scan lists running tools from the catalog. It is called only on request: no background polling.
func Scan() ([]Conflict, error) {
	processes, err := listProcesses()
	if err != nil {
		return nil, err
	}
	services := listServices()
	found := []Conflict{}
	for _, t := range catalog {
		c := Conflict{ID: t.id, Name: t.name}
		for _, s := range services {
			if matches(strings.ToLower(s), t.services) {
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

// Stop stops everything belonging to one catalog entry. Autostart settings are left untouched.
func Stop(id string) error {
	found, err := Scan()
	if err != nil {
		return err
	}
	for _, c := range found {
		if c.ID != id {
			continue
		}
		// Services first, otherwise their supervisor restarts the killed processes.
		var errs []error
		for _, s := range c.services {
			errs = append(errs, stopService(s))
		}
		t := toolByID(id)
		for _, pid := range c.pids {
			errs = append(errs, stopProcess(pid, t.processes))
		}
		return errors.Join(errs...)
	}
	return errors.New("уже не запущено")
}

func toolByID(id string) tool {
	for _, t := range catalog {
		if t.id == id {
			return t
		}
	}
	return tool{}
}
