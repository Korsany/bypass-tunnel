//go:build !android

package desktop

import (
	"io"

	"bypass-tunnel/core"
)

// Tunnel is an opened TUN device whose routes are not installed yet.
type Tunnel struct {
	Protector core.Protector
	name      string
	dev       io.ReadWriteCloser
	undo      func()
	routed    bool
}

// Open creates the device. Call it, start the modules with Protector, then Activate.
func Open() (*Tunnel, error) {
	// The protector must be built while the default route still points at the real network.
	protector, err := newProtector()
	if err != nil {
		return nil, err
	}
	raw, dev, err := openDevice(deviceName)
	if err != nil {
		return nil, err
	}
	name, err := raw.Name()
	if err != nil {
		_ = dev.Close()
		return nil, err
	}
	return &Tunnel{Protector: protector, name: name, dev: dev}, nil
}

// Activate starts the router on the device and sends system traffic into it.
func (t *Tunnel) Activate(upstreamDNS string) error {
	if err := core.StartRouterDevice(t.dev, MTU, upstreamDNS, t.Protector); err != nil {
		return err
	}
	t.routed = true
	undo, err := setupRoutes(t.name)
	if err != nil {
		return err
	}
	t.undo = undo
	return nil
}

// Close removes routes and closes the device. Safe after a partial start.
func (t *Tunnel) Close() {
	if t.undo != nil {
		t.undo()
		t.undo = nil
	}
	if t.routed {
		core.StopRouter()
	} else {
		_ = t.dev.Close()
	}
}
