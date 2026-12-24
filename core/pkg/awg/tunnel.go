package awg

import (
	"context"
	"errors"
	"fmt"
	"net"
	"net/netip"
	"sync"

	"bypass-tunnel/core/pkg/config"
	"github.com/amnezia-vpn/amneziawg-go/v3/device"
	"github.com/amnezia-vpn/amneziawg-go/v3/tun"
	awgnet "github.com/amnezia-vpn/amneziawg-go/v3/tun/netstack"
	"golang.org/x/sys/unix"
)

// Tunnel manages a single active amneziawg-go userspace device attached either
// to an Android TUN fd (legacy mode) or to an in-memory gVisor netstack (router mode).
type Tunnel struct {
	mu      sync.Mutex
	dev     *device.Device
	tunDev  tun.Device
	tnet    *awgnet.Net
	profile string
}

// Start attaches amneziawg-go to tunFD (taking ownership of the fd), applies cfg, and brings the device up.
// If resolvedEndpoint is empty, cfg.Peer.Endpoint is resolved automatically before applying UAPI.
func (t *Tunnel) Start(tunFD int, cfg *config.AwgConfig, resolvedEndpoint string, protect ProtectFunc) error {
	uapi, err := cfg.ToUAPI(resolvedEndpoint)
	if err != nil {
		return fmt.Errorf("build UAPI: %w", err)
	}

	tunDev, _, err := tun.CreateUnmonitoredTUNFromFD(tunFD)
	if err != nil {
		_ = unix.Close(tunFD)
		return fmt.Errorf("attach TUN fd %d: %w", tunFD, err)
	}

	logger := device.NewLogger(device.LogLevelError, "[AWG] ")
	bind := NewProtectedBind(protect)
	dev := device.NewDevice(tunDev, bind, logger)

	if err := dev.IpcSet(uapi); err != nil {
		dev.Close()
		return fmt.Errorf("apply UAPI: %w", err)
	}
	if err := dev.Up(); err != nil {
		dev.Close()
		return fmt.Errorf("bring device up: %w", err)
	}

	t.mu.Lock()
	old := t.dev
	t.dev = dev
	t.tunDev = tunDev
	t.tnet = nil
	t.profile = cfg.Name
	t.mu.Unlock()

	if old != nil {
		old.Close()
	}
	return nil
}

// StartNetstack brings up amneziawg-go over an in-memory gVisor netstack so the unified
// router can dial individual TCP/UDP flows through the tunnel without giving AWG exclusive TUN ownership.
func (t *Tunnel) StartNetstack(cfg *config.AwgConfig, resolvedEndpoint string, protect ProtectFunc) error {
	uapi, err := cfg.ToUAPI(resolvedEndpoint)
	if err != nil {
		return fmt.Errorf("build UAPI: %w", err)
	}

	var localAddrs []netip.Addr
	for _, raw := range cfg.Interface.Address {
		if p, err := netip.ParsePrefix(raw); err == nil {
			localAddrs = append(localAddrs, p.Addr())
		} else if a, err := netip.ParseAddr(raw); err == nil {
			localAddrs = append(localAddrs, a)
		}
	}
	if len(localAddrs) == 0 {
		return errors.New("AWG config missing valid Interface.Address")
	}

	var dnsAddrs []netip.Addr
	for _, raw := range cfg.Interface.DNS {
		if a, err := netip.ParseAddr(raw); err == nil {
			dnsAddrs = append(dnsAddrs, a)
		}
	}
	if len(dnsAddrs) == 0 {
		dnsAddrs = append(dnsAddrs, netip.MustParseAddr("1.1.1.1"))
	}

	mtu := cfg.Interface.MTU
	if mtu < 576 || mtu > 9000 {
		mtu = 1280
	}

	tunDev, tnet, err := awgnet.CreateNetTUN(localAddrs, dnsAddrs, mtu)
	if err != nil {
		return fmt.Errorf("create AWG netstack: %w", err)
	}

	logger := device.NewLogger(device.LogLevelError, "[AWG] ")
	bind := NewProtectedBind(protect)
	dev := device.NewDevice(tunDev, bind, logger)

	if err := dev.IpcSet(uapi); err != nil {
		dev.Close()
		return fmt.Errorf("apply UAPI: %w", err)
	}
	if err := dev.Up(); err != nil {
		dev.Close()
		return fmt.Errorf("bring device up: %w", err)
	}

	t.mu.Lock()
	old := t.dev
	t.dev = dev
	t.tunDev = tunDev
	t.tnet = tnet
	t.profile = cfg.Name
	t.mu.Unlock()

	if old != nil {
		old.Close()
	}
	return nil
}

// DialTCP opens a TCP connection through the active AWG netstack tunnel.
func (t *Tunnel) DialTCP(ctx context.Context, addr netip.AddrPort) (net.Conn, error) {
	t.mu.Lock()
	tnet := t.tnet
	t.mu.Unlock()
	if tnet == nil {
		return nil, errors.New("AWG netstack is not running")
	}
	return tnet.DialContextTCPAddrPort(ctx, addr)
}

// DialUDP opens a UDP socket through the active AWG netstack tunnel.
func (t *Tunnel) DialUDP(raddr netip.AddrPort) (net.PacketConn, error) {
	t.mu.Lock()
	tnet := t.tnet
	t.mu.Unlock()
	if tnet == nil {
		return nil, errors.New("AWG netstack is not running")
	}
	return tnet.DialUDPAddrPort(netip.AddrPort{}, raddr)
}

// Stop tears down the active AmneziaWG device and releases the TUN fd / netstack.
func (t *Tunnel) Stop() {
	t.mu.Lock()
	dev := t.dev
	t.dev = nil
	t.tunDev = nil
	t.tnet = nil
	t.profile = ""
	t.mu.Unlock()

	if dev != nil {
		dev.Close()
	}
}

// IsRunning reports whether an AmneziaWG device is currently active.
func (t *Tunnel) IsRunning() bool {
	t.mu.Lock()
	defer t.mu.Unlock()
	return t.dev != nil
}

// HasNetstack reports whether the active AWG tunnel exposes a dialable userspace netstack.
func (t *Tunnel) HasNetstack() bool {
	t.mu.Lock()
	defer t.mu.Unlock()
	return t.tnet != nil
}

// Profile returns the name of the active AmneziaWG profile.
func (t *Tunnel) Profile() string {
	t.mu.Lock()
	defer t.mu.Unlock()
	return t.profile
}
