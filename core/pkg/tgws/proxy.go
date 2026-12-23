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

const (
	directWSTimeout   = 2200 * time.Millisecond
	cfWorkerTimeout   = 4000 * time.Millisecond
	directTCPTimeout  = 3000 * time.Millisecond
	happyEyeballsWait = 450 * time.Millisecond
	directCooldown    = 5 * time.Minute
	workerDNSTTL      = 5 * time.Minute
)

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

type cachedIP struct {
	ip      string
	expires time.Time
}

// Config configures the embedded local Telegram MTProto-over-WebSocket proxy.
type Config struct {
	ListenAddr      string   // e.g. "127.0.0.1:1443"
	SecretHex       string   // 16-byte hex secret; random if empty
	CFWorkerDomains []string // optional Cloudflare Worker domains (fallback via /apiws?dst=&dc=)
	TestDC          bool
	Protect         ProtectFunc
	DialTimeout     time.Duration
}

// Proxy accepts local Telegram MTProto connections and tunnels them via pre-warmed WSS
// (direct kws*.web.telegram.org raced with Cloudflare Workers, with direct TCP fallback).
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

	pool            *wsPool
	stateMu         sync.Mutex
	directBlockedTo map[dcKey]time.Time
	workerIPCache   map[string]cachedIP
}

// NewProxy constructs a new tg-ws-proxy instance.
func NewProxy(cfg Config) (*Proxy, error) {
	if cfg.ListenAddr == "" {
		cfg.ListenAddr = "127.0.0.1:1443"
	}
	if cfg.DialTimeout <= 0 {
		cfg.DialTimeout = cfWorkerTimeout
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

	workers := make([]string, 0, len(cfg.CFWorkerDomains))
	for _, raw := range cfg.CFWorkerDomains {
		d := strings.TrimSpace(raw)
		d = strings.TrimPrefix(d, "https://")
		d = strings.TrimPrefix(d, "http://")
		d = strings.TrimSuffix(d, "/")
		if d != "" {
			workers = append(workers, d)
		}
	}

	return &Proxy{
		secret:          secret,
		secretH:         hex.EncodeToString(secret),
		listen:          cfg.ListenAddr,
		cfWorkerDomains: workers,
		testDC:          cfg.TestDC,
		protect:         cfg.Protect,
		timeout:         cfg.DialTimeout,
		pool:            newWSPool(),
		directBlockedTo: make(map[dcKey]time.Time),
		workerIPCache:   make(map[string]cachedIP),
	}, nil
}

// Start binds the local TCP listener, pre-warms main Telegram DCs, and serves clients.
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

	// Pre-warm DC2 and DC4 (primary European/RU Telegram DCs) so first ping/connect is instant.
	if !p.testDC {
		p.pool.Warmup(dcKey{dcID: 2, isMedia: false}, func() (*wsConn, error) { return p.connectWS(2, false) })
		p.pool.Warmup(dcKey{dcID: 4, isMedia: false}, func() (*wsConn, error) { return p.connectWS(4, false) })
	}

	p.wg.Add(1)
	go p.acceptLoop(ln)
	return p.proxyLinkLocked(), nil
}

// Stop closes the local listener, drains pooled sockets, and waits for the accept loop to exit.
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

	p.pool.CloseAll()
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
		_ = tc.SetReadBuffer(256 * 1024)
		_ = tc.SetWriteBuffer(256 * 1024)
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

	key := dcKey{dcID: ch.dcID, isMedia: ch.isMedia}
	dialFn := func() (*wsConn, error) {
		return p.connectWS(ch.dcID, ch.isMedia)
	}

	// Grab a pre-warmed WS connection if available; otherwise connect immediately.
	ws := p.pool.Get(key, dialFn)
	if ws == nil {
		var wsErr error
		ws, wsErr = dialFn()
		if wsErr != nil {
			ws = nil
		}
	}

	if ws != nil {
		defer ws.Close()
		rh, err := generateRelayHandshake(ch.protoTag, ch.dcIdx)
		if err != nil {
			return
		}
		if err := ws.WriteBinary(rh.initPacket); err == nil {
			bridgeClientWS(client, ws, ch, rh)
			return
		}
		// Stale pooled WS failed on first write: reconnect fresh once.
		_ = ws.Close()
		if fresh, ferr := dialFn(); ferr == nil {
			defer fresh.Close()
			rh2, rerr := generateRelayHandshake(ch.protoTag, ch.dcIdx)
			if rerr == nil && fresh.WriteBinary(rh2.initPacket) == nil {
				bridgeClientWS(client, fresh, ch, rh2)
				return
			}
		}
	}

	// Final fallback: direct protected TCP to Telegram DC IP:443.
	dcIP := p.resolveDirectIP(ch.dcID)
	if dcIP == "" {
		return
	}
	dialer := protectedDialer(directTCPTimeout, p.protect)
	upstream, err := dialer.DialContext(context.Background(), "tcp", net.JoinHostPort(dcIP, "443"))
	if err != nil {
		return
	}
	defer upstream.Close()
	if tc, ok := upstream.(*net.TCPConn); ok {
		_ = tc.SetNoDelay(true)
		_ = tc.SetReadBuffer(256 * 1024)
		_ = tc.SetWriteBuffer(256 * 1024)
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

func (p *Proxy) isDirectBlocked(key dcKey) bool {
	p.stateMu.Lock()
	until, ok := p.directBlockedTo[key]
	p.stateMu.Unlock()
	return ok && time.Now().Before(until)
}

func (p *Proxy) markDirectBlocked(key dcKey) {
	p.stateMu.Lock()
	p.directBlockedTo[key] = time.Now().Add(directCooldown)
	p.stateMu.Unlock()
}

// connectWS picks the fastest working WebSocket transport (direct kws* vs CF Worker)
// using cooldown memory and Happy-Eyeballs racing so blocked direct IPs never stall for 8s.
func (p *Proxy) connectWS(dcID int, isMedia bool) (*wsConn, error) {
	key := dcKey{dcID: dcID, isMedia: isMedia}
	hasWorkers := len(p.cfWorkerDomains) > 0 && !p.testDC
	_, hasRedirect := dcRedirects[dcID]

	// When CF Workers are configured and this DC isn't in dcRedirects (or direct is in cooldown),
	// go straight to CF Worker with zero wasted wait.
	if hasWorkers && (!hasRedirect || p.isDirectBlocked(key)) {
		if ws, err := p.dialCFWorker(dcID); err == nil {
			return ws, nil
		}
		return p.dialTelegramWS(dcID, isMedia)
	}

	if !hasWorkers {
		return p.dialTelegramWS(dcID, isMedia)
	}

	// Happy-Eyeballs race: try direct kws first; if no answer in 450ms, start CF Worker in parallel.
	type raceResult struct {
		ws     *wsConn
		direct bool
		err    error
	}
	ch := make(chan raceResult, 2)
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()

	go func() {
		ws, err := p.dialTelegramWSCtx(ctx, dcID, isMedia)
		ch <- raceResult{ws: ws, direct: true, err: err}
	}()

	timer := time.NewTimer(happyEyeballsWait)
	defer timer.Stop()

	workerStarted := false
	startWorker := func() {
		if workerStarted {
			return
		}
		workerStarted = true
		go func() {
			ws, err := p.dialCFWorkerCtx(ctx, dcID)
			ch <- raceResult{ws: ws, direct: false, err: err}
		}()
	}

	var firstErr error
	pending := 1
	for pending > 0 {
		select {
		case res := <-ch:
			pending--
			if res.err == nil && res.ws != nil {
				if !res.direct {
					// Direct was slower/blocked; remember for 5 min so subsequent connects are instant.
					p.markDirectBlocked(key)
				}
				cancel()
				// Drain loser asynchronously if still running so it closes cleanly.
				if pending > 0 {
					go func() {
						if loser := <-ch; loser.ws != nil {
							_ = loser.ws.Close()
						}
					}()
				}
				return res.ws, nil
			}
			if res.direct {
				p.markDirectBlocked(key)
				if !workerStarted {
					startWorker()
					pending++
				}
			}
			firstErr = res.err
		case <-timer.C:
			if !workerStarted {
				startWorker()
				pending++
			}
		}
	}
	return nil, firstErr
}

func (p *Proxy) dialTelegramWS(dcID int, isMedia bool) (*wsConn, error) {
	return p.dialTelegramWSCtx(context.Background(), dcID, isMedia)
}

func (p *Proxy) dialTelegramWSCtx(parent context.Context, dcID int, isMedia bool) (*wsConn, error) {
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
		ctx, cancel := context.WithTimeout(parent, directWSTimeout)
		ws, err := dialWS(ctx, ip, domain, path, directWSTimeout, p.protect)
		cancel()
		if err == nil {
			return ws, nil
		}
		lastErr = err
		if parent.Err() != nil {
			break
		}
	}
	return nil, lastErr
}

func (p *Proxy) dialCFWorker(dcID int) (*wsConn, error) {
	return p.dialCFWorkerCtx(context.Background(), dcID)
}

func (p *Proxy) dialCFWorkerCtx(parent context.Context, dcID int) (*wsConn, error) {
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
	for _, domain := range p.cfWorkerDomains {
		targetHost := p.resolveWorkerHost(parent, domain)
		ctx, cancel := context.WithTimeout(parent, cfWorkerTimeout)
		ws, err := dialWS(ctx, targetHost, domain, path, cfWorkerTimeout, p.protect)
		cancel()
		if err == nil {
			return ws, nil
		}
		lastErr = err
		if parent.Err() != nil {
			break
		}
	}
	if lastErr == nil {
		lastErr = errors.New("no valid CF worker domain")
	}
	return nil, lastErr
}

func (p *Proxy) resolveWorkerHost(ctx context.Context, domain string) string {
	now := time.Now()
	p.stateMu.Lock()
	if c, ok := p.workerIPCache[domain]; ok && now.Before(c.expires) {
		p.stateMu.Unlock()
		return c.ip
	}
	p.stateMu.Unlock()

	rctx, cancel := context.WithTimeout(ctx, 1500*time.Millisecond)
	defer cancel()
	addrs, err := net.DefaultResolver.LookupIP(rctx, "ip4", domain)
	if err == nil && len(addrs) > 0 {
		ip := addrs[0].String()
		p.stateMu.Lock()
		p.workerIPCache[domain] = cachedIP{ip: ip, expires: now.Add(workerDNSTTL)}
		p.stateMu.Unlock()
		return ip
	}
	return domain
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
		buf := make([]byte, 64*1024)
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
		buf := make([]byte, 64*1024)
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
		buf := make([]byte, 64*1024)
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
