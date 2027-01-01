// Writes router golden test cases produced by Go core/pkg/router.
// Usage: go run ./cmd/routergolden ../core-rs/tests/golden/router.json
package main

import (
	"encoding/json"
	"os"

	"bypass-tunnel/core/pkg/router"
)

type flowCase struct {
	Name   string          `json:"name"`
	Policy router.Policy   `json:"policy"`
	Domain string          `json:"domain"`
	IP     string          `json:"ip"`
	Port   uint16          `json:"port"`
	Proto  string          `json:"proto"`
	Pkg    string          `json:"pkg"`
	Caps   capsJSON        `json:"caps"`
	Want   router.Decision `json:"want"`
}

type parseCase struct {
	Name      string          `json:"name"`
	RawJSON   string          `json:"raw_json"`
	WantErr   bool            `json:"want_err"`
	Policy    router.Policy   `json:"policy,omitempty"`
	ProbeHost string          `json:"probe_host,omitempty"`
	ProbeCaps capsJSON        `json:"probe_caps,omitempty"`
	ProbeWant router.Decision `json:"probe_want,omitempty"`
}

type capsJSON struct {
	AWGEnabled         bool          `json:"awg_enabled"`
	DPIEnabled         bool          `json:"dpi_enabled"`
	DoHEnabled         bool          `json:"doh_enabled"`
	AIDNSFailed        bool          `json:"ai_dns_failed"`
	SupercellDNSFailed bool          `json:"supercell_dns_failed"`
	GitHubRoute        router.Action `json:"github_route"`
}

type goldenFile struct {
	DefaultSmart   router.Policy `json:"default_smart"`
	DefaultAWGAll  router.Policy `json:"default_awg_all"`
	DefaultDPIOnly router.Policy `json:"default_dpi_only"`
	Cases          []flowCase    `json:"cases"`
	ParseCases     []parseCase   `json:"parse_cases"`
}

func b(v bool) *bool { return &v }

func (c capsJSON) toGo() router.FlowCaps {
	return router.FlowCaps{
		AWGEnabled:         c.AWGEnabled,
		DPIEnabled:         c.DPIEnabled,
		DoHEnabled:         c.DoHEnabled,
		AIDNSFailed:        c.AIDNSFailed,
		SupercellDNSFailed: c.SupercellDNSFailed,
		GitHubRoute:        c.GitHubRoute,
	}
}

func main() {
	smart := router.DefaultPolicy("smart")
	awgAll := router.DefaultPolicy("awg_all")
	dpiOnly := router.DefaultPolicy("dpi_only")

	wl := router.DefaultPolicy("smart")
	wl.FilterMode = router.FilterWhitelist
	wl.Whitelist = router.ListGroup{
		Apps:    []string{"com.example.allowed"},
		Domains: []string{"allowed.example"},
		CIDRs:   []string{"203.0.113.0/24"},
	}

	aiDirect := router.DefaultPolicy("smart")
	aiDirect.AIRouteAWG = b(false)

	aiNoQuicDrop := router.DefaultPolicy("smart")
	aiNoQuicDrop.AIQuicDrop = b(false)

	aiWithBL := router.DefaultPolicy("smart")
	aiWithBL.Blacklist.Domains = append(aiWithBL.Blacklist.Domains, "chatgpt.com")

	sc := router.DefaultPolicy("smart")
	sc.SupercellEnabled = b(true)

	cust := router.DefaultPolicy("smart")
	cust.Custom = []router.CustomRule{
		{Pattern: "foo.bar", Kind: "domain", Action: router.ActionBlock},
		{Pattern: "198.51.100.0/24", Kind: "cidr", Action: router.ActionDirect},
		{Pattern: "com.custom.app", Kind: "app", Action: router.ActionTGWS},
	}

	allOn := capsJSON{AWGEnabled: true, DPIEnabled: true, DoHEnabled: true}
	noAWG := capsJSON{AWGEnabled: false, DPIEnabled: true, DoHEnabled: true}
	noDPI := capsJSON{AWGEnabled: true, DPIEnabled: false, DoHEnabled: true}
	noneOn := capsJSON{}
	aiFail := capsJSON{AWGEnabled: true, DPIEnabled: true, AIDNSFailed: true}
	scFail := capsJSON{AWGEnabled: true, DPIEnabled: true, SupercellDNSFailed: true}
	ghDirect := capsJSON{AWGEnabled: true, DPIEnabled: true, GitHubRoute: router.ActionDirect}
	ghAWG := capsJSON{AWGEnabled: true, DPIEnabled: true, GitHubRoute: router.ActionAWG}

	rawCases := []flowCase{
		{Name: "ai-quic-drop", Policy: smart, Domain: "api.chatgpt.com.", Port: 443, Proto: "UDP", Caps: allOn},
		{Name: "ai-no-quic-drop-awg", Policy: aiNoQuicDrop, Domain: "chatgpt.com", Port: 443, Proto: "udp", Caps: allOn},
		{Name: "ai-dns-fail-awg", Policy: smart, Domain: "claude.ai", Port: 443, Proto: "tcp", Caps: aiFail},
		{Name: "ai-dns-fail-blacklisted", Policy: aiWithBL, Domain: "chatgpt.com", Port: 443, Proto: "tcp", Caps: aiFail},
		{Name: "ai-plus-blacklist", Policy: aiWithBL, Domain: "chatgpt.com", Port: 443, Proto: "tcp", Caps: allOn},
		{Name: "ai-route-awg", Policy: smart, Domain: "gemini.google.com", Port: 443, Proto: "tcp", Caps: allOn},
		{Name: "ai-route-direct", Policy: aiDirect, Domain: "gemini.google.com", Port: 443, Proto: "tcp", Caps: allOn},
		{Name: "ai-app-non-ai-domain-awg", Policy: smart, Domain: "telemetry.example", Pkg: "com.openai.chatgpt", Port: 443, Proto: "tcp", Caps: allOn},
		{Name: "ai-app-awg-off", Policy: smart, Domain: "telemetry.example", Pkg: "com.openai.chatgpt", Port: 443, Proto: "tcp", Caps: noAWG},
		{Name: "supercell-direct", Policy: sc, Domain: "game.brawlstars.com", Port: 9339, Proto: "tcp", Caps: allOn},
		{Name: "supercell-dns-fail-awg", Policy: sc, Domain: "brawlstars.com", Port: 9339, Proto: "tcp", Caps: scFail},
		{Name: "blacklist-ru-wildcard", Policy: smart, Domain: "sub.yandex.ru", Port: 443, Proto: "tcp", Caps: allOn},
		{Name: "blacklist-donationalerts", Policy: smart, Domain: "www.donationalerts.com", Port: 443, Proto: "tcp", Caps: allOn},
		{Name: "whitelist-miss", Policy: wl, Domain: "other.example", Port: 443, Proto: "tcp", Caps: allOn},
		{Name: "whitelist-hit-domain", Policy: wl, Domain: "a.allowed.example", Port: 443, Proto: "tcp", Caps: allOn},
		{Name: "whitelist-hit-v4-mapped-v6", Policy: wl, IP: "::ffff:203.0.113.5", Port: 443, Proto: "tcp", Caps: allOn},
		{Name: "custom-domain-block", Policy: cust, Domain: "x.foo.bar", Port: 443, Proto: "tcp", Caps: allOn},
		{Name: "custom-cidr-direct", Policy: cust, IP: "198.51.100.42", Port: 443, Proto: "tcp", Caps: allOn},
		{Name: "custom-app-tgws", Policy: cust, Pkg: "com.custom.app", Port: 443, Proto: "tcp", Caps: allOn},
		{Name: "dpi-only-yt-tcp", Policy: dpiOnly, Domain: "www.youtube.com", Port: 443, Proto: "tcp", Caps: allOn},
		{Name: "dpi-only-yt-quic-drop", Policy: dpiOnly, Domain: "i.ytimg.com", Port: 443, Proto: "udp", Caps: allOn},
		{Name: "dpi-only-dc-voice-awg", Policy: dpiOnly, Domain: "discord.media", Port: 50000, Proto: "udp", Caps: allOn},
		{Name: "dpi-only-dpi-off-awg", Policy: dpiOnly, Domain: "www.youtube.com", Port: 443, Proto: "tcp", Caps: noDPI},
		{Name: "dpi-only-all-off", Policy: dpiOnly, Domain: "www.youtube.com", Port: 443, Proto: "tcp", Caps: noneOn},
		{Name: "github-auto-direct", Policy: smart, Domain: "api.github.com", Port: 443, Proto: "tcp", Caps: ghDirect},
		{Name: "github-auto-awg", Policy: smart, Domain: "raw.githubusercontent.com", Port: 443, Proto: "tcp", Caps: ghAWG},
		{Name: "awg-all-default", Policy: awgAll, Domain: "example.com", Port: 443, Proto: "tcp", Caps: allOn},
		{Name: "awg-all-off-direct", Policy: awgAll, Domain: "example.com", Port: 443, Proto: "tcp", Caps: noAWG},
	}

	for i := range rawCases {
		c := &rawCases[i]
		c.Want = c.Policy.DecideFlow(c.Domain, c.IP, c.Port, c.Proto, c.Pkg, c.Caps.toGo())
	}

	parseCases := []parseCase{
		{
			Name: "all-nulls",
			RawJSON: `{
				"mode": null,
				"default_action": null,
				"filter_mode": null,
				"ai": null,
				"ai_enabled": null,
				"ai_quic_drop": null,
				"ai_fallback_awg": null,
				"ai_apps_awg": null,
				"ai_route_awg": null,
				"supercell_enabled": null,
				"blacklist": null,
				"whitelist": null,
				"services": null,
				"custom": null
			}`,
			ProbeHost: "example.com",
			ProbeCaps: allOn,
		},
		{
			Name: "nested-nulls",
			RawJSON: `{
				"ai": {"domains": null, "apps": null, "cidrs": null},
				"blacklist": {"domains": ["*.ru"], "apps": null, "cidrs": null},
				"services": [{"id": null, "title": null, "enabled": null, "action": null, "domains": null, "cidrs": null, "apps": null}],
				"custom": [{"pattern": null, "kind": null, "action": null}]
			}`,
			ProbeHost: "ya.ru",
			ProbeCaps: allOn,
		},
		{
			Name: "unknown-action-and-filter-mode",
			RawJSON: `{
				"mode": "future",
				"default_action": "warp_v9",
				"filter_mode": "graylist",
				"blacklist": {"domains": ["*.ru"]},
				"services": [{"id": "svc", "enabled": true, "action": "magic", "domains": ["m.example"]}]
			}`,
			ProbeHost: "m.example",
			ProbeCaps: allOn,
		},
		{
			Name: "unknown-action-awg-off",
			RawJSON: `{
				"default_action": "FUTURE_ACTION",
				"filter_mode": "WHITELIST"
			}`,
			ProbeHost: "example.com",
			ProbeCaps: noAWG,
		},
		{
			Name: "mixed-case-keys-and-unknown-extra",
			RawJSON: `{
				"MODE": "smart",
				"Default_Action": "awg",
				"Filter_Mode": "whitelist",
				"Ai_Enabled": false,
				"WHITELIST": {"DOMAINS": ["ok.example"], "APPS": null},
				"Services": [{"ID": "yt", "Title": "YT", "Enabled": true, "Action": "dpi", "Domains": ["youtube.com"]}],
				"UnknownFutureField": {"nested": [1, 2, 3]}
			}`,
			ProbeHost: "ok.example",
			ProbeCaps: allOn,
		},
		{
			Name: "case-duplicate-last-wins",
			RawJSON: `{
				"mode": "exact",
				"MODE": "upper",
				"default_action": "awg",
				"Default_Action": "direct"
			}`,
			ProbeHost: "example.com",
			ProbeCaps: allOn,
		},
		{
			Name:    "invalid-json",
			RawJSON: `{not json`,
		},
		{
			Name:    "wrong-type-port-bool",
			RawJSON: `{"ai_enabled": "yes"}`,
		},
	}

	for i := range parseCases {
		pc := &parseCases[i]
		p, err := router.ParsePolicyJSON(pc.RawJSON)
		if err != nil {
			pc.WantErr = true
			continue
		}
		pc.Policy = p
		if pc.ProbeHost != "" {
			pc.ProbeWant = p.DecideFlow(pc.ProbeHost, "", 443, "tcp", "", pc.ProbeCaps.toGo())
		}
	}

	out, err := json.MarshalIndent(goldenFile{
		DefaultSmart:   smart,
		DefaultAWGAll:  awgAll,
		DefaultDPIOnly: dpiOnly,
		Cases:          rawCases,
		ParseCases:     parseCases,
	}, "", "  ")
	if err != nil {
		panic(err)
	}
	out = append(out, '\n')
	if err := os.WriteFile(os.Args[1], out, 0o644); err != nil {
		panic(err)
	}
}
