package awg

import (
	"context"
	"errors"
	"fmt"
	"net"
	"net/netip"
	"strconv"
	"sync"
	"syscall"

	"github.com/amnezia-vpn/amneziawg-go/v3/conn"
	"golang.org/x/sys/unix"
)

// ProtectFunc marks an outbound socket fd to bypass Android's VpnService tunnel.
type ProtectFunc func(fd int) bool

// ProtectedBind implements conn.Bind and calls protect(fd) inside ListenConfig.Control
// before bind(), preventing any routing loop through the VPN TUN interface.
type ProtectedBind struct {
	mu      sync.Mutex
	ipv4    *net.UDPConn
	ipv6    *net.UDPConn
	protect ProtectFunc
	closed  bool
}

// NewProtectedBind creates a UDP bind whose sockets are protected via protect.
func NewProtectedBind(protect ProtectFunc) *ProtectedBind {
	return &ProtectedBind{protect: protect}
}

type udpEndpoint struct {
	dst netip.AddrPort
}

func (e *udpEndpoint) ClearSrc()           {}
func (e *udpEndpoint) SrcToString() string { return "" }
func (e *udpEndpoint) DstToString() string { return e.dst.String() }
func (e *udpEndpoint) DstToBytes() []byte {
	b, _ := e.dst.MarshalBinary()
	return b
}
func (e *udpEndpoint) DstIP() netip.Addr { return e.dst.Addr() }
func (e *udpEndpoint) SrcIP() netip.Addr { return netip.Addr{} }

func (b *ProtectedBind) listenUDP(network string, port uint16) (*net.UDPConn, uint16, error) {
	var protectErr error
	lc := net.ListenConfig{
		Control: func(netName, _ string, c syscall.RawConn) error {
			return c.Control(func(fd uintptr) {
				if netName == "udp6" {
					_ = unix.SetsockoptInt(int(fd), unix.IPPROTO_IPV6, unix.IPV6_V6ONLY, 1)
				}
				if b.protect != nil && !b.protect(int(fd)) {
					protectErr = fmt.Errorf("protect(%d) rejected for %s", fd, netName)
				}
			})
		},
	}

	addr := net.JoinHostPort("", strconv.Itoa(int(port)))
	pc, err := lc.ListenPacket(context.Background(), network, addr)
	if err != nil {
		return nil, 0, err
	}
	if protectErr != nil {
		_ = pc.Close()
		return nil, 0, protectErr
	}
	uc, ok := pc.(*net.UDPConn)
	if !ok {
		_ = pc.Close()
		return nil, 0, errors.New("unexpected non-UDP PacketConn")
	}
	actualPort := uint16(uc.LocalAddr().(*net.UDPAddr).Port)
	return uc, actualPort, nil
}

func (b *ProtectedBind) Open(uport uint16) ([]conn.ReceiveFunc, uint16, error) {
	b.mu.Lock()
	defer b.mu.Unlock()

	if b.ipv4 != nil || b.ipv6 != nil {
		return nil, 0, conn.ErrBindAlreadyOpen
	}

	var fns []conn.ReceiveFunc
	port := uport

	v4, p4, err := b.listenUDP("udp4", port)
	if err != nil && !errors.Is(err, unix.EAFNOSUPPORT) {
		return nil, 0, err
	}
	if v4 != nil {
		b.ipv4 = v4
		if port == 0 {
			port = p4
		}
		fns = append(fns, makeReceiveFunc(v4))
	}

	v6, p6, err := b.listenUDP("udp6", port)
	if err != nil && !errors.Is(err, unix.EAFNOSUPPORT) && !errors.Is(err, unix.EADDRINUSE) {
		if b.ipv4 != nil {
			_ = b.ipv4.Close()
			b.ipv4 = nil
		}
		return nil, 0, err
	}
	if v6 != nil {
		b.ipv6 = v6
		if port == 0 {
			port = p6
		}
		fns = append(fns, makeReceiveFunc(v6))
	}

	if len(fns) == 0 {
		return nil, 0, errors.New("failed to open either IPv4 or IPv6 UDP socket")
	}
	b.closed = false
	return fns, port, nil
}

func makeReceiveFunc(uc *net.UDPConn) conn.ReceiveFunc {
	return func(packets [][]byte, sizes []int, eps []conn.Endpoint) (int, error) {
		if len(packets) == 0 {
			return 0, nil
		}
		n, addrPort, err := uc.ReadFromUDPAddrPort(packets[0])
		if err != nil {
			return 0, err
		}
		sizes[0] = n
		eps[0] = &udpEndpoint{dst: netip.AddrPortFrom(addrPort.Addr().Unmap(), addrPort.Port())}
		return 1, nil
	}
}

func (b *ProtectedBind) Close() error {
	b.mu.Lock()
	defer b.mu.Unlock()

	var firstErr error
	if b.ipv4 != nil {
		if err := b.ipv4.Close(); err != nil && firstErr == nil {
			firstErr = err
		}
		b.ipv4 = nil
	}
	if b.ipv6 != nil {
		if err := b.ipv6.Close(); err != nil && firstErr == nil {
			firstErr = err
		}
		b.ipv6 = nil
	}
	b.closed = true
	return firstErr
}

func (b *ProtectedBind) SetMark(mark uint32) error {
	if mark == 0 {
		return nil
	}
	b.mu.Lock()
	defer b.mu.Unlock()

	setMark := func(uc *net.UDPConn) error {
		if uc == nil {
			return nil
		}
		raw, err := uc.SyscallConn()
		if err != nil {
			return err
		}
		var opErr error
		if err := raw.Control(func(fd uintptr) {
			opErr = unix.SetsockoptInt(int(fd), unix.SOL_SOCKET, unix.SO_MARK, int(mark))
		}); err != nil {
			return err
		}
		return opErr
	}

	if err := setMark(b.ipv4); err != nil {
		return err
	}
	return setMark(b.ipv6)
}

func (b *ProtectedBind) Send(bufs [][]byte, ep conn.Endpoint) error {
	uep, ok := ep.(*udpEndpoint)
	if !ok {
		return conn.ErrWrongEndpointType
	}

	b.mu.Lock()
	var uc *net.UDPConn
	if uep.dst.Addr().Is4() {
		uc = b.ipv4
	} else {
		uc = b.ipv6
	}
	b.mu.Unlock()

	if uc == nil {
		return net.ErrClosed
	}

	for _, buf := range bufs {
		if _, err := uc.WriteToUDPAddrPort(buf, uep.dst); err != nil {
			return err
		}
	}
	return nil
}

func (b *ProtectedBind) ParseEndpoint(s string) (conn.Endpoint, error) {
	ap, err := netip.ParseAddrPort(s)
	if err != nil {
		return nil, err
	}
	return &udpEndpoint{dst: netip.AddrPortFrom(ap.Addr().Unmap(), ap.Port())}, nil
}

func (b *ProtectedBind) BatchSize() int {
	return 1
}
