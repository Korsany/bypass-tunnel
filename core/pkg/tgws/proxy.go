package tgws

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"net"
	"net/url"
	"strconv"
	"strings"
	"sync"
	"time"
)

// ProtectFunc marks outbound sockets so they bypass Android's VpnService TUN interface.
type ProtectFunc func(fd int) bool

var (
	dcDefaultIPs = map[int]string{
		1:   "149.154.175.50",
		2:   "149.154.167.51",
		3:   "149.154.175.100",
		4:   "149.154.167.91",
		5:   "149.154.171.5",
		203: "91.105.192.100",
	}
	dcRedirects = map[int]string{
		2: "149.154.167.220",
		4: "149.154.167.220",
	}
	dcTestIPs = map[int]string{
		1: "149.154.175.10",
		2: "149.154.167.40",
		3: "149.154.175.117",
	}
)

// Config configures the embedded local Telegram MTProto-over-WebSocket proxy.
type Config struct {
	ListenAddr      string   // e.g. "127.0.0.1:1443"
	SecretHex       string   // 16-byte hex secret; random if empty
	CFWorkerDomains []string // optional Cloudflare Worker domains (fallback via /apiws?dst=&dc=)
	TestDC          bool
	Protect         ProtectFunc
	DialTimeout     time.Duration
}

// Proxy accepts local Telegram MTProto connections and tunnels them to kws*.web.telegram.org via WSS,
// falling back to configured Cloudflare Workers and then direct protected TCP.
type Proxy struct {
	mu              sync.Mutex
	ln              net.Listener
	wg              sync.WaitGroup
	secret          []byte
	secretH         string
	listen          string
	cfWorkerDomains []string
	testDC          bool
	protect         ProtectFunc
	timeout         time.Duration
	running         bool
}

// NewProxy constructs a new tg-ws-proxy instance.
func NewProxy(cfg Config) (*Proxy, error) {
	if cfg.ListenAddr == "" {
		cfg.ListenAddr = "127.0.0.1:1443"
	}
	if cfg.DialTimeout <= 0 {
		cfg.DialTimeout = 8 * time.Second
	}

	var secret []byte
	if cfg.SecretHex == "" {
		secret = make([]byte, 16)
		if _, err := rand.Read(secret); err != nil {
			return nil, err
		}
	} else {
		var err error
		secret, err = hex.DecodeString(cfg.SecretHex)
		if err != nil || len(secret) != 16 {
			return nil, errors.New("secret must be 16-byte hex string")
		}
	}

	return &Proxy{
		secret:          secret,
		secretH:         hex.EncodeToString(secret),
		listen:          cfg.ListenAddr,
		cfWorkerDomains: append([]string(nil), cfg.CFWorkerDomains...),
		testDC:          cfg.TestDC,
		protect:         cfg.Protect,
		timeout:         cfg.DialTimeout,
	}, nil
}

// Start binds the local TCP listener and begins serving Telegram clients.
// Returns the tg://proxy link for Telegram.
func (p *Proxy) Start() (string, error) {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.running {
		return p.proxyLinkLocked(), nil
	}

	ln, err := net.Listen("tcp", p.listen)
	if err != nil {
		return "", err
	}
	p.ln = ln
	p.listen = ln.Addr().String()
	p.running = true

	p.wg.Add(1)
	go p.acceptLoop(ln)
	return p.proxyLinkLocked(), nil
}

// Stop closes the local listener and waits for the accept loop to exit.
func (p *Proxy) Stop() {
	p.mu.Lock()
	if !p.running {
		p.mu.Unlock()
		return
	}
	ln := p.ln
	p.ln = nil
	p.running = false
	p.mu.Unlock()

	if ln != nil {
		_ = ln.Close()
	}
	p.wg.Wait()
}

// IsRunning reports whether the proxy is listening.
func (p *Proxy) IsRunning() bool {
	p.mu.Lock()
	defer p.mu.Unlock()
	return p.running
}

// ProxyLink returns the tg://proxy URL for configuring Telegram.
func (p *Proxy) ProxyLink() string {
	p.mu.Lock()
	defer p.mu.Unlock()
	if !p.running {
		return ""
	}
	return p.proxyLinkLocked()
}

func (p *Proxy) proxyLinkLocked() string {
	host, port, err := net.SplitHostPort(p.listen)
	if err != nil {
		return ""
	}
	if host == "" || host == "0.0.0.0" || host == "::" {
		host = "127.0.0.1"
	}
	return fmt.Sprintf("tg://proxy?server=%s&port=%s&secret=%s", host, port, p.secretH)
}

func (p *Proxy) acceptLoop(ln net.Listener) {
	defer p.wg.Done()
	for {
		conn, err := ln.Accept()
		if err != nil {
			return
		}
		go p.handleClient(conn)
	}
}

func (p *Proxy) handleClient(client net.Conn) {
	defer client.Close()
	if tc, ok := client.(*net.TCPConn); ok {
		_ = tc.SetNoDelay(true)
	}
	_ = client.SetReadDeadline(time.Now().Add(10 * time.Second))

	initBuf := make([]byte, handshakeLen)
	if _, err := io.ReadFull(client, initBuf); err != nil {
		return
	}
	_ = client.SetReadDeadline(time.Time{})

	ch, err := parseClientHandshake(initBuf, p.secret)
	if err != nil {
		return
	}

	// Prefer direct WebSocket tunnel to kws*.web.telegram.org.
	if ws, wsErr := p.dialTelegramWS(ch.dcID, ch.isMedia); wsErr == nil {
		defer ws.Close()
		rh, err := generateRelayHandshake(ch.protoTag, ch.dcIdx)
		if err != nil {
			return
		}
		if err := ws.WriteBinary(rh.initPacket); err != nil {
			return
		}
		bridgeClientWS(client, ws, ch, rh)
		return
	}

	// Secondary fallback: Cloudflare Worker WS relay (/apiws?dst=<dcIP>&dc=<dc>).
	if ws, wsErr := p.dialCFWorker(ch.dcID); wsErr == nil {
		defer ws.Close()
		rh, err := generateRelayHandshake(ch.protoTag, ch.dcIdx)
		if err != nil {
			return
		}
		if err := ws.WriteBinary(rh.initPacket); err != nil {
			return
		}
		bridgeClientWS(client, ws, ch, rh)
		return
	}

	// Final fallback: direct protected TCP to Telegram DC IP:443.
	dcIP := p.resolveDirectIP(ch.dcID)
	if dcIP == "" {
		return
	}
	dialer := protectedDialer(p.timeout, p.protect)
	upstream, err := dialer.DialContext(context.Background(), "tcp", net.JoinHostPort(dcIP, "443"))
	if err != nil {
		return
	}
	defer upstream.Close()
	if tc, ok := upstream.(*net.TCPConn); ok {
		_ = tc.SetNoDelay(true)
	}

	rh, err := generateRelayHandshake(ch.protoTag, ch.dcIdx)
	if err != nil {
		return
	}
	if _, err := upstream.Write(rh.initPacket); err != nil {
		return
	}
	bridgeClientTCP(client, upstream, ch, rh)
}

func (p *Proxy) dialTelegramWS(dcID int, isMedia bool) (*wsConn, error) {
	ip := p.resolveWSIP(dcID)
	if ip == "" {
		return nil, fmt.Errorf("unknown DC %d", dcID)
	}
	path := "/apiws"
	if p.testDC {
		path = "/apiws_test"
	}
	domains := wsDomains(dcID, isMedia)
	var lastErr error
	for _, domain := range domains {
		ctx, cancel := context.WithTimeout(context.Background(), p.timeout)
		ws, err := dialWS(ctx, ip, domain, path, p.timeout, p.protect)
		cancel()
		if err == nil {
			return ws, nil
		}
		lastErr = err
	}
	return nil, lastErr
}

func (p *Proxy) dialCFWorker(dcID int) (*wsConn, error) {
	if len(p.cfWorkerDomains) == 0 || p.testDC {
		return nil, errors.New("no CF worker domains configured")
	}
	fallbackDst := p.resolveDirectIP(dcID)
	if fallbackDst == "" {
		return nil, fmt.Errorf("unknown DC %d", dcID)
	}
	q := url.Values{}
	q.Set("dst", fallbackDst)
	q.Set("dc", strconv.Itoa(dcID))
	path := "/apiws?" + q.Encode()

	var lastErr error
	for _, rawDomain := range p.cfWorkerDomains {
		domain := strings.TrimSpace(rawDomain)
		domain = strings.TrimPrefix(domain, "https://")
		domain = strings.TrimPrefix(domain, "http://")
		domain = strings.TrimSuffix(domain, "/")
		if domain == "" {
			continue
		}
		ctx, cancel := context.WithTimeout(context.Background(), p.timeout)
		ws, err := dialWS(ctx, domain, domain, path, p.timeout, p.protect)
		cancel()
		if err == nil {
			return ws, nil
		}
		lastErr = err
	}
	if lastErr == nil {
		lastErr = errors.New("no valid CF worker domain")
	}
	return nil, lastErr
}

func (p *Proxy) resolveWSIP(dcID int) string {
	if p.testDC {
		return dcTestIPs[dcID]
	}
	if ip, ok := dcRedirects[dcID]; ok {
		return ip
	}
	return dcDefaultIPs[dcID]
}

func (p *Proxy) resolveDirectIP(dcID int) string {
	if p.testDC {
		return dcTestIPs[dcID]
	}
	return dcDefaultIPs[dcID]
}

func wsDomains(dcID int, isMedia bool) []string {
	if dcID == 203 {
		dcID = 2
	}
	d := strconv.Itoa(dcID)
	if !isMedia {
		return []string{"kws" + d + ".web.telegram.org"}
	}
	return []string{"kws" + d + "-1.web.telegram.org", "kws" + d + ".web.telegram.org"}
}

func bridgeClientWS(client net.Conn, ws *wsConn, ch *clientHandshake, rh *relayHandshake) {
	done := make(chan struct{}, 2)

	// client -> WS
	go func() {
		defer func() { done <- struct{}{} }()
		buf := make([]byte, 32*1024)
		for {
			n, err := client.Read(buf)
			if n > 0 {
				chunk := buf[:n]
				ch.clientDec.XORKeyStream(chunk, chunk)
				rh.relayEnc.XORKeyStream(chunk, chunk)
				if werr := ws.WriteBinary(chunk); werr != nil {
					return
				}
			}
			if err != nil {
				return
			}
		}
	}()

	// WS -> client
	go func() {
		defer func() { done <- struct{}{} }()
		for {
			msg, err := ws.ReadBinary()
			if len(msg) > 0 {
				rh.relayDec.XORKeyStream(msg, msg)
				ch.clientEnc.XORKeyStream(msg, msg)
				if _, werr := client.Write(msg); werr != nil {
					return
				}
			}
			if err != nil {
				return
			}
		}
	}()

	<-done
}

func bridgeClientTCP(client, upstream net.Conn, ch *clientHandshake, rh *relayHandshake) {
	done := make(chan struct{}, 2)

	go func() {
		defer func() { done <- struct{}{} }()
		buf := make([]byte, 32*1024)
		for {
			n, err := client.Read(buf)
			if n > 0 {
				chunk := buf[:n]
				ch.clientDec.XORKeyStream(chunk, chunk)
				rh.relayEnc.XORKeyStream(chunk, chunk)
				if _, werr := upstream.Write(chunk); werr != nil {
					return
				}
			}
			if err != nil {
				return
			}
		}
	}()

	go func() {
		defer func() { done <- struct{}{} }()
		buf := make([]byte, 32*1024)
		for {
			n, err := upstream.Read(buf)
			if n > 0 {
				chunk := buf[:n]
				rh.relayDec.XORKeyStream(chunk, chunk)
				ch.clientEnc.XORKeyStream(chunk, chunk)
				if _, werr := client.Write(chunk); werr != nil {
					return
				}
			}
			if err != nil {
				return
			}
		}
	}()

	<-done
}
