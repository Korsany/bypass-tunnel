package desktop

import (
	"fmt"
	"math/bits"
	"os/exec"
	"strings"
	"syscall"

	"bypass-tunnel/core"
	"golang.org/x/sys/windows"
)

const (
	deviceName = "BypassTunnel"
	unicastIF  = 31 // IP_UNICAST_IF and IPV6_UNICAST_IF
)

// DPIInTunnel is false: ciadpi has no protect hook on Windows and would loop into the TUN.
const DPIInTunnel = false

// pinned binds sockets to the physical interface that had the default route before the TUN.
type pinned struct{ index uint32 }

func (p pinned) Protect(fd int) bool {
	h := windows.Handle(fd)
	// IPv4 wants the index in network byte order, IPv6 in host order (Windows is little-endian).
	v4 := windows.SetsockoptInt(h, windows.IPPROTO_IP, unicastIF, int(bits.ReverseBytes32(p.index)))
	v6 := windows.SetsockoptInt(h, windows.IPPROTO_IPV6, unicastIF, int(p.index))
	return v4 == nil || v6 == nil
}

func newProtector() (core.Protector, error) {
	var index uint32
	if err := windows.GetBestInterfaceEx(&windows.SockaddrInet4{Addr: [4]byte{1, 1, 1, 1}}, &index); err != nil {
		return nil, fmt.Errorf("find default interface: %w", err)
	}
	return pinned{index}, nil
}

// BypassMark returns 0 on Windows where routing bypass uses IP_UNICAST_IF.
func BypassMark() int { return 0 }

func netsh(args ...string) error {
	cmd := exec.Command("netsh", append([]string{"interface"}, args...)...)
	cmd.SysProcAttr = &syscall.SysProcAttr{
		HideWindow:    true,
		CreationFlags: 0x08000000, // CREATE_NO_WINDOW
	}
	out, err := cmd.CombinedOutput()
	if err != nil {
		return fmt.Errorf("netsh %s: %v: %s", strings.Join(args, " "), err, strings.TrimSpace(string(out)))
	}
	return nil
}

// setupRoutes adds two half-default routes; they disappear together with the adapter.
func setupRoutes(dev string) (func(), error) {
	name := "name=" + dev
	if err := netsh("ipv4", "set", "address", name, "static", "10.0.0.2", "255.255.255.255"); err != nil {
		return nil, err
	}
	if err := netsh("ipv4", "set", "dnsservers", name, "static", "10.0.0.1", "primary", "validate=no"); err != nil {
		return nil, err
	}
	for _, prefix := range []string{"0.0.0.0/1", "128.0.0.0/1"} {
		if err := netsh("ipv4", "add", "route", prefix, dev, "metric=1", "store=active"); err != nil {
			return nil, err
		}
	}
	_ = netsh("ipv6", "add", "address", dev, "fd00:2442::2", "store=active")
	for _, prefix := range []string{"::/1", "8000::/1"} {
		_ = netsh("ipv6", "add", "route", prefix, dev, "metric=1", "store=active")
	}
	return func() {}, nil
}
