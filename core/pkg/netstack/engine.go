package netstack

import (
	"context"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"net"
	"net/netip"
	"strings"
	"sync"
	"syscall"
	"time"

	"bypass-tunnel/core/pkg/router"
	"gvisor.dev/gvisor/pkg/buffer"
	"gvisor.dev/gvisor/pkg/tcpip"
	"gvisor.dev/gvisor/pkg/tcpip/adapters/gonet"
	"gvisor.dev/gvisor/pkg/tcpip/header"
	"gvisor.dev/gvisor/pkg/tcpip/link/channel"
	"gvisor.dev/gvisor/pkg/tcpip/network/ipv4"
	"gvisor.dev/gvisor/pkg/tcpip/network/ipv6"
	"gvisor.dev/gvisor/pkg/tcpip/stack"
	"gvisor.dev/gvisor/pkg/tcpip/transport/icmp"
	"gvisor.dev/gvisor/pkg/tcpip/transport/tcp"
	"gvisor.dev/gvisor/pkg/tcpip/transport/udp"
	"gvisor.dev/gvisor/pkg/waiter"
)

const (
	nicID          tcpip.NICID = 1
	defaultMTU     uint32      = 1400
	tcpSendBufSize             = 256 * 1024
	tcpRecvBufSize             = 256 * 1024
)

// ProtectFunc marks an outbound OS socket fd so Android bypasses the VPN TUN interface.
type ProtectFunc func(fd int) bool

// AppResolver resolves the Android package name (or "uid:N") owning a socket 4-tuple.
type AppResolver func(proto int, srcIP string, srcPort int, dstIP string, dstPort int) string

// Config wires the unified gVisor router to live local modules.
type Config struct {
	TunFD       int
	// Device, if set, is used instead of TunFD (desktop). Read/Write carry one raw IP packet.
	Device      io.ReadWriteCloser
	MTU         int
	Protect     ProtectFunc
	AppResolver AppResolver
	Logger      *FlowLogger
	Policy      func() router.Policy
	Caps        func() router.FlowCaps
	// DialTCPAWG dials TCP through the active AWG netstack tunnel.
	DialTCPAWG func(ctx context.Context, addr netip.AddrPort) (net.Conn, error)
	// DialUDPAWG dials UDP through the active AWG netstack tunnel.
	DialUDPAWG func(raddr netip.AddrPort) (net.PacketConn, error)
	// DPIAddr returns the active ciadpi SOCKS5 address (e.g. "127.0.0.1:1080") or empty.
	DPIAddr func() string
	// ExtSOCKSAddr returns an optional user-run external SOCKS5 proxy address (e.g. Aether 127.0.0.1:1819).
	ExtSOCKSAddr func() string
	// ExtSOCKSMode controls external SOCKS5 routing: "off", "ai", or "awg".
	ExtSOCKSMode func() string
	// DoHAddr returns the active local DoH UDP stub address (e.g. "127.0.0.1:5335") or empty.
	DoHAddr func() string
	// ResolveAIDNS resolves DNS wire queries strictly for AI domains (never used for other domains).
	ResolveAIDNS func(ctx context.Context, query []byte) ([]byte, error)
	// ResolveSupercellDNS resolves DNS wire queries strictly for Supercell game domains via dns.nullsproxy.com.
	ResolveSupercellDNS func(ctx context.Context, query []byte) ([]byte, error)
	// UpstreamDNS is the fallback DNS server IP:port when DoH is disabled (default "1.1.1.1:53").
	UpstreamDNS string
}

// Engine owns the Android TUN fd and runs a gVisor TCP/UDP stack routing every flow per policy.
type Engine struct {
	cfg      Config
	tunFile  io.ReadWriteCloser
	stack    *stack.Stack
	ep       *channel.Endpoint
	dnsCache *ReverseDNSCache
	logger   *FlowLogger
	traffic  traffic

	mu      sync.Mutex
	closed  bool
	cancel  context.CancelFunc
	ctx     context.Context
	wg      sync.WaitGroup
}

// Start attaches a gVisor netstack to cfg.TunFD (taking ownership of the fd) and begins routing packets.
func Start(cfg Config) (*Engine, error) {
	if cfg.MTU < 576 || cfg.MTU > 9000 {
		cfg.MTU = int(defaultMTU)
	}
	if cfg.UpstreamDNS == "" {
		cfg.UpstreamDNS = "1.1.1.1:53"
	}
	logger := cfg.Logger
	if logger == nil {
		logger = NewFlowLogger(250)
	}

	tunFile := cfg.Device
	if tunFile == nil {
		var err error
		if tunFile, err = openFD(cfg.TunFD); err != nil {
			return nil, err
		}
	}

	s := stack.New(stack.Options{
		NetworkProtocols: []stack.NetworkProtocolFactory{
			ipv4.NewProtocol,
			ipv6.NewProtocol,
		},
		TransportProtocols: []stack.TransportProtocolFactory{
			tcp.NewProtocol,
			udp.NewProtocol,
			icmp.NewProtocol4,
			icmp.NewProtocol6,
		},
	})

	ep := channel.New(512, uint32(cfg.MTU), "")
	if err := s.CreateNIC(nicID, ep); err != nil {
		_ = tunFile.Close()
		s.Close()
		return nil, fmt.Errorf("create gvisor NIC: %s", err)
	}

	// Promiscuous + spoofing lets gVisor accept packets destined to any IP (transparent proxy).
	if err := s.SetPromiscuousMode(nicID, true); err != nil {
		_ = tunFile.Close()
		s.Close()
		return nil, fmt.Errorf("set promiscuous: %s", err)
	}
	if err := s.SetSpoofing(nicID, true); err != nil {
		_ = tunFile.Close()
		s.Close()
		return nil, fmt.Errorf("set spoofing: %s", err)
	}

	// Add default routes inside gVisor so all outbound replies flow back to the TUN channel.
	s.SetRouteTable([]tcpip.Route{
		{Destination: header.IPv4EmptySubnet, NIC: nicID},
		{Destination: header.IPv6EmptySubnet, NIC: nicID},
	})

	// Reasonable TCP buffer sizing & SACK for mobile throughput.
	sack := tcpip.TCPSACKEnabled(true)
	_ = s.SetTransportProtocolOption(tcp.ProtocolNumber, &sack)
	s.SetTransportProtocolOption(tcp.ProtocolNumber, &tcpip.TCPReceiveBufferSizeRangeOption{
		Min:     4 * 1024,
		Default: tcpRecvBufSize,
		Max:     4 * 1024 * 1024,
	})
	s.SetTransportProtocolOption(tcp.ProtocolNumber, &tcpip.TCPSendBufferSizeRangeOption{
		Min:     4 * 1024,
		Default: tcpSendBufSize,
		Max:     4 * 1024 * 1024,
	})

	ctx, cancel := context.WithCancel(context.Background())
	e := &Engine{
		cfg:      cfg,
		tunFile:  tunFile,
		stack:    s,
		ep:       ep,
		dnsCache: NewReverseDNSCache(),
		logger:   logger,
		ctx:      ctx,
		cancel:   cancel,
	}

	// Register TCP & UDP forwarders.
	tcpFwd := tcp.NewForwarder(s, 0, 256, e.handleTCP)
	s.SetTransportProtocolHandler(tcp.ProtocolNumber, tcpFwd.HandlePacket)

	udpFwd := udp.NewForwarder(s, e.handleUDP)
	s.SetTransportProtocolHandler(udp.ProtocolNumber, udpFwd.HandlePacket)

	e.wg.Add(2)
	go e.tunToStack()
	go e.stackToTun()

	return e, nil
}

// Stop closes the TUN fd, cancels active flows, and tears down gVisor without blocking indefinitely.
func (e *Engine) Stop() {
	e.mu.Lock()
	if e.closed {
		e.mu.Unlock()
		return
	}
	e.closed = true
	e.mu.Unlock()

	e.cancel()
	e.ep.Close()
	_ = e.tunFile.Close()
	e.stack.Close()

	done := make(chan struct{})
	go func() {
		e.wg.Wait()
		close(done)
	}()
	select {
	case <-done:
	case <-time.After(1500 * time.Millisecond):
	}
}

// RouteDialTCP opens a TCP connection using the exact same policy & routing path as app traffic.
func (e *Engine) RouteDialTCP(ctx context.Context, domain string, addr string) (net.Conn, string, error) {
	host, portStr, err := net.SplitHostPort(addr)
	if err != nil {
		return nil, "", err
	}
	var port uint16
	if p, err := net.LookupPort("tcp", portStr); err == nil {
		port = uint16(p)
	}
	ip, hasIP := netip.Addr{}, false
	if parsed, err := netip.ParseAddr(host); err == nil {
		ip = parsed.Unmap()
		hasIP = true
	}
	if domain == "" && !hasIP {
		domain = host
	}

	pol := e.cfg.Policy()
	caps := e.cfg.Caps()
	caps.AIDNSFailed = e.dnsCache.IsAIFailed(domain)
	caps.SupercellDNSFailed = e.dnsCache.IsSupercellFailed(domain)
	dec := pol.DecideFlow(domain, ip.String(), port, "tcp", "", caps)

	if dec.Action == router.ActionBlock {
		e.logger.Add("probe", "probe", domain, addr, "block", dec.Reason)
		return nil, "block", errors.New("blocked by policy")
	}

	actualRoute := string(dec.Action)
	actualReason := dec.Reason
	var conn net.Conn
	var dialErr error

	switch dec.Action {
	case router.ActionDPI:
		dpiAddr := ""
		if e.cfg.DPIAddr != nil {
			dpiAddr = e.cfg.DPIAddr()
		}
		if dpiAddr != "" {
			conn, dialErr = dialSOCKS5(ctx, dpiAddr, domain, port, ip)
		} else {
			dialErr = errors.New("ciadpi addr empty")
		}
		if dialErr != nil && caps.AWGEnabled && e.cfg.DialTCPAWG != nil {
			actualRoute = "awg"
			actualReason = dec.Reason + "-dpi-fail->awg"
			if hasIP {
				conn, dialErr = e.cfg.DialTCPAWG(ctx, netip.AddrPortFrom(ip, port))
			} else {
				conn, dialErr = e.protectedDialTCP(ctx, addr)
			}
		}
	case router.ActionAWG:
		if hasIP && e.cfg.DialTCPAWG != nil {
			conn, dialErr = e.cfg.DialTCPAWG(ctx, netip.AddrPortFrom(ip, port))
		} else if e.cfg.DialTCPAWG != nil && domain != "" {
			// Resolve via protected direct UDP or DoH only for numeric dial into AWG.
			if ips, rErr := net.DefaultResolver.LookupNetIP(ctx, "ip4", domain); rErr == nil && len(ips) > 0 {
				conn, dialErr = e.cfg.DialTCPAWG(ctx, netip.AddrPortFrom(ips[0], port))
			} else {
				dialErr = errors.New("probe resolve failed")
			}
		} else {
			dialErr = errors.New("AWG dialer unavailable")
		}
	default:
		actualRoute = "direct"
		conn, dialErr = e.protectedDialTCP(ctx, addr)
	}

	if dialErr != nil {
		e.logger.Add("probe", "probe", domain, addr, actualRoute, actualReason+":err")
		return nil, actualRoute, dialErr
	}
	e.logger.Add("probe", "probe", domain, addr, actualRoute, actualReason)
	return conn, actualRoute, nil
}

// Logger returns the engine's FlowLogger.
func (e *Engine) Logger() *FlowLogger {
	return e.logger
}

func (e *Engine) tunToStack() {
	defer e.wg.Done()
	buf := make([]byte, e.cfg.MTU+64)
	errBackoff := 5 * time.Millisecond
	const maxBackoff = 100 * time.Millisecond
	for {
		n, err := e.tunFile.Read(buf)
		if err != nil {
			if e.isClosed() {
				return
			}
			time.Sleep(errBackoff)
			if errBackoff < maxBackoff {
				errBackoff *= 2
				if errBackoff > maxBackoff {
					errBackoff = maxBackoff
				}
			}
			continue
		}
		errBackoff = 5 * time.Millisecond
		if n < 20 {
			continue
		}
		version := buf[0] >> 4
		var proto tcpip.NetworkProtocolNumber
		switch version {
		case 4:
			proto = ipv4.ProtocolNumber
		case 6:
			proto = ipv6.ProtocolNumber
		default:
			continue
		}
		view := buffer.NewViewSize(n)
		copy(view.AsSlice(), buf[:n])
		pkt := stack.NewPacketBuffer(stack.PacketBufferOptions{
			Payload: buffer.MakeWithView(view),
		})
		e.ep.InjectInbound(proto, pkt)
		pkt.DecRef()
	}
}

func (e *Engine) stackToTun() {
	defer e.wg.Done()
	for {
		pkt := e.ep.ReadContext(e.ctx)
		if pkt == nil {
			return
		}
		view := pkt.ToView()
		_, _ = e.tunFile.Write(view.AsSlice())
		view.Release()
		pkt.DecRef()
	}
}

func (e *Engine) isClosed() bool {
	e.mu.Lock()
	defer e.mu.Unlock()
	return e.closed
}

func (e *Engine) resolveApp(proto int, srcAddr tcpip.Address, srcPort uint16, dstAddr tcpip.Address, dstPort uint16) string {
	if e.cfg.AppResolver == nil {
		return ""
	}
	return e.cfg.AppResolver(proto, srcAddr.String(), int(srcPort), dstAddr.String(), int(dstPort))
}

func (e *Engine) protectedDialTCP(ctx context.Context, addr string) (net.Conn, error) {
	d := net.Dialer{
		Timeout: 10 * time.Second,
		Control: func(network, address string, c syscall.RawConn) error {
			if e.cfg.Protect == nil {
				return nil
			}
			var protectErr error
			if err := c.Control(func(fd uintptr) {
				if !e.cfg.Protect(int(fd)) {
					protectErr = errors.New("VpnService.protect failed")
				}
			}); err != nil {
				return err
			}
			return protectErr
		},
	}
	return d.DialContext(ctx, "tcp", addr)
}

func (e *Engine) protectedDialUDP(raddr string) (net.Conn, error) {
	d := net.Dialer{
		Timeout: 5 * time.Second,
		Control: func(network, address string, c syscall.RawConn) error {
			if e.cfg.Protect == nil {
				return nil
			}
			var protectErr error
			if err := c.Control(func(fd uintptr) {
				if !e.cfg.Protect(int(fd)) {
					protectErr = errors.New("VpnService.protect failed")
				}
			}); err != nil {
				return err
			}
			return protectErr
		},
	}
	return d.DialContext(e.ctx, "udp", raddr)
}

func (e *Engine) handleTCP(r *tcp.ForwarderRequest) {
	id := r.ID()
	if id.LocalPort == 853 && id.LocalAddress.String() == "10.0.0.1" {
		r.Complete(true)
		return
	}
	var wq waiter.Queue
	ep, err := r.CreateEndpoint(&wq)
	if err != nil {
		r.Complete(true)
		return
	}
	r.Complete(false)

	clientConn := gonet.NewTCPConn(&wq, ep)
	go e.serveTCP(clientConn, id)
}

func (e *Engine) serveTCP(clientConn net.Conn, id stack.TransportEndpointID) {
	defer clientConn.Close()

	dstIP, ok := netip.AddrFromSlice(id.LocalAddress.AsSlice())
	if !ok {
		return
	}
	dstIP = dstIP.Unmap()
	dstPort := id.LocalPort
	dstAddrPort := netip.AddrPortFrom(dstIP, dstPort)
	dstStr := dstAddrPort.String()

	// Peek the initial payload for TLS SNI / HTTP Host.
	firstPayload := readFirstPayload(clientConn)

	domain := SniffHost(firstPayload)
	if domain == "" {
		domain = e.dnsCache.Lookup(dstIP)
	}
	app := e.resolveApp(syscall.IPPROTO_TCP, id.RemoteAddress, id.RemotePort, id.LocalAddress, id.LocalPort)

	pol := e.cfg.Policy()
	caps := e.cfg.Caps()
	caps.AIDNSFailed = e.dnsCache.IsAIFailed(domain)
	caps.SupercellDNSFailed = e.dnsCache.IsSupercellFailed(domain)
	dec := pol.DecideFlow(domain, dstIP.String(), dstPort, "tcp", app, caps)

	if dec.Action == router.ActionBlock {
		e.logger.Add("tcp", app, domain, dstStr, "block", dec.Reason)
		return
	}

	dialCtx, cancel := context.WithTimeout(e.ctx, 12*time.Second)
	defer cancel()

	var upstream net.Conn
	var dialErr error
	actualRoute := string(dec.Action)
	actualReason := dec.Reason

	extAddr, extMode := "", "off"
	if e.cfg.ExtSOCKSAddr != nil {
		extAddr = strings.TrimSpace(e.cfg.ExtSOCKSAddr())
	}
	if e.cfg.ExtSOCKSMode != nil {
		extMode = strings.TrimSpace(e.cfg.ExtSOCKSMode())
	}
	useExt := extAddr != "" && ((extMode == "ai" && strings.HasPrefix(dec.Reason, "ai")) ||
		(extMode == "awg" && dec.Action == router.ActionAWG))
	extNote := ""
	if useExt {
		upstream, dialErr = dialSOCKS5(dialCtx, extAddr, domain, dstPort, dstIP)
		if dialErr == nil {
			actualRoute = "ext-socks"
			actualReason = dec.Reason + "->ext"
		} else {
			extNote = "-ext-fail(" + shortErr(dialErr) + ")"
			dialErr = nil
		}
	}

	if upstream == nil {
		switch dec.Action {
		case router.ActionDPI:
			dpiAddr := ""
			if e.cfg.DPIAddr != nil {
				dpiAddr = e.cfg.DPIAddr()
			}
			if dpiAddr != "" {
				upstream, dialErr = dialSOCKS5(dialCtx, dpiAddr, domain, dstPort, dstIP)
			} else {
				dialErr = errors.New("ciadpi addr empty")
			}
			if dialErr != nil && caps.AWGEnabled && e.cfg.DialTCPAWG != nil {
				actualRoute = "awg"
				actualReason = dec.Reason + "-dpi-fail(" + shortErr(dialErr) + ")->awg"
				upstream, dialErr = e.cfg.DialTCPAWG(dialCtx, dstAddrPort)
			}
		case router.ActionAWG:
			if e.cfg.DialTCPAWG != nil {
				upstream, dialErr = e.cfg.DialTCPAWG(dialCtx, dstAddrPort)
			} else {
				dialErr = errors.New("AWG dialer unavailable")
			}
		default:
			// direct (also used for AI list and blacklist)
			actualRoute = "direct"
			upstream, dialErr = e.protectedDialTCP(dialCtx, dstStr)
		}
		actualReason += extNote
	}

	if dialErr != nil {
		e.logger.Add("tcp", app, domain, dstStr, actualRoute, actualReason+":"+shortErr(dialErr))
		return
	}
	defer upstream.Close()

	e.logger.Add("tcp", app, domain, dstStr, actualRoute, actualReason)

	if len(firstPayload) > 0 {
		if _, err := upstream.Write(firstPayload); err != nil {
			return
		}
	}

	count := e.traffic.counter(app, actualRoute)
	count.up.Add(int64(len(firstPayload))) // read before the flow was routed
	e.relayLogged(countedConn{clientConn, count}, upstream, app, domain, dstStr, actualRoute)
}

func (e *Engine) handleUDP(r *udp.ForwarderRequest) {
	id := r.ID()
	var wq waiter.Queue
	ep, err := r.CreateEndpoint(&wq)
	if err != nil {
		return
	}
	clientConn := gonet.NewUDPConn(e.stack, &wq, ep)
	if id.LocalPort == 53 {
		go e.serveDNS(clientConn, id)
		return
	}
	go e.serveUDP(clientConn, id)
}

func (e *Engine) serveDNS(clientConn *gonet.UDPConn, id stack.TransportEndpointID) {
	defer clientConn.Close()

	buf := make([]byte, 4096)
	_ = clientConn.SetReadDeadline(time.Now().Add(4 * time.Second))
	n, err := clientConn.Read(buf)
	if err != nil || n < 12 {
		return
	}
	query := buf[:n]
	domain := ParseDNSQueryDomain(query)
	app := e.resolveApp(syscall.IPPROTO_UDP, id.RemoteAddress, id.RemotePort, id.LocalAddress, id.LocalPort)

	// Serve repeated bursts (e.g. s.youtube.com) directly from short-lived response cache.
	if cached := e.dnsCache.GetDNSResponse(query); cached != nil {
		_ = clientConn.SetWriteDeadline(time.Now().Add(2 * time.Second))
		_, _ = clientConn.Write(cached)
		return
	}

	pol := e.cfg.Policy()
	caps := e.cfg.Caps()
	isAI := pol.IsAIDomain(domain)

	// AI domains use dedicated smart DNS ONLY; never assign it to other domains
	// and never silently substitute normal DNS on failure.
	if isAI && e.cfg.ResolveAIDNS != nil {
		ctx, cancel := context.WithTimeout(e.ctx, 6*time.Second)
		resp, err := e.cfg.ResolveAIDNS(ctx, query)
		cancel()
		if err != nil {
			e.dnsCache.MarkAIFailed(domain, 60*time.Second)
			e.logger.Add("dns", app, domain, "ai-dns", "ai-doh", "ai-dns-fail:"+shortErr(err))
			return
		}
		e.dnsCache.ClearAIFailed(domain)
		e.dnsCache.RecordDNSResponse(resp)
		e.dnsCache.PutDNSResponse(query, resp, 5*time.Minute)
		e.logger.Add("dns", app, domain, "ai-dns", "ai-doh", "ai")
		_ = clientConn.SetWriteDeadline(time.Now().Add(2 * time.Second))
		_, _ = clientConn.Write(resp)
		return
	}

	// Supercell game domains use dns.nullsproxy.com (HTTP/2 DoH) so traffic can go direct
	// without double-tunneling through AWG. On failure, mark failed and fall through to
	// normal DNS so DecideFlow can fall back to AWG.
	if pol.IsSupercellDomain(domain) && e.cfg.ResolveSupercellDNS != nil {
		ctx, cancel := context.WithTimeout(e.ctx, 6*time.Second)
		resp, err := e.cfg.ResolveSupercellDNS(ctx, query)
		cancel()
		if err != nil {
			e.dnsCache.MarkSupercellFailed(domain, 60*time.Second)
			e.logger.Add("dns", app, domain, "nullsproxy", "supercell-doh", "supercell-dns-fail:"+shortErr(err))
		} else {
			e.dnsCache.ClearSupercellFailed(domain)
			e.dnsCache.RecordDNSResponse(resp)
			e.dnsCache.PutDNSResponse(query, resp, 5*time.Minute)
			e.logger.Add("dns", app, domain, "nullsproxy", "supercell-doh", "supercell")
			_ = clientConn.SetWriteDeadline(time.Now().Add(2 * time.Second))
			_, _ = clientConn.Write(resp)
			return
		}
	}

	// Non-AI DNS: route through AWG first (per user requirement), else local DoH, else direct protected UDP.
	upstreamAddr := e.cfg.UpstreamDNS
	var resp []byte
	route := "dns-direct"
	reason := "normal"

	if caps.AWGEnabled && e.cfg.DialUDPAWG != nil {
		route = "awg-dns"
		resp, err = e.exchangeDNSViaAWG(query, upstreamAddr)
	} else if caps.DoHEnabled && e.cfg.DoHAddr != nil {
		if addr := e.cfg.DoHAddr(); addr != "" {
			upstreamAddr = addr
			route = "doh"
		}
		resp, err = e.exchangeDNS(query, upstreamAddr, route == "doh")
	} else {
		resp, err = e.exchangeDNS(query, upstreamAddr, false)
	}

	if err != nil {
		e.logger.Add("dns", app, domain, upstreamAddr, route, reason+":"+shortErr(err))
		return
	}

	e.dnsCache.RecordDNSResponse(resp)
	e.dnsCache.PutDNSResponse(query, resp, 5*time.Minute)
	e.logger.Add("dns", app, domain, upstreamAddr, route, reason)

	_ = clientConn.SetWriteDeadline(time.Now().Add(2 * time.Second))
	_, _ = clientConn.Write(resp)
}

func (e *Engine) exchangeDNSViaAWG(query []byte, addr string) ([]byte, error) {
	ap, err := netip.ParseAddrPort(addr)
	if err != nil {
		ap = netip.MustParseAddrPort("1.1.1.1:53")
	}
	pc, err := e.cfg.DialUDPAWG(ap)
	if err != nil {
		return nil, err
	}
	defer pc.Close()

	_ = pc.SetDeadline(time.Now().Add(4 * time.Second))
	raddr := net.UDPAddrFromAddrPort(ap)
	if _, err := pc.WriteTo(query, raddr); err != nil {
		return nil, err
	}
	resp := make([]byte, 4096)
	n, _, err := pc.ReadFrom(resp)
	if err != nil {
		return nil, err
	}
	return resp[:n], nil
}

func shortErr(err error) string {
	if err == nil {
		return "ok"
	}
	s := err.Error()
	switch {
	case errors.Is(err, context.DeadlineExceeded) || containsAny(s, "timeout", "deadline"):
		return "timeout"
	case containsAny(s, "connection refused", "refused"):
		return "refused"
	case containsAny(s, "reset by peer", "reset"):
		return "reset"
	case containsAny(s, "network is unreachable", "unreachable"):
		return "unreach"
	case containsAny(s, "EOF"):
		return "eof"
	default:
		if len(s) > 20 {
			return s[:20]
		}
		return s
	}
}

func containsAny(s string, subs ...string) bool {
	for _, sub := range subs {
		if len(s) >= len(sub) {
			for i := 0; i+len(sub) <= len(s); i++ {
				if s[i:i+len(sub)] == sub {
					return true
				}
			}
		}
	}
	return false
}

func (e *Engine) exchangeDNS(query []byte, addr string, isLocalLoopback bool) ([]byte, error) {
	var conn net.Conn
	var err error
	if isLocalLoopback {
		conn, err = net.DialTimeout("udp", addr, 3*time.Second)
	} else {
		conn, err = e.protectedDialUDP(addr)
	}
	if err != nil {
		return nil, err
	}
	defer conn.Close()

	_ = conn.SetDeadline(time.Now().Add(4 * time.Second))
	if _, err := conn.Write(query); err != nil {
		return nil, err
	}
	resp := make([]byte, 4096)
	n, err := conn.Read(resp)
	if err != nil {
		return nil, err
	}
	return resp[:n], nil
}

func (e *Engine) serveUDP(clientConn *gonet.UDPConn, id stack.TransportEndpointID) {
	defer clientConn.Close()

	dstIP, ok := netip.AddrFromSlice(id.LocalAddress.AsSlice())
	if !ok {
		return
	}
	dstIP = dstIP.Unmap()
	dstPort := id.LocalPort
	dstAddrPort := netip.AddrPortFrom(dstIP, dstPort)
	dstStr := dstAddrPort.String()

	domain := e.dnsCache.Lookup(dstIP)
	app := e.resolveApp(syscall.IPPROTO_UDP, id.RemoteAddress, id.RemotePort, id.LocalAddress, id.LocalPort)

	pol := e.cfg.Policy()
	caps := e.cfg.Caps()
	caps.AIDNSFailed = e.dnsCache.IsAIFailed(domain)
	caps.SupercellDNSFailed = e.dnsCache.IsSupercellFailed(domain)
	dec := pol.DecideFlow(domain, dstIP.String(), dstPort, "udp", app, caps)

	if dec.Action == router.ActionBlock {
		e.logger.Add("udp", app, domain, dstStr, "block", dec.Reason)
		return
	}

	if dec.Action == router.ActionAWG && e.cfg.DialUDPAWG != nil {
		pc, err := e.cfg.DialUDPAWG(dstAddrPort)
		if err != nil {
			e.logger.Add("udp", app, domain, dstStr, "awg", dec.Reason+":err")
			return
		}
		defer pc.Close()
		e.logger.Add("udp", app, domain, dstStr, "awg", dec.Reason)
		relayUDP(countedConn{clientConn, e.traffic.counter(app, "awg")}, pc, net.UDPAddrFromAddrPort(dstAddrPort))
		return
	}

	// Direct protected UDP
	upstream, err := e.protectedDialUDP(dstStr)
	if err != nil {
		e.logger.Add("udp", app, domain, dstStr, "direct", dec.Reason+":err")
		return
	}
	defer upstream.Close()
	e.logger.Add("udp", app, domain, dstStr, "direct", dec.Reason)
	if caps.DPIEnabled {
		upstream = &decoyConn{Conn: upstream}
	}
	relayDatagrams(countedConn{clientConn, e.traffic.counter(app, "direct")}, upstream)
}

const udpIdleTimeout = 60 * time.Second

// relayDatagrams relays connected UDP sockets until both directions are idle.
// The caller closes both conns, which unblocks the remaining goroutine.
func relayDatagrams(a, b net.Conn) {
	done := make(chan struct{}, 2)
	touch := func() {
		d := time.Now().Add(udpIdleTimeout)
		_ = a.SetReadDeadline(d)
		_ = b.SetReadDeadline(d)
	}
	touch()
	pipe := func(dst, src net.Conn) {
		defer func() { done <- struct{}{} }()
		buf := make([]byte, 32*1024)
		for {
			n, err := src.Read(buf)
			if err != nil {
				return
			}
			touch()
			if _, err := dst.Write(buf[:n]); err != nil {
				return
			}
		}
	}
	go pipe(a, b)
	go pipe(b, a)
	<-done
}

func relayUDP(client net.Conn, upstream net.PacketConn, remoteAddr net.Addr) {
	done := make(chan struct{}, 2)
	go func() {
		defer func() { done <- struct{}{} }()
		buf := make([]byte, 2048)
		for {
			_ = client.SetReadDeadline(time.Now().Add(45 * time.Second))
			n, err := client.Read(buf)
			if err != nil {
				return
			}
			if _, err := upstream.WriteTo(buf[:n], remoteAddr); err != nil {
				return
			}
		}
	}()
	go func() {
		defer func() { done <- struct{}{} }()
		buf := make([]byte, 2048)
		for {
			_ = upstream.SetReadDeadline(time.Now().Add(45 * time.Second))
			n, _, err := upstream.ReadFrom(buf)
			if err != nil {
				return
			}
			if _, err := client.Write(buf[:n]); err != nil {
				return
			}
		}
	}()
	<-done
}

// relayLogged relays a TCP flow and, for DPI flows with the log on, records how it ended:
// "↑1k ↓0 5.0s" means the request left but the server's answer never arrived.
func (e *Engine) relayLogged(client, upstream net.Conn, app, domain, dst, route string) {
	begin := time.Now()
	up, down, err := relayBidirectional(client, upstream)
	if route != string(router.ActionDPI) || !e.logger.IsEnabled() {
		return
	}
	// The first ClientHello was written before the relay started and is not counted in up.
	result := fmt.Sprintf("↑%s ↓%s %.1fs", size(up), size(down), time.Since(begin).Seconds())
	if err != nil {
		result += " " + shortErr(err)
	}
	e.logger.Add("end", app, domain, dst, route, result)
}

func size(n int64) string {
	if n < 1024 {
		return fmt.Sprintf("%dB", n)
	}
	return fmt.Sprintf("%dK", n/1024)
}

// relayBidirectional returns the bytes sent each way and the server side's read error.
func relayBidirectional(a, b net.Conn) (up, down int64, serverErr error) {
	var wg sync.WaitGroup
	wg.Add(2)
	copyOne := func(dst, src net.Conn, n *int64, errOut *error) {
		defer wg.Done()
		var err error
		*n, err = io.Copy(dst, src)
		if errOut != nil {
			*errOut = err
		}
		if cw, ok := dst.(interface{ CloseWrite() error }); ok {
			_ = cw.CloseWrite()
		}
	}
	go copyOne(a, b, &down, &serverErr)
	go copyOne(b, a, &up, nil)
	wg.Wait()
	return up, down, serverErr
}

// Unused helper guard for binary import stability.
var _ = binary.BigEndian
