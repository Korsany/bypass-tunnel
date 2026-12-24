package dpi

import (
	"context"
	"crypto/tls"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/url"
	"sync"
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

// VerifyPreset stops any running ciadpi instance, starts presetName, and performs concurrent real HTTPS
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
			Timeout: 2500 * time.Millisecond,
		}).DialContext,
		TLSHandshakeTimeout:   2500 * time.Millisecond,
		ResponseHeaderTimeout: 3000 * time.Millisecond,
		DisableKeepAlives:     true,
	}
	client := &http.Client{
		Transport: transport,
		Timeout:   4500 * time.Millisecond,
	}

	targets := targetsForService(serviceID)
	start := time.Now()
	ctx, cancel := context.WithTimeout(context.Background(), 4500*time.Millisecond)
	defer cancel()

	var (
		mu         sync.Mutex
		wg         sync.WaitGroup
		totalBytes int64
		firstErr   string
	)
	for _, tgt := range targets {
		wg.Add(1)
		go func(t probeTarget) {
			defer wg.Done()
			req, err := http.NewRequestWithContext(ctx, http.MethodGet, t.url, nil)
			if err != nil {
				mu.Lock()
				if firstErr == "" {
					firstErr = err.Error()
				}
				mu.Unlock()
				cancel()
				return
			}
			req.Header.Set("User-Agent", "Mozilla/5.0 (Linux; Android 14) BypassTunnel/1.1")

			resp, err := client.Do(req)
			if err != nil {
				mu.Lock()
				if firstErr == "" {
					firstErr = fmt.Sprintf("%s: %v", t.url, err)
				}
				mu.Unlock()
				cancel()
				return
			}
			// Read up to 64 KB to verify real throughput rather than just headers.
			n, _ := io.CopyN(io.Discard, resp.Body, 64*1024)
			_ = resp.Body.Close()

			mu.Lock()
			totalBytes += n
			if resp.StatusCode < 200 || resp.StatusCode >= 400 || n < t.minBytes {
				if firstErr == "" {
					firstErr = fmt.Sprintf("%s: http %d (%d bytes < %d)", t.url, resp.StatusCode, n, t.minBytes)
				}
				mu.Unlock()
				cancel()
				return
			}
			mu.Unlock()
		}(tgt)
	}
	wg.Wait()

	res.Bytes = totalBytes
	res.LatencyMs = time.Since(start).Milliseconds()
	if firstErr != "" {
		res.Error = firstErr
		return res
	}
	res.OK = true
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
