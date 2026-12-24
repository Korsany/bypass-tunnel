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

// FilterMode controls the global blacklist/whitelist behavior.
type FilterMode string

const (
	FilterBlacklist FilterMode = "blacklist"
	FilterWhitelist FilterMode = "whitelist"
)

// ListGroup holds app package names and domain patterns (supports *.ru wildcards).
type ListGroup struct {
	Apps    []string `json:"apps"`
	Domains []string `json:"domains"`
	CIDRs   []string `json:"cidrs,omitempty"`
}

// FlowCaps reflects live runtime capabilities of local modules when routing a flow.
type FlowCaps struct {
	AWGEnabled    bool
	DPIEnabled    bool
	DoHEnabled    bool
	AIDNSFailed   bool // true if AI DNS resolution failed for this domain
}

// Decision captures the final route action and a human-readable reason for logging.
type Decision struct {
	Action Action `json:"action"`
	Reason string `json:"reason"`
	UseAIDNS bool `json:"use_ai_dns,omitempty"`
}

// Policy describes the full routing configuration.
type Policy struct {
	Mode          string        `json:"mode"` // "smart", "awg_all", "dpi_only", "custom"
	DefaultAction Action        `json:"default_action"`
	FilterMode    FilterMode    `json:"filter_mode,omitempty"`
	AI            ListGroup     `json:"ai,omitempty"`
	AIEnabled     *bool         `json:"ai_enabled,omitempty"`
	AIQuicDrop    *bool         `json:"ai_quic_drop,omitempty"`
	AIFallbackAWG *bool         `json:"ai_fallback_awg,omitempty"`
	AIAppsAWG     *bool         `json:"ai_apps_awg,omitempty"`
	AIRouteAWG    *bool         `json:"ai_route_awg,omitempty"`
	Blacklist     ListGroup     `json:"blacklist,omitempty"`
	Whitelist     ListGroup     `json:"whitelist,omitempty"`
	Services      []ServiceRule `json:"services"`
	Custom        []CustomRule  `json:"custom"`
}

func boolOr(v *bool, def bool) bool {
	if v == nil {
		return def
	}
	return *v
}

// DefaultPolicy returns the built-in smart routing policy with priority rules for AI, Blacklist/Whitelist, ciadpi (YouTube/Discord), and AWG.
func DefaultPolicy(mode string) Policy {
	p := Policy{
		Mode:          mode,
		DefaultAction: ActionAWG,
		FilterMode:    FilterBlacklist,
		AI: ListGroup{
			Domains: []string{
				"openai.com", "chatgpt.com", "oaistatic.com", "oaiusercontent.com",
				"claude.ai", "anthropic.com", "claudeusercontent.com",
				"gemini.google.com", "bard.google.com", "gemini.google",
				"aistudio.google.com", "generativelanguage.googleapis.com",
				"ai.google.dev", "makersuite.google.com",
				"notebooklm.google.com", "jules.google.com", "labs.google",
				"proactivebackend-pa.googleapis.com",
				"alkalimakersuite-pa.clients6.google.com",
				"geller-pa.googleapis.com",
				"perplexity.ai", "x.ai", "grok.com", "z.ai",
				"kimi.com", "copilot.microsoft.com", "cursor.com",
			},
			Apps: []string{
				"com.openai.chatgpt",
				"com.anthropic.claude",
				"com.google.android.apps.bard",
				"ai.perplexity.app.android",
				"ai.x.grok",
			},
		},
		Services: []ServiceRule{
			{
				ID:      "youtube",
				Title:   "YouTube",
				Enabled: true,
				Action:  ActionAWG,
				Domains: []string{
					"youtube.com", "youtu.be", "ytimg.com",
					"googlevideo.com", "youtubei.googleapis.com", "ggpht.com",
				},
				Apps: []string{"com.google.android.youtube", "app.revanced.android.youtube"},
			},
			{
				ID:      "discord",
				Title:   "Discord",
				Enabled: true,
				Action:  ActionAWG,
				Domains: []string{
					"discord.com", "discordapp.com", "discordapp.net",
					"discord.gg", "discord.media",
				},
				Apps: []string{"com.discord"},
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
			p.Services[i].Action = ActionDPI
		}
	case "custom":
		// Keep smart defaults as base; caller overrides via ParsePolicyJSON.
	default:
		p.Mode = "smart"
	}
	return p
}

// requiredAIDomains are Gemini backends used inside the Google app (seen in device logs).
var requiredAIDomains = []string{
	"gemini.google.com",
	"robinfrontend-pa.googleapis.com",
	"geller-pa.googleapis.com",
	"proactivebackend-pa.googleapis.com",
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
	// Always present, even if the saved user list predates them.
	p.AI.Domains = append(p.AI.Domains, requiredAIDomains...)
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

// IsAI reports whether the given domain/ip/pkg belongs to the AI whitelist.
func (p Policy) IsAI(domain, ipStr, pkg string) bool {
	return p.IsAIDomain(domain) || p.IsAIApp(pkg)
}

// IsAIDomain reports whether domain matches the AI domain whitelist (with subdomains / wildcards).
func (p Policy) IsAIDomain(domain string) bool {
	if !boolOr(p.AIEnabled, true) {
		return false
	}
	d := normalizeDomain(domain)
	return d != "" && matchDomainList(p.AI.Domains, d)
}

// IsAIApp reports whether pkg is in the AI app whitelist.
func (p Policy) IsAIApp(pkg string) bool {
	if !boolOr(p.AIEnabled, true) {
		return false
	}
	pkg = strings.TrimSpace(pkg)
	return pkg != "" && containsExact(p.AI.Apps, pkg)
}

// IsBlacklisted reports whether the given domain/ip/pkg is in the global blacklist.
func (p Policy) IsBlacklisted(domain, ipStr, pkg string) bool {
	d := normalizeDomain(domain)
	pkg = strings.TrimSpace(pkg)
	ip, hasIP := parseAddr(ipStr)
	return matchListGroup(p.Blacklist, d, ip, hasIP, pkg)
}

// DecideFlow evaluates a live TCP/UDP flow using strict priority rules:
//  1. AI domain (even if also in blacklist):
//     - UDP 443 (QUIC) is blocked so the app falls back to TCP with visible SNI.
//     - If AI smart DNS failed: fallback to AWG (unless blacklisted), logged explicitly.
//     - Otherwise: direct with AI DNS, AWG forbidden.
//  2. Non-AI domain from an AI app: routed via AWG (NOT direct).
//  3. Blacklist (when not an AI domain): direct with normal DNS.
//  4. Whitelist mode (when active) miss: direct.
//  5. Custom rules & Services (ciadpi TCP; UDP 443 blocked for ciadpi targets; other UDP -> AWG).
//  6. Fallback to AWG when ciadpi is disabled/unavailable, or direct if AWG is off.
func (p Policy) DecideFlow(domain, ipStr string, port uint16, proto string, pkg string, caps FlowCaps) Decision {
	d := normalizeDomain(domain)
	pkg = strings.TrimSpace(pkg)
	ip, hasIP := parseAddr(ipStr)
	isUDP := strings.EqualFold(proto, "udp")

	aiOn := boolOr(p.AIEnabled, true)
	domainInAI := aiOn && d != "" && matchDomainList(p.AI.Domains, d)
	appInAI := aiOn && pkg != "" && containsExact(p.AI.Apps, pkg)
	inBlacklist := matchListGroup(p.Blacklist, d, ip, hasIP, pkg)

	// Priority 1: AI domain always gets smart DNS (optional QUIC drop & AWG routing).
	if domainInAI {
		if isUDP && port == 443 && boolOr(p.AIQuicDrop, true) {
			return Decision{Action: ActionBlock, Reason: "ai-quic-drop", UseAIDNS: true}
		}
		if caps.AIDNSFailed {
			if !inBlacklist && caps.AWGEnabled && boolOr(p.AIFallbackAWG, true) {
				return Decision{Action: ActionAWG, Reason: "ai-dns-fail->awg", UseAIDNS: false}
			}
			return Decision{Action: ActionDirect, Reason: "ai-dns-fail-direct", UseAIDNS: true}
		}
		if inBlacklist {
			return Decision{Action: ActionDirect, Reason: "ai+blacklist", UseAIDNS: true}
		}
		// The smart-DNS proxy is reached through AWG when enabled and not restricted to DNS-only mode.
		if caps.AWGEnabled && boolOr(p.AIRouteAWG, true) {
			return Decision{Action: ActionAWG, Reason: "ai->awg", UseAIDNS: true}
		}
		return Decision{Action: ActionDirect, Reason: "ai", UseAIDNS: true}
	}

	// Priority 2: Other traffic from AI apps (non-AI domains/telemetry/assets) goes through AWG.
	if appInAI && boolOr(p.AIAppsAWG, true) {
		if caps.AWGEnabled {
			return Decision{Action: ActionAWG, Reason: "ai-app->awg"}
		}
		return Decision{Action: ActionDirect, Reason: "ai-app-awg-off->direct"}
	}

	// Priority 3: Blacklist -> direct with normal DNS.
	if p.FilterMode != FilterWhitelist && inBlacklist {
		return Decision{Action: ActionDirect, Reason: "blacklist"}
	}

	// Priority 4: Whitelist mode -> only matching entries go through bypass/AWG.
	if p.FilterMode == FilterWhitelist && !matchListGroup(p.Whitelist, d, ip, hasIP, pkg) {
		return Decision{Action: ActionDirect, Reason: "whitelist-miss"}
	}

	// Evaluate custom rules & services.
	targetAction := p.DefaultAction
	reason := "default"

	matched := false
	for _, rule := range p.Custom {
		if matchCustom(rule, d, ip, hasIP, pkg) {
			targetAction = rule.Action
			reason = "custom"
			matched = true
			break
		}
	}
	if !matched {
		for _, svc := range p.Services {
			if !svc.Enabled {
				continue
			}
			if (pkg != "" && containsExact(svc.Apps, pkg)) ||
				(d != "" && matchDomainList(svc.Domains, d)) ||
				(hasIP && matchCIDRList(svc.CIDRs, ip)) {
				targetAction = svc.Action
				reason = svc.ID
				break
			}
		}
	}

	// Apply live capability rules & UDP handling.
	switch targetAction {
	case ActionDPI:
		if !caps.DPIEnabled {
			if caps.AWGEnabled {
				return Decision{Action: ActionAWG, Reason: reason + "-dpi-off->awg"}
			}
			return Decision{Action: ActionDirect, Reason: reason + "-dpi-off->direct"}
		}
		if isUDP {
			if port == 443 {
				// Block QUIC only for domains routed through ciadpi so apps fall back to TCP.
				return Decision{Action: ActionBlock, Reason: reason + "-quic-drop"}
			}
			// Other UDP (e.g. Discord voice) goes to AWG.
			if caps.AWGEnabled {
				return Decision{Action: ActionAWG, Reason: reason + "-udp->awg"}
			}
			return Decision{Action: ActionDirect, Reason: reason + "-udp->direct"}
		}
		return Decision{Action: ActionDPI, Reason: reason}

	case ActionAWG:
		if !caps.AWGEnabled {
			return Decision{Action: ActionDirect, Reason: reason + "-awg-off->direct"}
		}
		return Decision{Action: ActionAWG, Reason: reason}

	case ActionDirect, ActionBlock, ActionTGWS:
		return Decision{Action: targetAction, Reason: reason}

	default:
		if caps.AWGEnabled {
			return Decision{Action: ActionAWG, Reason: "default"}
		}
		return Decision{Action: ActionDirect, Reason: "default-direct"}
	}
}

func matchListGroup(g ListGroup, domain string, ip netip.Addr, hasIP bool, pkg string) bool {
	if pkg != "" && containsExact(g.Apps, pkg) {
		return true
	}
	if domain != "" && matchDomainList(g.Domains, domain) {
		return true
	}
	if hasIP && matchCIDRList(g.CIDRs, ip) {
		return true
	}
	return false
}

func normalizeDomain(domain string) string {
	return strings.ToLower(strings.TrimSuffix(strings.TrimSpace(domain), "."))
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
	p := strings.TrimPrefix(pattern, "*.")
	p = strings.TrimPrefix(p, ".")
	if p == "" {
		return false
	}
	return host == p || strings.HasSuffix(host, "."+p)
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
