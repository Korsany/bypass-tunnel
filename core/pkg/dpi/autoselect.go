package dpi

import (
	"context"
	"crypto/tls"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/netip"
	"strconv"
	"strings"
	"sync"
	"time"

	"bypass-tunnel/core/pkg/doh"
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
	// anyStatus: any HTTP answer passes; the DPI failure here is silence.
	anyStatus bool
}

func (t probeTarget) passes(status int, n int64) bool {
	if t.anyStatus {
		return status > 0
	}
	return status >= 200 && status < 400 && n >= t.minBytes
}

// probeTimeouts returns TLS handshake and whole-request limits. A -A chain
// needs several silent timeouts before it reaches its later groups.
func probeTimeouts(preset string) (handshake, total time.Duration) {
	args := preset
	if p := LookupPreset(preset); p != nil {
		args = p.Args
	}
	if strings.Contains(args, " -A") {
		return 9 * time.Second, 10 * time.Second
	}
	return 3 * time.Second, 5 * time.Second
}

func targetsForService(serviceID string) []probeTarget {
	yt := []probeTarget{
		// Verify real substantial payloads including youtubei/googlevideo, not just generate_204.
		{label: "youtube", url: "https://www.youtube.com/", minBytes: 16 * 1024},
		{label: "ytimg", url: "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg", minBytes: 8 * 1024},
		// Answers with a short text about the client, not a payload.
		{label: "googlevideo", url: "https://redirector.googlevideo.com/report_mapping?di=no", minBytes: 16},
		{label: "youtubei", url: "https://youtubei.googleapis.com/generate_204", anyStatus: true},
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

type cachedIP struct {
	addr    netip.Addr
	expires time.Time
}

var (
	probeDNSMu    sync.Mutex
	probeDNSCache = map[string]cachedIP{}
)

// resolveProbeIPv4 resolves via DoH (bypassing ISP DNS poisoning) with a 5-min cache,
// falling back to the system resolver if DoH fails.
func resolveProbeIPv4(ctx context.Context, host string, protect ProtectFunc) (netip.Addr, error) {
	if addr, err := netip.ParseAddr(host); err == nil {
		return addr.Unmap(), nil
	}
	now := time.Now()
	probeDNSMu.Lock()
	if c, ok := probeDNSCache[host]; ok && now.Before(c.expires) {
		probeDNSMu.Unlock()
		return c.addr, nil
	}
	probeDNSMu.Unlock()

	rCtx, cancel := context.WithTimeout(ctx, 2500*time.Millisecond)
	defer cancel()
	if res, err := doh.NewResolver(doh.Config{
		Endpoints: doh.DefaultEndpoints,
		Timeout:   2000 * time.Millisecond,
		Protect:   doh.ProtectFunc(protect),
	}); err == nil {
		if ipStr, lerr := res.LookupIPv4(rCtx, host); lerr == nil {
			if addr, perr := netip.ParseAddr(ipStr); perr == nil && addr.Is4() {
				probeDNSMu.Lock()
				probeDNSCache[host] = cachedIP{addr: addr, expires: now.Add(5 * time.Minute)}
				probeDNSMu.Unlock()
				return addr, nil
			}
		}
	}
	ips, err := net.DefaultResolver.LookupNetIP(rCtx, "ip4", host)
	if err != nil || len(ips) == 0 {
		return netip.Addr{}, fmt.Errorf("resolve %s: %v", host, err)
	}
	addr := ips[0].Unmap()
	probeDNSMu.Lock()
	probeDNSCache[host] = cachedIP{addr: addr, expires: now.Add(2 * time.Minute)}
	probeDNSMu.Unlock()
	return addr, nil
}

// dialSOCKS5IPv4 connects to ciadpi using a numeric IPv4 address (ATYP=1) when available
// so ciadpi never calls plain C getaddrinfo() (which fails under ISP DNS poisoning on Android).
func dialSOCKS5IPv4(ctx context.Context, proxyAddr, targetAddr string, protect ProtectFunc) (net.Conn, error) {
	host, portStr, err := net.SplitHostPort(targetAddr)
	if err != nil {
		return nil, err
	}
	portNum, err := strconv.Atoi(portStr)
	if err != nil || portNum <= 0 || portNum > 65535 {
		return nil, fmt.Errorf("bad port %q", portStr)
	}
	ip, _ := resolveProbeIPv4(ctx, host, protect)

	d := net.Dialer{Timeout: 3000 * time.Millisecond}
	conn, err := d.DialContext(ctx, "tcp", proxyAddr)
	if err != nil {
		return nil, err
	}
	fail := func(e error) (net.Conn, error) {
		_ = conn.Close()
		return nil, e
	}
	_ = conn.SetDeadline(time.Now().Add(3500 * time.Millisecond))

	if _, err := conn.Write([]byte{0x05, 0x01, 0x00}); err != nil {
		return fail(err)
	}
	var greet [2]byte
	if _, err := io.ReadFull(conn, greet[:]); err != nil {
		return fail(err)
	}
	if greet[0] != 0x05 || greet[1] != 0x00 {
		return fail(errors.New("socks5 auth rejected"))
	}

	req := make([]byte, 0, 4+1+len(host)+2)
	req = append(req, 0x05, 0x01, 0x00)
	if ip.Is4() {
		a4 := ip.As4()
		req = append(req, 0x01)
		req = append(req, a4[:]...)
	} else {
		if len(host) == 0 || len(host) > 255 {
			return fail(errors.New("socks5 bad host"))
		}
		req = append(req, 0x03, byte(len(host)))
		req = append(req, host...)
	}
	var portBuf [2]byte
	binary.BigEndian.PutUint16(portBuf[:], uint16(portNum))
	req = append(req, portBuf[:]...)
	if _, err := conn.Write(req); err != nil {
		return fail(err)
	}

	var resp [4]byte
	if _, err := io.ReadFull(conn, resp[:]); err != nil {
		return fail(err)
	}
	if resp[0] != 0x05 || resp[1] != 0x00 {
		return fail(fmt.Errorf("socks5 code %d", resp[1]))
	}
	switch resp[3] {
	case 0x01:
		_, err = io.CopyN(io.Discard, conn, 6)
	case 0x04:
		_, err = io.CopyN(io.Discard, conn, 18)
	case 0x03:
		var lb [1]byte
		if _, err = io.ReadFull(conn, lb[:]); err == nil {
			_, err = io.CopyN(io.Discard, conn, int64(lb[0])+2)
		}
	default:
		return fail(fmt.Errorf("socks5 bad atyp %d", resp[3]))
	}
	if err != nil {
		return fail(err)
	}
	_ = conn.SetDeadline(time.Time{})
	return conn, nil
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

	handshake, total := probeTimeouts(presetName)
	transport := &http.Transport{
		TLSClientConfig: &tls.Config{
			MinVersion: tls.VersionTLS12,
		},
		DialContext: func(ctx context.Context, _, addr string) (net.Conn, error) {
			return dialSOCKS5IPv4(ctx, bound, addr, protect)
		},
		TLSHandshakeTimeout:   handshake,
		ResponseHeaderTimeout: total,
		DisableKeepAlives:     true,
	}
	client := &http.Client{
		Transport: transport,
		Timeout:   total,
	}

	start := time.Now()
	ctx, cancel := context.WithTimeout(context.Background(), total+500*time.Millisecond)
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
			ok := t.passes(resp.StatusCode, n)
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
