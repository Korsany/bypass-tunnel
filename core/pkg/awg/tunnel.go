package awg

import (
	"fmt"
	"sync"

	"bypass-tunnel/core/pkg/config"
	"github.com/amnezia-vpn/amneziawg-go/v3/device"
	"github.com/amnezia-vpn/amneziawg-go/v3/tun"
	"golang.org/x/sys/unix"
)

// Tunnel manages a single active amneziawg-go userspace device attached to an Android TUN fd.
type Tunnel struct {
	mu      sync.Mutex
	dev     *device.Device
	tunDev  tun.Device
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
	t.profile = cfg.Name
	t.mu.Unlock()

	if old != nil {
		old.Close()
	}
	return nil
}

// Stop tears down the active AmneziaWG device and releases the TUN fd.
func (t *Tunnel) Stop() {
	t.mu.Lock()
	dev := t.dev
	t.dev = nil
	t.tunDev = nil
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

// Profile returns the name of the active AmneziaWG profile.
func (t *Tunnel) Profile() string {
	t.mu.Lock()
	defer t.mu.Unlock()
	return t.profile
}
