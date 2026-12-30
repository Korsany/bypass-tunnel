package doh

import (
	"context"
	"crypto/tls"
	"encoding/json"
	"errors"
	"io"
	"net"
	"net/http"
	"strings"
	"sync"
	"time"
)

// AIDNSProvider describes a smart DNS DoH endpoint used exclusively for AI domains.
type AIDNSProvider struct {
	ID       string `json:"id"`
	Endpoint string `json:"endpoint"`
}

// DefaultAIProviders lists verified smart DNS providers in priority order.
// Empirically verified: bezmezhau.com returns 404 (must use sync.bezmezhau.com for RU);
// comss.one returned unproxied Anthropic IP (160.79.104.10) during check, so it is last.
var DefaultAIProviders = []AIDNSProvider{
	{ID: "geohide", Endpoint: "https://eu.geohide.ru/dns-query"},
	{ID: "bezmezhau", Endpoint: "https://sync.bezmezhau.com/dns-query"},
	{ID: "geodema", Endpoint: "https://dns.geodema.love/dns-query"},
	{ID: "malw", Endpoint: "https://dns.malw.link/dns-query"},
	{ID: "comss", Endpoint: "https://dns.comss.one/dns-query"},
}

// regionBlockMarkers are explicit geo-restriction phrases.
// Bare HTTP 403 and Cloudflare challenges are intentionally NOT treated as region blocks.
var regionBlockMarkers = []string{
	"not available in your country",
	"not available in your region",
	"unsupported_country_region_territory",
	"unsupported country",
	"country is not supported",
	"region is not supported",
	"service is not available in your",
	"access denied from your country",
	"geo-restricted",
	"geoblocked",
}

// DefaultAIProbeHosts covers key web AI and Antigravity/IDE endpoints for diagnostics.
var DefaultAIProbeHosts = []string{
	"chatgpt.com",
	"claude.ai",
	"gemini.google.com",
	"geminiweb-pa.clients6.google.com",
	"cloudcode-pa.googleapis.com",
	"daily-cloudcode-pa.googleapis.com",
	"antigravity-unleash.goog",
	"aicode.googleapis.com",
}

// AISwitcher manages smart DNS resolution strictly for AI domains with automatic provider failover
// and substitution verification against a reference non-substituting resolver (1.1.1.1).
type AISwitcher struct {
	mu          sync.Mutex
	providers   []AIDNSProvider
	resolvers   []*Resolver
	refResolver *Resolver
	activeIdx   int
	protect     ProtectFunc
}

// NewAISwitcher creates an AI-only DoH switcher cycling through DefaultAIProviders.
func NewAISwitcher(protect ProtectFunc) (*AISwitcher, error) {
	ref, _ := NewResolver(Config{
		Endpoints: []string{"https://1.1.1.1/dns-query"},
		Protect:   protect,
	})
	s := &AISwitcher{
		providers:   DefaultAIProviders,
		resolvers:   make([]*Resolver, len(DefaultAIProviders)),
		refResolver: ref,
		protect:     protect,
	}
	for i, p := range s.providers {
		r, err := NewResolver(Config{
			Endpoints: []string{p.Endpoint},
			Protect:   protect,
		})
		if err == nil {
			s.resolvers[i] = r
		}
	}
	return s, nil
}

// ActiveProviderID returns the ID of the currently preferred smart DNS provider.
func (s *AISwitcher) ActiveProviderID() string {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.activeIdx >= 0 && s.activeIdx < len(s.providers) {
		return s.providers[s.activeIdx].ID
	}
	return ""
}

// SetPreferredProvider selects the preferred provider ID (empty string resets to default auto order).
func (s *AISwitcher) SetPreferredProvider(id string) {
	id = strings.TrimSpace(id)
	s.mu.Lock()
	defer s.mu.Unlock()
	if id == "" {
		s.activeIdx = 0
		return
	}
	for i, p := range s.providers {
		if p.ID == id {
			s.activeIdx = i
			return
		}
	}
}

// ClearCache drops cached answers across all AI DoH resolvers.
func (s *AISwitcher) ClearCache() {
	for _, r := range s.resolvers {
		if r != nil && r.cache != nil {
			r.cache.clear()
		}
	}
	if s.refResolver != nil && s.refResolver.cache != nil {
		s.refResolver.cache.clear()
	}
}

func sameIPSet(a, b []string) bool {
	if len(a) == 0 || len(b) == 0 {
		return false
	}
	set := make(map[string]struct{}, len(b))
	for _, ip := range b {
		set[ip] = struct{}{}
	}
	for _, ip := range a {
		if _, ok := set[ip]; !ok {
			return false
		}
	}
	return true
}

func (s *AISwitcher) referenceIPv4s(ctx context.Context, host string) []string {
	if s.refResolver == nil || host == "" {
		return nil
	}
	rCtx, cancel := context.WithTimeout(ctx, 1200*time.Millisecond)
	defer cancel()
	ip, err := s.refResolver.LookupIPv4(rCtx, host)
	if err != nil || ip == "" {
		return nil
	}
	return []string{ip}
}

// Resolve tries the active provider first, then cycles through remaining smart DNS providers.
// For A queries, answers identical to reference 1.1.1.1 are treated as passthrough and skipped
// while another provider can still substitute the host. Never returns the reference IP directly.
func (s *AISwitcher) Resolve(ctx context.Context, query []byte) ([]byte, error) {
	s.mu.Lock()
	start := s.activeIdx
	n := len(s.providers)
	s.mu.Unlock()

	q, qErr := parseQuestion(query)
	var refIPs []string
	if qErr == nil && q.qtype == typeA {
		refIPs = s.referenceIPv4s(ctx, q.name)
	}

	var passthrough []byte
	passthroughIdx := -1
	var lastErr error
	for offset := 0; offset < n; offset++ {
		idx := (start + offset) % n
		r := s.resolvers[idx]
		if r == nil {
			continue
		}
		qCtx, cancel := context.WithTimeout(ctx, 3500*time.Millisecond)
		resp, err := r.Resolve(qCtx, query)
		cancel()
		if err != nil || len(resp) < 12 {
			lastErr = err
			continue
		}
		if len(refIPs) > 0 {
			got := extractIPv4Answers(resp)
			if sameIPSet(got, refIPs) {
				if passthrough == nil {
					passthrough = resp
					passthroughIdx = idx
				}
				continue
			}
		}
		if offset != 0 {
			s.mu.Lock()
			s.activeIdx = idx
			s.mu.Unlock()
		}
		return resp, nil
	}
	if passthrough != nil {
		if passthroughIdx >= 0 && passthroughIdx != start {
			s.mu.Lock()
			s.activeIdx = passthroughIdx
			s.mu.Unlock()
		}
		return passthrough, nil
	}
	if lastErr == nil {
		lastErr = errors.New("all AI DNS providers failed")
	}
	return nil, lastErr
}

// Stop releases all underlying DoH resolvers.
func (s *AISwitcher) Stop() {
	for _, r := range s.resolvers {
		if r != nil {
			r.Stop()
		}
	}
	if s.refResolver != nil {
		s.refResolver.Stop()
	}
}

// IsExplicitRegionBlock returns true ONLY for explicit region-block error codes or phrases.
// Cloudflare challenges ("cf-mitigated", "Just a moment") and bare HTTP 403 return false.
func IsExplicitRegionBlock(statusCode int, body string) bool {
	lower := strings.ToLower(body)
	// Never treat Cloudflare JS/bot challenge as a geo block.
	if strings.Contains(lower, "cf-browser-verification") ||
		strings.Contains(lower, "just a moment") ||
		strings.Contains(lower, "__cf_chl") {
		return false
	}
	if statusCode == http.StatusUnavailableForLegalReasons { // 451
		return true
	}
	for _, marker := range regionBlockMarkers {
		if strings.Contains(lower, marker) {
			return true
		}
	}
	return false
}

// SelectBestProviderJSON probes smart DNS providers against testDomain (e.g. "chatgpt.com")
// verifying substitution vs reference 1.1.1.1, DNS resolution, and absence of explicit region block.
func (s *AISwitcher) SelectBestProviderJSON(ctx context.Context, testDomain string) string {
	if strings.TrimSpace(testDomain) == "" {
		testDomain = "chatgpt.com"
	}
	type result struct {
		ID            string `json:"id"`
		Endpoint      string `json:"endpoint"`
		OK            bool   `json:"ok"`
		Substituted   bool   `json:"substituted"`
		LatencyMs     int64  `json:"latency_ms"`
		RegionBlocked bool   `json:"region_blocked,omitempty"`
		Error         string `json:"error,omitempty"`
	}

	refIPs := s.referenceIPv4s(ctx, testDomain)
	var results []result
	selected := ""
	selectedIdx := -1
	fallbackID := ""
	fallbackIdx := -1
	for i, p := range s.providers {
		r := s.resolvers[i]
		res := result{ID: p.ID, Endpoint: p.Endpoint}
		if r == nil {
			res.Error = "init failed"
			results = append(results, res)
			continue
		}
		t0 := time.Now()
		lCtx, cancel := context.WithTimeout(ctx, 4*time.Second)
		ip, err := r.LookupIPv4(lCtx, testDomain)
		cancel()
		res.LatencyMs = time.Since(t0).Milliseconds()
		if err != nil {
			res.Error = err.Error()
			results = append(results, res)
			continue
		}
		res.Substituted = len(refIPs) == 0 || !sameIPSet([]string{ip}, refIPs)
		blocked, probeErr := checkRegionBlock(ctx, testDomain, ip, s.protect)
		if blocked {
			res.RegionBlocked = true
			res.Error = "region blocked"
			results = append(results, res)
			continue
		}
		if probeErr != nil {
			res.Error = probeErr.Error()
			results = append(results, res)
			if fallbackID == "" && res.Substituted {
				fallbackID = p.ID
				fallbackIdx = i
			}
			continue
		}
		res.OK = true
		results = append(results, res)
		if res.Substituted && selected == "" {
			selected = p.ID
			selectedIdx = i
		} else if fallbackID == "" {
			fallbackID = p.ID
			fallbackIdx = i
		}
	}
	if selected == "" && fallbackID != "" {
		selected = fallbackID
		selectedIdx = fallbackIdx
	}
	if selectedIdx >= 0 {
		s.mu.Lock()
		s.activeIdx = selectedIdx
		s.mu.Unlock()
	}

	payload := struct {
		Active  string   `json:"active"`
		Results []result `json:"results"`
	}{
		Active:  selected,
		Results: results,
	}
	data, _ := json.Marshal(payload)
	return string(data)
}

// ProbeAIHostsJSON checks each AI/IDE host: finds the first smart DNS provider that substitutes
// its IPv4 relative to reference 1.1.1.1, then checks TLS/HTTP response for region blocks.
func (s *AISwitcher) ProbeAIHostsJSON(ctx context.Context, hosts []string) string {
	if len(hosts) == 0 {
		hosts = DefaultAIProbeHosts
	}
	type hostResult struct {
		Host          string `json:"host"`
		OK            bool   `json:"ok"`
		Provider      string `json:"provider,omitempty"`
		IP            string `json:"ip,omitempty"`
		RefIP         string `json:"ref_ip,omitempty"`
		Substituted   bool   `json:"substituted"`
		LatencyMs     int64  `json:"latency_ms"`
		RegionBlocked bool   `json:"region_blocked,omitempty"`
		Error         string `json:"error,omitempty"`
	}

	out := make([]hostResult, len(hosts))
	var wg sync.WaitGroup
	for i, rawHost := range hosts {
		host := strings.TrimSpace(rawHost)
		if host == "" {
			continue
		}
		wg.Add(1)
		go func(idx int, h string) {
			defer wg.Done()
			res := hostResult{Host: h}
			t0 := time.Now()
			refIPs := s.referenceIPv4s(ctx, h)
			if len(refIPs) > 0 {
				res.RefIP = refIPs[0]
			}

			pickedProv := ""
			pickedIP := ""
			passthroughProv := ""
			passthroughIP := ""
			var lastErr error
			for pIdx, p := range s.providers {
				r := s.resolvers[pIdx]
				if r == nil {
					continue
				}
				lCtx, cancel := context.WithTimeout(ctx, 2500*time.Millisecond)
				ip, err := r.LookupIPv4(lCtx, h)
				cancel()
				if err != nil || ip == "" {
					lastErr = err
					continue
				}
				if len(refIPs) > 0 && sameIPSet([]string{ip}, refIPs) {
					if passthroughIP == "" {
						passthroughProv = p.ID
						passthroughIP = ip
					}
					continue
				}
				pickedProv = p.ID
				pickedIP = ip
				res.Substituted = len(refIPs) > 0
				break
			}
			if pickedIP == "" && passthroughIP != "" {
				pickedProv = passthroughProv
				pickedIP = passthroughIP
			}
			res.LatencyMs = time.Since(t0).Milliseconds()
			if pickedIP == "" {
				if lastErr != nil {
					res.Error = lastErr.Error()
				} else {
					res.Error = "no DNS answer"
				}
				out[idx] = res
				return
			}
			res.Provider = pickedProv
			res.IP = pickedIP
			blocked, probeErr := checkRegionBlock(ctx, h, pickedIP, s.protect)
			res.LatencyMs = time.Since(t0).Milliseconds()
			if blocked {
				res.RegionBlocked = true
				res.Error = "region blocked"
			} else if probeErr != nil {
				res.Error = probeErr.Error()
			} else {
				res.OK = true
			}
			out[idx] = res
		}(i, host)
	}
	wg.Wait()

	filtered := make([]hostResult, 0, len(out))
	for _, r := range out {
		if r.Host != "" {
			filtered = append(filtered, r)
		}
	}
	data, _ := json.Marshal(struct {
		Results []hostResult `json:"results"`
	}{Results: filtered})
	return string(data)
}

func checkRegionBlock(ctx context.Context, host, ip string, protect ProtectFunc) (bool, error) {
	dialer := protectedDialer(4*time.Second, protect)
	tr := &http.Transport{
		DialContext: func(c context.Context, network, _ string) (net.Conn, error) {
			return dialer.DialContext(c, network, net.JoinHostPort(ip, "443"))
		},
		TLSClientConfig: &tls.Config{
			ServerName: host,
			MinVersion: tls.VersionTLS12,
		},
		DisableKeepAlives: true,
	}
	client := &http.Client{
		Transport: tr,
		Timeout:   5 * time.Second,
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, "https://"+host+"/", nil)
	if err != nil {
		return false, err
	}
	req.Header.Set("User-Agent", "Mozilla/5.0 (Linux; Android 14) BypassTunnel/1.1")
	resp, err := client.Do(req)
	if err != nil {
		return false, err
	}
	defer resp.Body.Close()
	buf, _ := io.ReadAll(io.LimitReader(resp.Body, 8192))
	return IsExplicitRegionBlock(resp.StatusCode, string(buf)), nil
}
