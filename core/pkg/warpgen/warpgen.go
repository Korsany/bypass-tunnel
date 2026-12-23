package warpgen

import (
	"bytes"
	"context"
	"crypto/ecdh"
	"crypto/rand"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math/big"
	"net"
	"net/http"
	"strings"
	"syscall"
	"time"
)

// ProtectFunc marks outbound sockets so they bypass Android's VpnService TUN interface.
type ProtectFunc func(fd int) bool

// Options controls generated Cloudflare WARP AmneziaWG configuration.
type Options struct {
	ProfileType string // "awg2", "awg3", "awg31", "wg"
	DNSPreset   string // "1111", "8888", "bezmezhau", "geodema", "geohide", "malw"
	IncludeIPv6 bool
	Protect     ProtectFunc
}

var dnsPresets = map[string]struct {
	v4 string
	v6 string
}{
	"1111":      {v4: "1.1.1.1, 1.0.0.1", v6: "2606:4700:4700::1111, 2606:4700:4700::1001"},
	"8888":      {v4: "8.8.8.8, 8.8.4.4", v6: "2001:4860:4860::8888, 2001:4860:4860::8844"},
	"bezmezhau": {v4: "143.20.64.55, 31.58.216.201", v6: ""},
	"geodema":   {v4: "2.27.169.10, 2.27.169.11", v6: ""},
	"geohide":   {v4: "37.221.93.141, 37.221.93.128, 45.13.237.213, 31.25.239.132, 143.20.64.192", v6: ""},
	"malw":      {v4: "179.254.166.171, 164.5.224.81", v6: "2a12:bec4:1bb0:27dd::2, 2a13:82c0:0:d::3"},
}

// Known reliable Cloudflare WARP endpoints matching warp-generation-config.github.io.
var warpEndpoints = []string{
	"162.159.192.1:2408",
	"162.159.193.1:2408",
	"162.159.195.1:2408",
	"188.114.96.1:7559",
	"188.114.97.1:1701",
	"188.114.98.1:4500",
	"188.114.99.5:3138",
	"8.35.211.3:968",
	"8.35.211.10:2408",
	"8.39.125.3:3581",
}

type regResponse struct {
	Config struct {
		Interface struct {
			Addresses struct {
				V4 string `json:"v4"`
				V6 string `json:"v6"`
			} `json:"addresses"`
		} `json:"interface"`
		Peers []struct {
			PublicKey string `json:"public_key"`
		} `json:"peers"`
	} `json:"config"`
}

// Generate registers a fresh Cloudflare WARP device keypair and returns an AmneziaWG .conf text.
func Generate(ctx context.Context, opts Options) (string, string, error) {
	priv, err := ecdh.X25519().GenerateKey(rand.Reader)
	if err != nil {
		return "", "", fmt.Errorf("generate X25519 key: %w", err)
	}
	privB64 := base64.StdEncoding.EncodeToString(priv.Bytes())
	pubB64 := base64.StdEncoding.EncodeToString(priv.PublicKey().Bytes())

	reg, err := registerWarp(ctx, pubB64, opts.Protect)
	if err != nil {
		return "", "", err
	}
	if len(reg.Config.Peers) == 0 || reg.Config.Peers[0].PublicKey == "" {
		return "", "", errors.New("WARP API returned no peer public key")
	}
	v4 := strings.TrimSpace(reg.Config.Interface.Addresses.V4)
	v6 := strings.TrimSpace(reg.Config.Interface.Addresses.V6)
	if v4 == "" {
		v4 = "172.16.0.2"
	}

	dnsKey := strings.ToLower(strings.TrimSpace(opts.DNSPreset))
	dnsEntry, ok := dnsPresets[dnsKey]
	if !ok {
		dnsKey = "1111"
		dnsEntry = dnsPresets[dnsKey]
	}

	profileType := strings.ToLower(strings.TrimSpace(opts.ProfileType))
	if profileType == "" {
		profileType = "awg2"
	}

	addr := v4
	dns := dnsEntry.v4
	allowedIPs := "0.0.0.0/0"
	if opts.IncludeIPv6 {
		if v6 != "" {
			addr = v4 + ", " + v6
		}
		if dnsEntry.v6 != "" {
			dns = dnsEntry.v4 + ", " + dnsEntry.v6
		}
		allowedIPs = "0.0.0.0/0, ::/0"
	}

	endpoint := pickRandom(warpEndpoints)
	var b strings.Builder
	b.WriteString("[Interface]\n")
	fmt.Fprintf(&b, "PrivateKey = %s\n", privB64)
	fmt.Fprintf(&b, "Address = %s\n", addr)
	fmt.Fprintf(&b, "DNS = %s\n", dns)
	b.WriteString("MTU = 1280\n")

	if profileType != "wg" {
		b.WriteString("S1 = 0\nS2 = 0\nS3 = 0\nS4 = 0\n")
		b.WriteString("Jc = 6\nJmin = 10\nJmax = 50\n")
		b.WriteString("H1 = 1\nH2 = 2\nH3 = 3\nH4 = 4\n")
		b.WriteString("I1 = <b 0xc50000000108><r 8><b 0x00004400><r 48>\n")
	}
	if profileType == "awg3" || profileType == "awg31" {
		fmt.Fprintf(&b, "ContentPaddingAddition = %d\n", randRange(36, 84))
		fmt.Fprintf(&b, "RekeyAfterTime = %d\n", randRange(120, 140))
		b.WriteString("RekeyTimeout = 8\n")
		fmt.Fprintf(&b, "RejectAfterTime = %d\n", randRange(172, 185))
		fmt.Fprintf(&b, "KeepaliveTimeout = %d\n", randRange(10, 18))
		fmt.Fprintf(&b, "MaxHandshakeAttempts = %d\n", randRange(20, 26))
	}
	if profileType == "awg31" {
		b.WriteString("RandomTrailers = on\n")
		b.WriteString("DisableCookies = on\n")
	}

	b.WriteString("\n[Peer]\n")
	fmt.Fprintf(&b, "PublicKey = %s\n", reg.Config.Peers[0].PublicKey)
	fmt.Fprintf(&b, "AllowedIPs = %s\n", allowedIPs)
	fmt.Fprintf(&b, "Endpoint = %s\n", endpoint)

	fileName := fmt.Sprintf("warp_%s_%s.conf", profileType, dnsKey)
	return fileName, b.String(), nil
}

func registerWarp(ctx context.Context, pubKey string, protect ProtectFunc) (*regResponse, error) {
	payload := map[string]any{
		"key":          pubKey,
		"install_id":   "",
		"fcm_token":    "",
		"tos":          time.Now().UTC().Format("2006-01-02T15:04:05.000Z"),
		"type":         "Android",
		"locale":       "en_US",
		"model":        "PC",
		"warp_enabled": true,
	}
	body, err := json.Marshal(payload)
	if err != nil {
		return nil, err
	}

	dialer := &net.Dialer{
		Timeout: 8 * time.Second,
		Control: func(network, _ string, c syscall.RawConn) error {
			if protect == nil {
				return nil
			}
			var perr error
			if err := c.Control(func(fd uintptr) {
				if !protect(int(fd)) {
					perr = fmt.Errorf("protect(%d) failed for %s", fd, network)
				}
			}); err != nil {
				return err
			}
			return perr
		},
	}
	client := &http.Client{
		Timeout:   12 * time.Second,
		Transport: &http.Transport{DialContext: dialer.DialContext},
	}

	req, err := http.NewRequestWithContext(ctx, http.MethodPost, "https://api.cloudflareclient.com/v0a2158/reg", bytes.NewReader(body))
	if err != nil {
		return nil, err
	}
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("User-Agent", "okhttp/3.12.1")
	req.Header.Set("CF-Client-Version", "a-6.11-2223")

	resp, err := client.Do(req)
	if err != nil {
		return nil, fmt.Errorf("WARP API request failed: %w", err)
	}
	defer resp.Body.Close()
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		msg, _ := io.ReadAll(io.LimitReader(resp.Body, 512))
		return nil, fmt.Errorf("WARP API HTTP %d: %s", resp.StatusCode, strings.TrimSpace(string(msg)))
	}

	var out regResponse
	if err := json.NewDecoder(resp.Body).Decode(&out); err != nil {
		return nil, fmt.Errorf("decode WARP response: %w", err)
	}
	return &out, nil
}

func pickRandom(items []string) string {
	n, err := rand.Int(rand.Reader, big.NewInt(int64(len(items))))
	if err != nil {
		return items[0]
	}
	return items[n.Int64()]
}

func randRange(lo, hi int) int {
	if hi <= lo {
		return lo
	}
	n, err := rand.Int(rand.Reader, big.NewInt(int64(hi-lo+1)))
	if err != nil {
		return lo
	}
	return lo + int(n.Int64())
}
