package probe

import (
	"context"
	"crypto/tls"
	"fmt"
	"io"
	"net"
	"net/http"
	"strings"
	"sync"
	"syscall"
	"time"

	"bypass-tunnel/core/pkg/dpi"
)

// ProtectFunc marks outbound sockets so they bypass Android's VpnService TUN interface.
type ProtectFunc func(fd int) bool

// Target defines a single HTTP/HTTPS endpoint to test.
type Target struct {
	ID       string `json:"id"`
	URL      string `json:"url"`
	MinBytes int64  `json:"min_bytes,omitempty"`
	// AnyStatus passes on any HTTP answer (the DPI failure is silence).
	AnyStatus bool `json:"any_status,omitempty"`
}

// Result captures the outcome of probing a single target.
type Result struct {
	ID         string `json:"id"`
	URL        string `json:"url"`
	OK         bool   `json:"ok"`
	StatusCode int    `json:"status_code"`
	Bytes      int64  `json:"bytes,omitempty"`
	LatencyMs  int64  `json:"latency_ms"`
	Error      string `json:"error,omitempty"`
}

// PresetReport summarizes probing a single ciadpi preset.
type PresetReport struct {
	PresetID   string   `json:"preset_id"`
	Passed     int      `json:"passed"`
	Total      int      `json:"total"`
	Bytes      int64    `json:"bytes,omitempty"`
	AvgLatency int64    `json:"avg_latency_ms"`
	Results    []Result `json:"results"`
}

// DefaultTargets mirrors zapret_watchdog.sh and mihomo url-test endpoints.
var DefaultTargets = []Target{
	{ID: "connectivity", URL: "http://www.gstatic.com/generate_204"},
	{ID: "youtube", URL: "https://www.youtube.com/", MinBytes: 16 * 1024},
	{ID: "youtube_img", URL: "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg", MinBytes: 8 * 1024},
	{ID: "youtube_video", URL: "https://redirector.googlevideo.com/report_mapping?di=no", MinBytes: 16},
	{ID: "discord", URL: "https://discord.com/api/v9/experiments", MinBytes: 100},
	{ID: "discord_cdn", URL: "https://cdn.discordapp.com/embed/avatars/0.png", MinBytes: 500},
	{ID: "telegram", URL: "https://web.telegram.org/"},
	{ID: "claude", URL: "https://claude.ai/"},
	{ID: "gemini", URL: "https://gemini.google.com/"},
}

// DefaultDPITargets verify substantial real payloads for YouTube and Discord (0-byte generate_204
// passes even when Russian ISP DPI throttles actual video/media streams).
var DefaultDPITargets = []Target{
	{ID: "youtube", URL: "https://www.youtube.com/", MinBytes: 16 * 1024},
	{ID: "youtube_img", URL: "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg", MinBytes: 8 * 1024},
	{ID: "youtube_video", URL: "https://redirector.googlevideo.com/report_mapping?di=no", MinBytes: 16},
	{ID: "youtubei", URL: "https://youtubei.googleapis.com/generate_204", AnyStatus: true},
	{ID: "discord", URL: "https://discord.com/api/v9/experiments", MinBytes: 100},
	{ID: "discord_cdn", URL: "https://cdn.discordapp.com/embed/avatars/0.png", MinBytes: 500},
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
	req.Header.Set("User-Agent", "Mozilla/5.0 (Linux; Android 14) BypassTunnel/1.3.5")

	resp, err := client.Do(req)
	if err != nil {
		res.Error = err.Error()
		return res
	}
	defer resp.Body.Close()
	readLimit := int64(64 * 1024)
	if target.MinBytes > readLimit {
		readLimit = target.MinBytes
	}
	n, _ := io.CopyN(io.Discard, resp.Body, readLimit)

	res.StatusCode = resp.StatusCode
	res.Bytes = n
	res.LatencyMs = time.Since(started).Milliseconds()
	res.OK = resp.StatusCode >= 200 && resp.StatusCode < 400 && n >= target.MinBytes
	if target.AnyStatus {
		res.OK = true
	}
	if !res.OK && resp.StatusCode >= 200 && resp.StatusCode < 400 && n < target.MinBytes {
		res.Error = fmt.Sprintf("short body: %d < %d bytes", n, target.MinBytes)
	}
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
	if timeout < 4000*time.Millisecond {
		timeout = 4000 * time.Millisecond
	}

	reports := make([]PresetReport, 0, len(dpi.DefaultPresets))
	bestID := ""
	bestPassed := -1
	bestBytes := int64(-1)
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

		presetTimeout := timeout
		if strings.Contains(preset.Args, " -A") && presetTimeout < 10*time.Second {
			presetTimeout = 10 * time.Second
		}
		results := ProbeAll(ctx, targets, listenAddr, presetTimeout, nil)
		passed := 0
		var latSum int64
		var byteSum int64
		for _, r := range results {
			byteSum += r.Bytes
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
			Bytes:      byteSum,
			AvgLatency: avgLat,
			Results:    results,
		})

		better := passed > bestPassed ||
			(passed == bestPassed && byteSum > bestBytes) ||
			(passed == bestPassed && byteSum == bestBytes && passed > 0 && avgLat < bestLatency)
		if better {
			bestID = preset.ID
			bestPassed = passed
			bestBytes = byteSum
			bestLatency = avgLat
		}
		// Fast exit when every real-payload target passes with healthy latency.
		if passed == len(targets) && avgLat < 3000 {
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
