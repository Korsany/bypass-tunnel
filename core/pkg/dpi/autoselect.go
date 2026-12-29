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

// TargetResult reports the outcome for a single probe URL.
type TargetResult struct {
	Label     string `json:"label"`
	OK        bool   `json:"ok"`
	Status    int    `json:"status,omitempty"`
	Bytes     int64  `json:"bytes"`
	LatencyMs int64  `json:"latency_ms"`
	Error     string `json:"error,omitempty"`
}

// ProbeResult reports whether a preset or raw command actually loaded substantial real data through ciadpi.
type ProbeResult struct {
	Preset    string         `json:"preset"`
	Service   string         `json:"service"`
	OK        bool           `json:"ok"`
	Passed    int            `json:"passed"`
	Total     int            `json:"total"`
	Bytes     int64          `json:"bytes"`
	LatencyMs int64          `json:"latency_ms"`
	Error     string         `json:"error,omitempty"`
	Targets   []TargetResult `json:"targets,omitempty"`
}

type probeTarget struct {
	label    string
	url      string
	minBytes int64
}

func targetsForService(serviceID string) []probeTarget {
	yt := []probeTarget{
		// Verify real substantial payloads including youtubei/googlevideo, not just generate_204.
		{label: "youtube", url: "https://www.youtube.com/", minBytes: 16 * 1024},
		{label: "ytimg", url: "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg", minBytes: 8 * 1024},
		// Answers with a short text about the client, not a payload.
		{label: "googlevideo", url: "https://redirector.googlevideo.com/report_mapping?di=no", minBytes: 16},
	}
	dc := []probeTarget{
		{label: "discord", url: "https://discord.com/api/v9/experiments", minBytes: 100},
		{label: "dc-cdn", url: "https://cdn.discordapp.com/embed/avatars/0.png", minBytes: 500},
	}
	switch serviceID {
	case "youtube":
		return yt
	case "discord":
		return dc
	case "all", "both":
		return append(yt, dc...)
	default:
		return yt
	}
}

// VerifyPreset stops any running ciadpi instance, starts presetName (or raw CLI args), and performs
// concurrent real HTTPS downloads through it to confirm substantial data actually transfers.
func VerifyPreset(eng *Engine, listenAddr, presetName, cacheDir, serviceID string, protect ProtectFunc) ProbeResult {
	targets := targetsForService(serviceID)
	targetResults := make([]TargetResult, len(targets))
	res := ProbeResult{Preset: presetName, Service: serviceID, Total: len(targets)}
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
			Timeout: 3000 * time.Millisecond,
		}).DialContext,
		TLSHandshakeTimeout:   3000 * time.Millisecond,
		ResponseHeaderTimeout: 3500 * time.Millisecond,
		DisableKeepAlives:     true,
	}
	client := &http.Client{
		Transport: transport,
		Timeout:   5000 * time.Millisecond,
	}

	start := time.Now()
	ctx, cancel := context.WithTimeout(context.Background(), 5500*time.Millisecond)
	defer cancel()

	var (
		mu         sync.Mutex
		wg         sync.WaitGroup
		totalBytes int64
		passed     int
		firstErr   string
	)
	for idx, tgt := range targets {
		wg.Add(1)
		go func(i int, t probeTarget) {
			defer wg.Done()
			tStart := time.Now()
			tr := TargetResult{Label: t.label}
			req, err := http.NewRequestWithContext(ctx, http.MethodGet, t.url, nil)
			if err != nil {
				tr.Error = err.Error()
				tr.LatencyMs = time.Since(tStart).Milliseconds()
				mu.Lock()
				targetResults[i] = tr
				if firstErr == "" {
					firstErr = err.Error()
				}
				mu.Unlock()
				return
			}
			req.Header.Set("User-Agent", "Mozilla/5.0 (Linux; Android 14) BypassTunnel/1.3.8")

			resp, err := client.Do(req)
			if err != nil {
				tr.Error = err.Error()
				tr.LatencyMs = time.Since(tStart).Milliseconds()
				mu.Lock()
				targetResults[i] = tr
				if firstErr == "" {
					firstErr = fmt.Sprintf("%s: %v", t.label, err)
				}
				mu.Unlock()
				return
			}
			// Read up to 64 KB to verify real throughput rather than just headers.
			n, _ := io.CopyN(io.Discard, resp.Body, 64*1024)
			_ = resp.Body.Close()

			tr.Status = resp.StatusCode
			tr.Bytes = n
			tr.LatencyMs = time.Since(tStart).Milliseconds()
			ok := resp.StatusCode >= 200 && resp.StatusCode < 400 && n >= t.minBytes
			tr.OK = ok
			if !ok {
				tr.Error = fmt.Sprintf("http %d (%dB < %dB)", resp.StatusCode, n, t.minBytes)
			}

			mu.Lock()
			targetResults[i] = tr
			totalBytes += n
			if ok {
				passed++
			} else if firstErr == "" {
				firstErr = fmt.Sprintf("%s: %s", t.label, tr.Error)
			}
			mu.Unlock()
		}(idx, tgt)
	}
	wg.Wait()

	res.Passed = passed
	res.Bytes = totalBytes
	res.LatencyMs = time.Since(start).Milliseconds()
	res.Targets = targetResults
	if passed == len(targets) {
		res.OK = true
		return res
	}
	if firstErr != "" {
		res.Error = firstErr
	}
	return res
}

// AutoSelectForService tries built-in presets sequentially (skipping "direct", calling Stop before each Start)
// and ALWAYS restores the previous ciadpi state after finishing.
// Returns the first preset passing all targets, or the highest-scoring partial match (with OK=false).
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

	var best ProbeResult
	bestSet := false
	for _, p := range DefaultPresets {
		if p.ID == "direct" {
			continue
		}
		r := VerifyPreset(eng, listenAddr, p.ID, cacheDir, serviceID, protect)
		if r.OK {
			return r
		}
		if !bestSet ||
			r.Passed > best.Passed ||
			(r.Passed == best.Passed && r.Bytes > best.Bytes) ||
			(r.Passed == best.Passed && r.Bytes == best.Bytes && r.LatencyMs < best.LatencyMs) {
			best = r
			bestSet = true
		}
	}
	best.OK = false
	return best
}
