package core

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/netip"
	"time"

	"bypass-tunnel/core/pkg/awg"
	"bypass-tunnel/core/pkg/config"
)

const (
	speedHost  = "speed.cloudflare.com"
	speedBytes = 3_000_000
)

// SpeedTestAWG downloads through a separate, temporary tunnel and returns Mbit/s.
// It refuses while a tunnel is running: a second session with the same key would disturb it.
func SpeedTestAWG(name, configText, resolvedEndpoint string, protector Protector) (float64, error) {
	cfg, err := config.ParseAwgConf(name, []byte(configText))
	if err != nil {
		return 0, err
	}
	return speedTest(cfg, resolvedEndpoint, protector)
}

func speedTest(cfg *config.AwgConfig, endpoint string, protector Protector) (float64, error) {
	if IsRunning() {
		return 0, errors.New("сначала выключи туннель")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 12*time.Second)
	defer cancel()
	ips, err := net.DefaultResolver.LookupNetIP(ctx, "ip4", speedHost)
	if err != nil || len(ips) == 0 {
		return 0, fmt.Errorf("не найден %s: %v", speedHost, err)
	}
	var protect awg.ProtectFunc
	if protector != nil {
		protect = protector.Protect
	}
	t := &awg.Tunnel{}
	if err := t.StartNetstack(cfg, endpoint, protect); err != nil {
		return 0, err
	}
	defer t.Stop()

	client := &http.Client{Transport: &http.Transport{
		DisableKeepAlives: true,
		ForceAttemptHTTP2: true,
		DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
			return t.DialTCP(ctx, netip.AddrPortFrom(ips[0].Unmap(), 443))
		},
	}}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet,
		fmt.Sprintf("https://%s/__down?bytes=%d", speedHost, speedBytes), nil)
	if err != nil {
		return 0, err
	}
	resp, err := client.Do(req)
	if err != nil {
		return 0, errors.New("нет ответа через профиль")
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return 0, fmt.Errorf("HTTP %d", resp.StatusCode)
	}
	begin := time.Now()
	n, err := io.Copy(io.Discard, resp.Body)
	// A slow profile hits the deadline: what arrived until then still measures its speed.
	if n < 64<<10 {
		return 0, fmt.Errorf("получено только %d КБ: %v", n>>10, err)
	}
	return float64(n) * 8 / 1e6 / time.Since(begin).Seconds(), nil
}
