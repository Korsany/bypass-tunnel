package core

import (
	"context"
	"crypto/tls"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/netip"
	"syscall"
	"time"

	"bypass-tunnel/core/pkg/router"
)

const (
	githubProbeHost   = "github.com"
	githubProbeURL    = "https://github.com/robots.txt"
	githubDirectBonus = 60 * time.Millisecond
)

type githubProbeRes struct {
	ok  bool
	dur time.Duration
	err error
}

// GitHubRoute returns the last auto-probed route for GitHub ("direct", "awg", or "").
func GitHubRoute() string {
	mu.RLock()
	defer mu.RUnlock()
	return string(githubRoute)
}

func clearGitHubProbe() {
	mu.Lock()
	githubProbeGen++
	cancel := githubProbeCancel
	githubProbeCancel = nil
	githubRoute = ""
	mu.Unlock()
	if cancel != nil {
		cancel()
	}
}

func startGitHubProbe(protector Protector) {
	ctx, cancel := context.WithTimeout(context.Background(), 6*time.Second)
	mu.Lock()
	githubProbeGen++
	gen := githubProbeGen
	oldCancel := githubProbeCancel
	githubProbeCancel = cancel
	githubRoute = ""
	mu.Unlock()
	if oldCancel != nil {
		oldCancel()
	}

	var protectFn func(int) bool
	if protector != nil {
		protectFn = protector.Protect
	}

	go func() {
		defer cancel()
		ip, err := resolveGitHubIPv4(ctx, protectFn)
		if err != nil {
			flowLogger.Add("probe", "", githubProbeHost, "", "skip", "github-dns:"+err.Error())
			return
		}
		target := netip.AddrPortFrom(ip, 443)

		directDial := func(c context.Context) (net.Conn, error) {
			return protectedProbeDial(c, target.String(), protectFn)
		}
		awgDial := func(c context.Context) (net.Conn, error) {
			return tunnel.DialTCP(c, target)
		}

		dCh := make(chan githubProbeRes, 1)
		aCh := make(chan githubProbeRes, 1)
		go func() { dCh <- probeGitHubVia(ctx, 3*time.Second, directDial) }()
		go func() { aCh <- probeGitHubVia(ctx, 4*time.Second, awgDial) }()

		dRes := <-dCh
		aRes := <-aCh

		if ctx.Err() != nil {
			return
		}

		var chosen router.Action
		switch {
		case dRes.ok && !aRes.ok:
			chosen = router.ActionDirect
		case aRes.ok && !dRes.ok:
			chosen = router.ActionAWG
		case dRes.ok && aRes.ok:
			if dRes.dur <= aRes.dur+githubDirectBonus {
				chosen = router.ActionDirect
			} else {
				chosen = router.ActionAWG
			}
		}

		mu.Lock()
		active := githubProbeGen == gen
		if active && chosen != "" {
			githubRoute = chosen
		}
		mu.Unlock()

		if !active {
			return
		}
		label := string(chosen)
		if label == "" {
			label = "default"
		}
		detail := fmt.Sprintf("direct=%s awg=%s", formatProbeRes(dRes), formatProbeRes(aRes))
		flowLogger.Add("probe", "", githubProbeHost, target.String(), label, "github-auto "+detail)
	}()
}

func formatProbeRes(r githubProbeRes) string {
	if r.ok {
		return fmt.Sprintf("%dms", r.dur.Milliseconds())
	}
	if r.err != nil {
		return "err"
	}
	return "fail"
}

func protectedProbeDial(ctx context.Context, addr string, protect func(int) bool) (net.Conn, error) {
	d := &net.Dialer{
		Timeout: 3 * time.Second,
		Control: func(network, _ string, c syscall.RawConn) error {
			if protect == nil {
				return nil
			}
			var protectErr error
			if err := c.Control(func(fd uintptr) {
				if !protect(int(fd)) {
					protectErr = fmt.Errorf("protect(%d) rejected for %s", fd, network)
				}
			}); err != nil {
				return err
			}
			return protectErr
		},
	}
	return d.DialContext(ctx, "tcp", addr)
}

func probeGitHubVia(parent context.Context, timeout time.Duration, dial func(context.Context) (net.Conn, error)) githubProbeRes {
	ctx, cancel := context.WithTimeout(parent, timeout)
	defer cancel()
	start := time.Now()
	tr := &http.Transport{
		DialContext: func(c context.Context, _, _ string) (net.Conn, error) {
			return dial(c)
		},
		TLSClientConfig: &tls.Config{
			ServerName: githubProbeHost,
			MinVersion: tls.VersionTLS12,
		},
		DisableKeepAlives: true,
	}
	client := &http.Client{Transport: tr, Timeout: timeout}
	req, err := http.NewRequestWithContext(ctx, http.MethodHead, githubProbeURL, nil)
	if err != nil {
		return githubProbeRes{err: err}
	}
	req.Header.Set("User-Agent", "bypass-tunnel-probe")
	resp, err := client.Do(req)
	if err != nil {
		return githubProbeRes{err: err}
	}
	defer resp.Body.Close()
	_, _ = io.CopyN(io.Discard, resp.Body, 256)
	if resp.StatusCode >= 500 || resp.StatusCode == 0 {
		return githubProbeRes{err: fmt.Errorf("HTTP %d", resp.StatusCode)}
	}
	return githubProbeRes{ok: true, dur: time.Since(start)}
}

func resolveGitHubIPv4(ctx context.Context, protect func(int) bool) (netip.Addr, error) {
	// Prefer Cloudflare DoH over 1.1.1.1 (direct protected, then AWG) to bypass ISP DNS poisoning.
	cfAddr := netip.MustParseAddrPort("1.1.1.1:443")
	if ip, err := resolveIPv4ViaDoH(ctx, func(c context.Context) (net.Conn, error) {
		return protectedProbeDial(c, cfAddr.String(), protect)
	}); err == nil {
		return ip, nil
	}
	if tunnel.HasNetstack() {
		if ip, err := resolveIPv4ViaDoH(ctx, func(c context.Context) (net.Conn, error) {
			return tunnel.DialTCP(c, cfAddr)
		}); err == nil {
			return ip, nil
		}
	}
	dCtx, cancel := context.WithTimeout(ctx, 1500*time.Millisecond)
	defer cancel()
	ips, err := net.DefaultResolver.LookupNetIP(dCtx, "ip4", githubProbeHost)
	if err != nil || len(ips) == 0 {
		if err == nil {
			err = errors.New("no ipv4 answers")
		}
		return netip.Addr{}, err
	}
	return ips[0], nil
}

func resolveIPv4ViaDoH(parent context.Context, dial func(context.Context) (net.Conn, error)) (netip.Addr, error) {
	ctx, cancel := context.WithTimeout(parent, 2*time.Second)
	defer cancel()
	tr := &http.Transport{
		DialContext: func(c context.Context, _, _ string) (net.Conn, error) {
			return dial(c)
		},
		TLSClientConfig: &tls.Config{
			ServerName: "1.1.1.1",
			MinVersion: tls.VersionTLS12,
		},
		DisableKeepAlives: true,
	}
	client := &http.Client{Transport: tr, Timeout: 2 * time.Second}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, "https://1.1.1.1/dns-query?name="+githubProbeHost+"&type=A", nil)
	if err != nil {
		return netip.Addr{}, err
	}
	req.Header.Set("Accept", "application/dns-json")
	resp, err := client.Do(req)
	if err != nil {
		return netip.Addr{}, err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return netip.Addr{}, fmt.Errorf("doh HTTP %d", resp.StatusCode)
	}
	var payload struct {
		Answer []struct {
			Type int    `json:"type"`
			Data string `json:"data"`
		} `json:"Answer"`
	}
	if err := json.NewDecoder(io.LimitReader(resp.Body, 8192)).Decode(&payload); err != nil {
		return netip.Addr{}, err
	}
	for _, a := range payload.Answer {
		if a.Type == 1 {
			if ip, err := netip.ParseAddr(a.Data); err == nil && ip.Is4() {
				return ip, nil
			}
		}
	}
	return netip.Addr{}, errors.New("no A record in DoH reply")
}
