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

// ProbeResult reports whether a preset actually loaded data through ciadpi for a target service.
type ProbeResult struct {
	Preset    string `json:"preset"`
	Service   string `json:"service"`
	OK        bool   `json:"ok"`
	Bytes     int64  `json:"bytes"`
	LatencyMs int64  `json:"latency_ms"`
	Error     string `json:"error,omitempty"`
}

// TargetURLForService returns the real HTTPS endpoint used to verify data transfer for a service.
func TargetURLForService(serviceID string) string {
	switch serviceID {
	case "youtube":
		return "https://www.youtube.com/generate_204"
	case "discord":
		return "https://discord.com/api/v9/experiments"
	default:
		return "https://www.youtube.com/generate_204"
	}
}

// VerifyPreset starts ciadpi with presetName on listenAddr and performs a real HTTPS GET
// through it to verify that data actually flows (not just TCP connect).
func VerifyPreset(eng *Engine, listenAddr, presetName, cacheDir, serviceID string, protect ProtectFunc) ProbeResult {
	res := ProbeResult{Preset: presetName, Service: serviceID}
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
		Timeout:   6 * time.Second,
	}

	target := TargetURLForService(serviceID)
	ctx, cancel := context.WithTimeout(context.Background(), 6*time.Second)
	defer cancel()
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, target, nil)
	if err != nil {
		res.Error = err.Error()
		return res
	}
	req.Header.Set("User-Agent", "Mozilla/5.0 (Linux; Android 14) BypassTunnel/1.1")

	start := time.Now()
	resp, err := client.Do(req)
	if err != nil {
		res.Error = err.Error()
		return res
	}
	defer resp.Body.Close()
	n, _ := io.CopyN(io.Discard, resp.Body, 4096)
	res.LatencyMs = time.Since(start).Milliseconds()
	res.Bytes = n

	// 204 for youtube/generate_204 or 200 with real bytes for discord experiments.
	if resp.StatusCode == http.StatusNoContent || (resp.StatusCode >= 200 && resp.StatusCode < 400 && n > 0) {
		res.OK = true
		return res
	}
	res.Error = fmt.Sprintf("http %d (%d bytes)", resp.StatusCode, n)
	return res
}

// AutoSelectForService tries built-in presets sequentially until one actually loads data
// for serviceID. Returns the winning ProbeResult or an empty OK=false result if none worked.
func AutoSelectForService(eng *Engine, listenAddr, cacheDir, serviceID string, protect ProtectFunc) ProbeResult {
	presets := DefaultPresets
	var last ProbeResult
	for _, p := range presets {
		r := VerifyPreset(eng, listenAddr, p.ID, cacheDir, serviceID, protect)
		last = r
		if r.OK {
			return r
		}
	}
	eng.Stop()
	last.OK = false
	return last
}
