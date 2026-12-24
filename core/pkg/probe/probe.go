package probe

import (
	"context"
	"crypto/tls"
	"fmt"
	"io"
	"net"
	"net/http"
	"sync"
	"syscall"
	"time"

	"bypass-tunnel/core/pkg/dpi"
)

// ProtectFunc marks outbound sockets so they bypass Android's VpnService TUN interface.
type ProtectFunc func(fd int) bool

// Target defines a single HTTP/HTTPS endpoint to test.
type Target struct {
	ID  string `json:"id"`
	URL string `json:"url"`
}

// Result captures the outcome of probing a single target.
type Result struct {
	ID         string `json:"id"`
	URL        string `json:"url"`
	OK         bool   `json:"ok"`
	StatusCode int    `json:"status_code"`
	LatencyMs  int64  `json:"latency_ms"`
	Error      string `json:"error,omitempty"`
}

// PresetReport summarizes probing a single ciadpi preset.
type PresetReport struct {
	PresetID   string   `json:"preset_id"`
	Passed     int      `json:"passed"`
	Total      int      `json:"total"`
	AvgLatency int64    `json:"avg_latency_ms"`
	Results    []Result `json:"results"`
}

// DefaultTargets mirrors zapret_watchdog.sh and mihomo url-test endpoints.
var DefaultTargets = []Target{
	{ID: "connectivity", URL: "http://www.gstatic.com/generate_204"},
	{ID: "youtube", URL: "https://i.ytimg.com/generate_204"},
	{ID: "youtube_video", URL: "https://redirector.googlevideo.com/generate_204"},
	{ID: "telegram", URL: "https://web.telegram.org/"},
	{ID: "claude", URL: "https://claude.ai/"},
	{ID: "gemini", URL: "https://gemini.google.com/"},
	{ID: "roblox", URL: "https://www.roblox.com/"},
}

// DefaultDPITargets are the primary targets affected by ISP DPI throttling/blocking.
var DefaultDPITargets = []Target{
	{ID: "youtube", URL: "https://i.ytimg.com/generate_204"},
	{ID: "youtube_video", URL: "https://redirector.googlevideo.com/generate_204"},
	{ID: "roblox", URL: "https://www.roblox.com/"},
}

// ProbeAll tests all targets concurrently, optionally routing through socks5Addr.
func ProbeAll(ctx context.Context, targets []Target, socks5Addr string, timeout time.Duration, protect ProtectFunc) []Result {
	if len(targets) == 0 {
		targets = DefaultTargets
	}
	if timeout <= 0 {
		timeout = 5 * time.Second
	}

	client := newHTTPClient(socks5Addr, timeout, protect)
	results := make([]Result, len(targets))
	var wg sync.WaitGroup
	for i, target := range targets {
		wg.Add(1)
		go func(idx int, t Target) {
			defer wg.Done()
			results[idx] = probeOne(ctx, client, t, timeout)
		}(i, target)
	}
	wg.Wait()
	return results
}

// ProbeAllWithDialer tests all targets concurrently using a custom DialContext function
// (e.g. router.RouteDialTCP so probes follow the exact same routing path as app traffic).
func ProbeAllWithDialer(
	ctx context.Context,
	targets []Target,
	timeout time.Duration,
	dialFn func(ctx context.Context, network, addr string) (net.Conn, error),
) []Result {
	if len(targets) == 0 {
		targets = DefaultTargets
	}
	if timeout <= 0 {
		timeout = 5 * time.Second
	}
	tr := &http.Transport{
		DialContext:           dialFn,
		TLSHandshakeTimeout:   timeout,
		ResponseHeaderTimeout: timeout,
		DisableKeepAlives:     true,
	}
	client := &http.Client{
		Transport: tr,
		Timeout:   timeout,
	}
	results := make([]Result, len(targets))
	var wg sync.WaitGroup
	for i, target := range targets {
		wg.Add(1)
		go func(idx int, t Target) {
			defer wg.Done()
			results[idx] = probeOne(ctx, client, t, timeout)
		}(i, target)
	}
	wg.Wait()
	return results
}

func probeOne(ctx context.Context, client *http.Client, target Target, timeout time.Duration) Result {
	res := Result{ID: target.ID, URL: target.URL}
	qctx, cancel := context.WithTimeout(ctx, timeout)
	defer cancel()

	started := time.Now()
	req, err := http.NewRequestWithContext(qctx, http.MethodGet, target.URL, nil)
	if err != nil {
		res.Error = err.Error()
		return res
	}
	req.Header.Set("User-Agent", "bypass-tunnel-probe/1.0")

	resp, err := client.Do(req)
	if err != nil {
		res.Error = err.Error()
		return res
	}
	defer resp.Body.Close()
	_, _ = io.CopyN(io.Discard, resp.Body, 4096)

	res.StatusCode = resp.StatusCode
	res.LatencyMs = time.Since(started).Milliseconds()
	// Consider 2xx/3xx/403 (TLS + HTTP reached service, e.g. Cloudflare challenge) as reachable.
	res.OK = resp.StatusCode >= 200 && resp.StatusCode < 400
	return res
}

func newHTTPClient(socks5Addr string, timeout time.Duration, protect ProtectFunc) *http.Client {
	dialFn := func(ctx context.Context, network, addr string) (net.Conn, error) {
		if socks5Addr != "" {
			return dialSOCKS5(ctx, socks5Addr, addr, timeout)
		}
		d := &net.Dialer{
			Timeout: timeout,
			Control: func(netName, _ string, c syscall.RawConn) error {
				if protect == nil {
					return nil
				}
				var protectErr error
				if err := c.Control(func(fd uintptr) {
					if !protect(int(fd)) {
						protectErr = fmt.Errorf("protect(%d) rejected for %s", fd, netName)
					}
				}); err != nil {
					return err
				}
				return protectErr
			},
		}
		return d.DialContext(ctx, network, addr)
	}

	transport := &http.Transport{
		DialContext:         dialFn,
		DisableKeepAlives:   true,
		TLSHandshakeTimeout: timeout,
		TLSClientConfig:     &tls.Config{MinVersion: tls.VersionTLS12},
	}
	return &http.Client{
		Transport: transport,
		Timeout:   timeout,
		CheckRedirect: func(*http.Request, []*http.Request) error {
			return http.ErrUseLastResponse
		},
	}
}

// AutoSelectDPIPreset tests built-in ciadpi presets through a local SOCKS5 listener,
// picks the preset with the most passing targets (lowest average latency on tie),
// and leaves the winning preset running.
func AutoSelectDPIPreset(
	ctx context.Context,
	engine *dpi.Engine,
	listenAddr string,
	socketDir string,
	protect dpi.ProtectFunc,
	targets []Target,
	timeout time.Duration,
) (string, []PresetReport, error) {
	if listenAddr == "" {
		listenAddr = "127.0.0.1:1080"
	}
	if len(targets) == 0 {
		targets = DefaultDPITargets
	}
	if timeout <= 0 {
		timeout = 4 * time.Second
	}

	reports := make([]PresetReport, 0, len(dpi.DefaultPresets))
	bestID := ""
	bestPassed := -1
	bestLatency := int64(1 << 60)

	for _, preset := range dpi.DefaultPresets {
		if preset.ID == "direct" {
			continue
		}
		if ctx.Err() != nil {
			break
		}
		engine.Stop()
		if err := engine.Start(listenAddr, preset.ID, socketDir, protect); err != nil {
			reports = append(reports, PresetReport{
				PresetID: preset.ID,
				Total:    len(targets),
			})
			continue
		}
		// Give ciadpi event loop a moment to bind the listener.
		time.Sleep(150 * time.Millisecond)

		results := ProbeAll(ctx, targets, listenAddr, timeout, nil)
		passed := 0
		var latSum int64
		for _, r := range results {
			if r.OK {
				passed++
				latSum += r.LatencyMs
			}
		}
		avgLat := int64(0)
		if passed > 0 {
			avgLat = latSum / int64(passed)
		}
		reports = append(reports, PresetReport{
			PresetID:   preset.ID,
			Passed:     passed,
			Total:      len(targets),
			AvgLatency: avgLat,
			Results:    results,
		})

		better := passed > bestPassed || (passed == bestPassed && passed > 0 && avgLat < bestLatency)
		if better {
			bestID = preset.ID
			bestPassed = passed
			bestLatency = avgLat
		}
		// Fast exit when every target passes with healthy latency.
		if passed == len(targets) && avgLat < 1500 {
			return bestID, reports, nil
		}
	}

	if bestID == "" {
		engine.Stop()
		return "", reports, fmt.Errorf("no working ciadpi preset found")
	}

	if engine.ActivePreset() != bestID || !engine.IsRunning() {
		engine.Stop()
		if err := engine.Start(listenAddr, bestID, socketDir, protect); err != nil {
			return bestID, reports, err
		}
	}
	return bestID, reports, nil
}
