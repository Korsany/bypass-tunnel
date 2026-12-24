package router

import (
	"encoding/json"
	"net/netip"
	"strings"
)

// Action identifies how matching traffic should be handled.
type Action string

const (
	ActionDirect Action = "direct"
	ActionDPI    Action = "dpi"
	ActionTGWS   Action = "tgws"
	ActionAWG    Action = "awg"
	ActionBlock  Action = "block"
)

// ServiceRule defines routing behavior for a logical service group.
type ServiceRule struct {
	ID      string   `json:"id"`
	Title   string   `json:"title"`
	Enabled bool     `json:"enabled"`
	Action  Action   `json:"action"`
	Domains []string `json:"domains"`
	CIDRs   []string `json:"cidrs"`
	Apps    []string `json:"apps"`
}

// CustomRule allows explicit domain, CIDR, or app overrides.
type CustomRule struct {
	Pattern string `json:"pattern"` // domain suffix, CIDR, or package name
	Kind    string `json:"kind"`    // "domain", "cidr", "app"
	Action  Action `json:"action"`
}

// Policy describes the full routing configuration.
type Policy struct {
	Mode          string        `json:"mode"` // "smart", "awg_all", "dpi_only", "custom"
	DefaultAction Action        `json:"default_action"`
	Services      []ServiceRule `json:"services"`
	Custom        []CustomRule  `json:"custom"`
}

// DefaultPolicy returns the built-in smart routing policy for TG, YouTube, Claude, Gemini, and Roblox.
func DefaultPolicy(mode string) Policy {
	p := Policy{
		Mode:          mode,
		DefaultAction: ActionDirect,
		Services: []ServiceRule{
			{
				ID:      "telegram",
				Title:   "Telegram",
				Enabled: true,
				Action:  ActionTGWS,
				Domains: []string{
					"telegram.org", "t.me", "tdesktop.com", "telegra.ph",
					"telesco.pe", "cdn-telegram.org", "comments.app",
				},
				CIDRs: []string{
					"149.154.160.0/20", "91.108.4.0/22", "91.108.8.0/22",
					"91.108.12.0/22", "91.108.16.0/22", "91.108.56.0/22",
					"91.105.192.0/23",
				},
				Apps: []string{
					"org.telegram.messenger", "org.telegram.messenger.web",
					"com.exteragram.messenger", "org.thunderdog.challegram",
					"nekox.messenger", "tw.nekomimi.nekogram",
				},
			},
			{
				ID:      "youtube",
				Title:   "YouTube",
				Enabled: true,
				Action:  ActionDPI,
				Domains: []string{
					"youtube.com", "youtu.be", "ytimg.com",
					"googlevideo.com", "youtubei.googleapis.com", "ggpht.com",
				},
				Apps: []string{"com.google.android.youtube", "app.revanced.android.youtube"},
			},
			{
				ID:      "claude",
				Title:   "Claude",
				Enabled: true,
				Action:  ActionAWG,
				Domains: []string{"claude.ai", "anthropic.com", "claudeusercontent.com"},
				Apps:    []string{"com.anthropic.claude"},
			},
			{
				ID:      "gemini",
				Title:   "Gemini",
				Enabled: true,
				Action:  ActionAWG,
				Domains: []string{
					"gemini.google.com", "generativelanguage.googleapis.com",
					"aistudio.google.com", "bard.google.com",
				},
				Apps: []string{"com.google.android.apps.bard"},
			},
			{
				ID:      "roblox",
				Title:   "Roblox",
				Enabled: true,
				Action:  ActionDPI,
				Domains: []string{"roblox.com", "rbxcdn.com"},
				Apps:    []string{"com.roblox.client"},
			},
		},
	}

	switch mode {
	case "awg_all":
		p.DefaultAction = ActionAWG
		for i := range p.Services {
			p.Services[i].Action = ActionAWG
		}
	case "dpi_only":
		p.DefaultAction = ActionDPI
		for i := range p.Services {
			if p.Services[i].ID == "telegram" {
				p.Services[i].Action = ActionTGWS
			} else {
				p.Services[i].Action = ActionDPI
			}
		}
	case "custom":
		// Keep smart defaults as base; caller overrides via ParsePolicyJSON.
	default:
		p.Mode = "smart"
	}
	return p
}

// ParsePolicyJSON parses a JSON-encoded Policy.
func ParsePolicyJSON(raw string) (Policy, error) {
	var p Policy
	if err := json.Unmarshal([]byte(raw), &p); err != nil {
		return Policy{}, err
	}
	if p.DefaultAction == "" {
		p.DefaultAction = ActionDirect
	}
	if p.Mode == "" {
		p.Mode = "custom"
	}
	return p, nil
}

// ToJSON marshals the policy to JSON.
func (p Policy) ToJSON() (string, error) {
	data, err := json.Marshal(p)
	if err != nil {
		return "", err
	}
	return string(data), nil
}

// Decide evaluates custom rules, then enabled service rules, then DefaultAction.
func (p Policy) Decide(domain, ipStr, pkg string) Action {
	d := strings.ToLower(strings.TrimSuffix(strings.TrimSpace(domain), "."))
	pkg = strings.TrimSpace(pkg)
	ip, hasIP := parseAddr(ipStr)

	for _, rule := range p.Custom {
		if matchCustom(rule, d, ip, hasIP, pkg) {
			return rule.Action
		}
	}

	for _, svc := range p.Services {
		if !svc.Enabled {
			continue
		}
		if pkg != "" && containsExact(svc.Apps, pkg) {
			return svc.Action
		}
		if d != "" && matchDomainList(svc.Domains, d) {
			return svc.Action
		}
		if hasIP && matchCIDRList(svc.CIDRs, ip) {
			return svc.Action
		}
	}
	return p.DefaultAction
}

// AppsForAction returns unique Android package names assigned to action.
func (p Policy) AppsForAction(action Action) []string {
	seen := make(map[string]struct{})
	var out []string
	add := func(pkg string) {
		if pkg == "" {
			return
		}
		if _, ok := seen[pkg]; ok {
			return
		}
		seen[pkg] = struct{}{}
		out = append(out, pkg)
	}
	for _, svc := range p.Services {
		if svc.Enabled && svc.Action == action {
			for _, app := range svc.Apps {
				add(app)
			}
		}
	}
	for _, rule := range p.Custom {
		if rule.Kind == "app" && rule.Action == action {
			add(rule.Pattern)
		}
	}
	return out
}

// CIDRsForAction returns unique CIDR prefixes assigned to action.
func (p Policy) CIDRsForAction(action Action) []string {
	seen := make(map[string]struct{})
	var out []string
	add := func(cidr string) {
		if cidr == "" {
			return
		}
		if _, ok := seen[cidr]; ok {
			return
		}
		seen[cidr] = struct{}{}
		out = append(out, cidr)
	}
	for _, svc := range p.Services {
		if svc.Enabled && svc.Action == action {
			for _, c := range svc.CIDRs {
				add(c)
			}
		}
	}
	for _, rule := range p.Custom {
		if rule.Kind == "cidr" && rule.Action == action {
			add(rule.Pattern)
		}
	}
	return out
}

func matchCustom(rule CustomRule, domain string, ip netip.Addr, hasIP bool, pkg string) bool {
	pat := strings.TrimSpace(rule.Pattern)
	if pat == "" {
		return false
	}
	switch strings.ToLower(rule.Kind) {
	case "domain":
		return domain != "" && matchDomain(domain, strings.ToLower(strings.TrimSuffix(pat, ".")))
	case "cidr":
		if !hasIP {
			return false
		}
		prefix, err := netip.ParsePrefix(pat)
		return err == nil && prefix.Contains(ip)
	case "app":
		return pkg != "" && pkg == pat
	default:
		return false
	}
}

func matchDomainList(patterns []string, host string) bool {
	for _, pat := range patterns {
		if matchDomain(host, strings.ToLower(strings.TrimSuffix(pat, "."))) {
			return true
		}
	}
	return false
}

func matchDomain(host, pattern string) bool {
	return host == pattern || strings.HasSuffix(host, "."+pattern)
}

func matchCIDRList(cidrs []string, ip netip.Addr) bool {
	for _, raw := range cidrs {
		prefix, err := netip.ParsePrefix(raw)
		if err == nil && prefix.Contains(ip) {
			return true
		}
	}
	return false
}

func containsExact(items []string, target string) bool {
	for _, item := range items {
		if item == target {
			return true
		}
	}
	return false
}

func parseAddr(raw string) (netip.Addr, bool) {
	raw = strings.TrimSpace(raw)
	if raw == "" {
		return netip.Addr{}, false
	}
	addr, err := netip.ParseAddr(raw)
	if err != nil {
		return netip.Addr{}, false
	}
	return addr.Unmap(), true
}
