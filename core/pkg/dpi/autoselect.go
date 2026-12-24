package dpi

import (
	"context"
	"crypto/tls"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/url"
	"time"
)

// ProbeResult reports whether a preset actually loaded substantial real data through ciadpi.
type ProbeResult struct {
	Preset    string `json:"preset"`
	Service   string `json:"service"`
	OK        bool   `json:"ok"`
	Bytes     int64  `json:"bytes"`
	LatencyMs int64  `json:"latency_ms"`
	Error     string `json:"error,omitempty"`
}

type probeTarget struct {
	url      string
	minBytes int64
}

func targetsForService(serviceID string) []probeTarget {
	switch serviceID {
	case "youtube":
		// Verify real substantial payloads including googlevideo.com, not just generate_204.
		return []probeTarget{
			{url: "https://www.youtube.com/", minBytes: 16 * 1024},
			{url: "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg", minBytes: 8 * 1024},
			{url: "https://redirector.googlevideo.com/report_mapping", minBytes: 1024},
		}
	case "discord":
		return []probeTarget{
			{url: "https://discord.com/api/v9/experiments", minBytes: 100},
		}
	default:
		return []probeTarget{
			{url: "https://www.youtube.com/", minBytes: 16 * 1024},
		}
	}
}

// TargetURLForService returns the primary HTTPS endpoint for a service.
func TargetURLForService(serviceID string) string {
	targets := targetsForService(serviceID)
	if len(targets) == 0 {
		return ""
	}
	return targets[0].url
}

// VerifyPreset stops any running ciadpi instance, starts presetName, and performs real HTTPS
// downloads through it to confirm substantial data actually transfers.
func VerifyPreset(eng *Engine, listenAddr, presetName, cacheDir, serviceID string, protect ProtectFunc) ProbeResult {
	res := ProbeResult{Preset: presetName, Service: serviceID}
	eng.Stop()
	if err := eng.Start(listenAddr, presetName, cacheDir, protect); err != nil {
		res.Error = err.Error()
		return res
	}
	bound := eng.ListenAddr()
	if bound == "" {
		bound = listenAddr
	}
	proxyURL, err := url.Parse("socks5://" + bound)
	if err != nil {
		res.Error = err.Error()
		return res
	}

	transport := &http.Transport{
		Proxy: http.ProxyURL(proxyURL),
		TLSClientConfig: &tls.Config{
			MinVersion: tls.VersionTLS12,
		},
		DialContext: (&net.Dialer{
			Timeout: 4 * time.Second,
		}).DialContext,
		TLSHandshakeTimeout:   4 * time.Second,
		ResponseHeaderTimeout: 5 * time.Second,
		DisableKeepAlives:     true,
	}
	client := &http.Client{
		Transport: transport,
		Timeout:   8 * time.Second,
	}

	targets := targetsForService(serviceID)
	start := time.Now()
	var totalBytes int64
	for _, tgt := range targets {
		ctx, cancel := context.WithTimeout(context.Background(), 7*time.Second)
		req, err := http.NewRequestWithContext(ctx, http.MethodGet, tgt.url, nil)
		if err != nil {
			cancel()
			res.Error = err.Error()
			return res
		}
		req.Header.Set("User-Agent", "Mozilla/5.0 (Linux; Android 14) BypassTunnel/1.1")

		resp, err := client.Do(req)
		if err != nil {
			cancel()
			res.Error = fmt.Sprintf("%s: %v", tgt.url, err)
			return res
		}
		// Read up to 64 KB to verify real throughput rather than just headers.
		n, _ := io.CopyN(io.Discard, resp.Body, 64*1024)
		_ = resp.Body.Close()
		cancel()
		totalBytes += n

		if resp.StatusCode < 200 || resp.StatusCode >= 400 || n < tgt.minBytes {
			res.Error = fmt.Sprintf("%s: http %d (%d bytes < %d)", tgt.url, resp.StatusCode, n, tgt.minBytes)
			res.Bytes = totalBytes
			res.LatencyMs = time.Since(start).Milliseconds()
			return res
		}
	}

	res.OK = true
	res.Bytes = totalBytes
	res.LatencyMs = time.Since(start).Milliseconds()
	return res
}

// AutoSelectForService tries built-in presets sequentially (calling Stop before each Start)
// and ALWAYS restores the previous ciadpi state after finishing.
func AutoSelectForService(eng *Engine, listenAddr, cacheDir, serviceID string, protect ProtectFunc) ProbeResult {
	wasRunning := eng.IsRunning()
	prevAddr := eng.ListenAddr()
	prevPreset := eng.ActivePreset()

	restore := func() {
		eng.Stop()
		if wasRunning {
			addr := prevAddr
			if addr == "" {
				addr = listenAddr
			}
			_ = eng.Start(addr, prevPreset, cacheDir, protect)
		}
	}
	defer restore()

	var last ProbeResult
	for _, p := range DefaultPresets {
		r := VerifyPreset(eng, listenAddr, p.ID, cacheDir, serviceID, protect)
		last = r
		if r.OK {
			return r
		}
	}
	last.OK = false
	return last
}
