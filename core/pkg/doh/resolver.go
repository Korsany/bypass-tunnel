package doh

import (
	"bytes"
	"context"
	"crypto/tls"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/netip"
	"net/url"
	"sort"
	"strings"
	"sync"
	"syscall"
	"time"
)

// ProtectFunc marks outbound sockets so they bypass Android's VpnService TUN interface.
type ProtectFunc func(fd int) bool

// DefaultEndpoints matches the proven Cloudflare/Google DoH endpoints from zapret-stable.
var DefaultEndpoints = []string{
	"https://1.1.1.1/dns-query",
	"https://1.0.0.1/dns-query",
	"https://cloudflare-dns.com/dns-query",
	"https://dns.google/dns-query",
}

var defaultBootstrapIPs = map[string]string{
	"cloudflare-dns.com": "1.1.1.1",
	"dns.google":         "8.8.8.8",
	"dns.quad9.net":      "9.9.9.9",
}

// Config configures the DoH resolver and optional local UDP/TCP stub server.
type Config struct {
	Endpoints  []string
	Fallbacks  []string
	Timeout    time.Duration
	MinTTL     time.Duration
	MaxTTL     time.Duration
	CacheSize  int
	FilterAAAA string // "auto", "on", "off"
	Protect    ProtectFunc
}

type endpoint struct {
	rawURL       string
	host         string
	port         string
	mu           sync.Mutex
	ip           string
	failures     int
	blockedUntil time.Time
	latency      time.Duration
	client       *http.Client
}

func (e *endpoint) penalty(now time.Time) float64 {
	e.mu.Lock()
	defer e.mu.Unlock()
	if now.Before(e.blockedUntil) {
		return 1e9 + e.blockedUntil.Sub(now).Seconds()
	}
	return float64(e.failures)*100.0 + e.latency.Seconds()
}

func (e *endpoint) isBlocked(now time.Time) bool {
	e.mu.Lock()
	defer e.mu.Unlock()
	return now.Before(e.blockedUntil)
}

func (e *endpoint) recordSuccess(latency time.Duration) {
	e.mu.Lock()
	e.latency = latency
	e.failures = 0
	e.blockedUntil = time.Time{}
	e.mu.Unlock()
}

func (e *endpoint) recordFailure() {
	e.mu.Lock()
	e.failures++
	shift := min(e.failures, 6)
	backoff := min(300*time.Second, 5*time.Second*time.Duration(1<<shift))
	e.blockedUntil = time.Now().Add(backoff)
	e.mu.Unlock()
}

func (e *endpoint) query(ctx context.Context, payload []byte) ([]byte, error) {
	started := time.Now()
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, e.rawURL, bytes.NewReader(payload))
	if err != nil {
		return nil, err
	}
	req.Header.Set("Content-Type", "application/dns-message")
	req.Header.Set("Accept", "application/dns-message")
	req.Header.Set("User-Agent", "bypass-tunnel-doh/1.0")

	resp, err := e.client.Do(req)
	if err != nil {
		e.recordFailure()
		return nil, err
	}
	defer resp.Body.Close()

	if resp.StatusCode != http.StatusOK {
		e.recordFailure()
		return nil, fmt.Errorf("HTTP %d from %s", resp.StatusCode, e.rawURL)
	}
	data, err := io.ReadAll(io.LimitReader(resp.Body, 64*1024))
	if err != nil {
		e.recordFailure()
		return nil, err
	}
	if len(data) < 12 {
		e.recordFailure()
		return nil, errors.New("short DoH reply")
	}
	e.recordSuccess(time.Since(started))
	return data, nil
}

// Resolver performs cached DNS-over-HTTPS queries with health ordering and backoff.
type Resolver struct {
	cfg       Config
	cache     *dnsCache
	endpoints []*endpoint
	mu        sync.Mutex
	udpConn   *net.UDPConn
	tcpLn     net.Listener
	wg        sync.WaitGroup
	running   bool
	listen    string
}

// NewResolver builds a DoH resolver using protected outbound sockets.
func NewResolver(cfg Config) (*Resolver, error) {
	if len(cfg.Endpoints) == 0 {
		cfg.Endpoints = append([]string(nil), DefaultEndpoints...)
	}
	if len(cfg.Fallbacks) == 0 {
		cfg.Fallbacks = []string{"1.1.1.1", "8.8.8.8"}
	}
	if cfg.Timeout <= 0 {
		cfg.Timeout = 4 * time.Second
	}
	if cfg.MinTTL <= 0 {
		cfg.MinTTL = 30 * time.Second
	}
	if cfg.MaxTTL <= 0 {
		cfg.MaxTTL = 600 * time.Second
	}
	if cfg.CacheSize <= 0 {
		cfg.CacheSize = 8192
	}
	if cfg.FilterAAAA == "" {
		cfg.FilterAAAA = "auto"
	}

	eps := make([]*endpoint, 0, len(cfg.Endpoints))
	for _, raw := range cfg.Endpoints {
		u, err := url.Parse(strings.TrimSpace(raw))
		if err != nil || u.Scheme != "https" || u.Hostname() == "" {
			continue
		}
		host := u.Hostname()
		port := u.Port()
		if port == "" {
			port = "443"
		}
		pinnedIP := resolvePinnedIP(host)
		ep := &endpoint{
			rawURL: u.String(),
			host:   host,
			port:   port,
			ip:     pinnedIP,
		}
		ep.client = newPinnedHTTPClient(host, port, pinnedIP, cfg.Timeout, cfg.Protect)
		eps = append(eps, ep)
	}
	if len(eps) == 0 {
		return nil, errors.New("no valid DoH HTTPS endpoints configured")
	}

	return &Resolver{
		cfg:       cfg,
		cache:     newDNSCache(cfg.CacheSize),
		endpoints: eps,
	}, nil
}

func resolvePinnedIP(host string) string {
	if addr, err := netip.ParseAddr(host); err == nil {
		return addr.String()
	}
	if ip, ok := defaultBootstrapIPs[strings.ToLower(host)]; ok {
		return ip
	}
	return ""
}

func newPinnedHTTPClient(host, port, pinnedIP string, timeout time.Duration, protect ProtectFunc) *http.Client {
	dialer := protectedDialer(timeout, protect)
	transport := &http.Transport{
		TLSClientConfig: &tls.Config{
			ServerName: host,
			MinVersion: tls.VersionTLS12,
		},
		MaxIdleConns:        16,
		MaxIdleConnsPerHost: 4,
		IdleConnTimeout:     90 * time.Second,
		ForceAttemptHTTP2:   true,
		DialContext: func(ctx context.Context, network, addr string) (net.Conn, error) {
			target := addr
			if pinnedIP != "" {
				target = net.JoinHostPort(pinnedIP, port)
			}
			return dialer.DialContext(ctx, network, target)
		},
	}
	return &http.Client{
		Transport: transport,
		Timeout:   timeout,
	}
}

func protectedDialer(timeout time.Duration, protect ProtectFunc) *net.Dialer {
	return &net.Dialer{
		Timeout:   timeout,
		KeepAlive: 30 * time.Second,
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
}

// Resolve forwards a raw DNS wire query over DoH with caching and backoff fallback.
func (r *Resolver) Resolve(ctx context.Context, query []byte) ([]byte, error) {
	if len(query) < 12 {
		return nil, errors.New("short DNS query")
	}
	q, err := parseQuestion(query)
	hasQ := err == nil
	if hasQ && q.qtype == typeAAAA && r.shouldFilterAAAA() {
		return emptyAnswer(query, q.end), nil
	}

	var key cacheKey
	if hasQ {
		key = cacheKey{name: q.name, qtype: q.qtype, qcls: q.qcls}
		if cached := r.cache.get(key); cached != nil && len(cached) >= 12 {
			copy(cached[:2], query[:2])
			return cached, nil
		}
	}

	now := time.Now()
	ordered := make([]*endpoint, len(r.endpoints))
	copy(ordered, r.endpoints)
	sort.Slice(ordered, func(i, j int) bool {
		return ordered[i].penalty(now) < ordered[j].penalty(now)
	})

	var incomplete []byte
	for _, ep := range ordered {
		if ep.isBlocked(now) {
			continue
		}
		qctx, cancel := context.WithTimeout(ctx, r.cfg.Timeout)
		resp, qerr := ep.query(qctx, query)
		cancel()
		if qerr != nil {
			continue
		}
		if resp[0] != query[0] || resp[1] != query[1] {
			continue
		}
		rc := rcode(resp)
		if rc == 2 || rc == 5 {
			continue
		}
		if hasQ && cnameOnlyMiss(resp, q.qtype) {
			if incomplete == nil {
				incomplete = resp
			}
			continue
		}
		if hasQ {
			ttl := time.Duration(minTTL(resp)) * time.Second
			if ttl == 0 {
				ttl = 60 * time.Second
			}
			ttl = max(r.cfg.MinTTL, min(r.cfg.MaxTTL, ttl))
			r.cache.put(key, resp, ttl)
		}
		return resp, nil
	}

	if incomplete != nil {
		if hasQ {
			r.cache.put(key, incomplete, r.cfg.MinTTL)
		}
		return incomplete, nil
	}

	// Plain UDP fallback when all DoH endpoints are unreachable.
	for _, server := range r.cfg.Fallbacks {
		resp, ferr := r.plainUDPQuery(ctx, server, query)
		if ferr == nil && len(resp) >= 12 && resp[0] == query[0] && resp[1] == query[1] {
			return resp, nil
		}
	}
	return nil, errors.New("all DoH and fallback upstreams failed")
}

// LookupIPv4 resolves a hostname to an IPv4 string via DoH (or returns host unchanged if already an IP).
func (r *Resolver) LookupIPv4(ctx context.Context, host string) (string, error) {
	if addr, err := netip.ParseAddr(host); err == nil {
		return addr.String(), nil
	}
	resp, err := r.Resolve(ctx, buildAQuery(host))
	if err != nil {
		return "", err
	}
	ip := extractFirstIPv4(resp)
	if ip == "" {
		return "", fmt.Errorf("no A record for %s", host)
	}
	return ip, nil
}

func (r *Resolver) plainUDPQuery(ctx context.Context, server string, query []byte) ([]byte, error) {
	dialer := protectedDialer(2*time.Second, r.cfg.Protect)
	conn, err := dialer.DialContext(ctx, "udp", net.JoinHostPort(server, "53"))
	if err != nil {
		return nil, err
	}
	defer conn.Close()
	_ = conn.SetDeadline(time.Now().Add(2 * time.Second))
	if _, err := conn.Write(query); err != nil {
		return nil, err
	}
	buf := make([]byte, 4096)
	n, err := conn.Read(buf)
	if err != nil {
		return nil, err
	}
	return buf[:n], nil
}

func (r *Resolver) shouldFilterAAAA() bool {
	switch strings.ToLower(r.cfg.FilterAAAA) {
	case "on", "true", "1", "yes":
		return true
	case "off", "false", "0", "no":
		return false
	default:
		return false
	}
}

// StartServer starts local UDP+TCP DNS stub listeners on listenAddr (e.g. "127.0.0.1:5335").
// Returns the actual bound address.
func (r *Resolver) StartServer(listenAddr string) (string, error) {
	if listenAddr == "" {
		listenAddr = "127.0.0.1:5335"
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.running {
		return r.listen, nil
	}

	udpAddr, err := net.ResolveUDPAddr("udp", listenAddr)
	if err != nil {
		return "", err
	}
	udpConn, err := net.ListenUDP("udp", udpAddr)
	if err != nil {
		return "", err
	}
	actual := udpConn.LocalAddr().String()
	tcpLn, err := net.Listen("tcp", actual)
	if err != nil {
		_ = udpConn.Close()
		return "", err
	}

	r.udpConn = udpConn
	r.tcpLn = tcpLn
	r.listen = actual
	r.running = true

	r.wg.Add(2)
	go r.serveUDP(udpConn)
	go r.serveTCP(tcpLn)
	return actual, nil
}

// Stop closes local DNS stub listeners and waits for server goroutines to finish.
func (r *Resolver) Stop() {
	r.mu.Lock()
	if !r.running {
		r.mu.Unlock()
		return
	}
	udp := r.udpConn
	tcp := r.tcpLn
	r.udpConn = nil
	r.tcpLn = nil
	r.running = false
	r.listen = ""
	r.mu.Unlock()

	if udp != nil {
		_ = udp.Close()
	}
	if tcp != nil {
		_ = tcp.Close()
	}
	r.wg.Wait()
}

// IsRunning reports whether local stub listeners are active.
func (r *Resolver) IsRunning() bool {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.running
}

func (r *Resolver) serveUDP(conn *net.UDPConn) {
	defer r.wg.Done()
	buf := make([]byte, 4096)
	for {
		n, addr, err := conn.ReadFromUDP(buf)
		if err != nil {
			return
		}
		q := make([]byte, n)
		copy(q, buf[:n])
		go func() {
			resp, rerr := r.Resolve(context.Background(), q)
			if rerr != nil || len(resp) == 0 {
				resp = servfail(q)
			}
			if len(resp) > 0 {
				_, _ = conn.WriteToUDP(resp, addr)
			}
		}()
	}
}

func (r *Resolver) serveTCP(ln net.Listener) {
	defer r.wg.Done()
	for {
		conn, err := ln.Accept()
		if err != nil {
			return
		}
		go r.handleTCP(conn)
	}
}

func (r *Resolver) handleTCP(conn net.Conn) {
	defer conn.Close()
	_ = conn.SetDeadline(time.Now().Add(10 * time.Second))
	var lenBuf [2]byte
	if _, err := io.ReadFull(conn, lenBuf[:]); err != nil {
		return
	}
	qlen := int(binary.BigEndian.Uint16(lenBuf[:]))
	if qlen == 0 || qlen > 65535 {
		return
	}
	query := make([]byte, qlen)
	if _, err := io.ReadFull(conn, query); err != nil {
		return
	}
	resp, err := r.Resolve(context.Background(), query)
	if err != nil || len(resp) == 0 {
		resp = servfail(query)
	}
	if len(resp) == 0 {
		return
	}
	binary.BigEndian.PutUint16(lenBuf[:], uint16(len(resp)))
	_, _ = conn.Write(lenBuf[:])
	_, _ = conn.Write(resp)
}
