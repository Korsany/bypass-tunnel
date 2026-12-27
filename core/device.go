//go:build !android

package core

import (
	"io"

	"bypass-tunnel/core/pkg/netstack"
)

// StartRouterDevice is StartRouter for desktop TUN devices (one raw IP packet per Read/Write).
// The router owns dev and closes it on stop; on error the caller still owns it.
func StartRouterDevice(dev io.ReadWriteCloser, mtu int, upstreamDNS string, protector Protector) error {
	return startRouter(netstack.Config{Device: dev, MTU: mtu, UpstreamDNS: upstreamDNS}, protector, nil)
}
