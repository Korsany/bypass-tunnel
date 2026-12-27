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

// AISwitcher manages smart DNS resolution strictly for AI domains with automatic provider failover.
type AISwitcher struct {
	mu        sync.Mutex
	providers []AIDNSProvider
	resolvers []*Resolver
	activeIdx int
	protect   ProtectFunc
}

// NewAISwitcher creates an AI-only DoH switcher cycling through DefaultAIProviders.
func NewAISwitcher(protect ProtectFunc) (*AISwitcher, error) {
	s := &AISwitcher{
		providers: DefaultAIProviders,
		resolvers: make([]*Resolver, len(DefaultAIProviders)),
		protect:   protect,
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
}

// Resolve tries the active provider first, then cycles through remaining smart DNS providers.
// Never falls back to normal DNS.
func (s *AISwitcher) Resolve(ctx context.Context, query []byte) ([]byte, error) {
	s.mu.Lock()
	start := s.activeIdx
	n := len(s.providers)
	s.mu.Unlock()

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
		if err == nil && len(resp) >= 12 {
			if offset != 0 {
				s.mu.Lock()
				s.activeIdx = idx
				s.mu.Unlock()
			}
			return resp, nil
		}
		lastErr = err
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

// SelectBestProvider probes smart DNS providers against testDomain (e.g. "chatgpt.com")
// verifying both DNS resolution and absence of explicit region block.
func (s *AISwitcher) SelectBestProviderJSON(ctx context.Context, testDomain string) string {
	if strings.TrimSpace(testDomain) == "" {
		testDomain = "chatgpt.com"
	}
	type result struct {
		ID            string `json:"id"`
		Endpoint      string `json:"endpoint"`
		OK            bool   `json:"ok"`
		LatencyMs     int64  `json:"latency_ms"`
		RegionBlocked bool   `json:"region_blocked,omitempty"`
		Error         string `json:"error,omitempty"`
	}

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
			if fallbackID == "" {
				fallbackID = p.ID
				fallbackIdx = i
			}
			continue
		}
		res.OK = true
		results = append(results, res)
		if selected == "" {
			selected = p.ID
			selectedIdx = i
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
