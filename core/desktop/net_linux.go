//go:build linux && !android

package desktop

import (
	"fmt"
	"os"
	"os/exec"
	"strings"

	"bypass-tunnel/core"
	"golang.org/x/sys/unix"
)

const (
	deviceName = "bypass0"
	mark       = 0x2442
	table      = "2442"
)

// DPIInTunnel: ciadpi sockets can be protected on Linux, so DPI works together with TUN.
const DPIInTunnel = true

type marker struct{}

func (marker) Protect(fd int) bool {
	return unix.SetsockoptInt(fd, unix.SOL_SOCKET, unix.SO_MARK, mark) == nil
}

func newProtector() (core.Protector, error) { return marker{}, nil }

func run(args string) error {
	f := strings.Fields(args)
	out, err := exec.Command(f[0], f[1:]...).CombinedOutput()
	if err != nil {
		return fmt.Errorf("%s: %v: %s", args, err, strings.TrimSpace(string(out)))
	}
	return nil
}

func deleteRules() {
	for _, fam := range []string{"-4", "-6"} {
		for _, prio := range []string{"10001", "10002"} {
			for run("ip "+fam+" rule del priority "+prio) == nil {
			}
		}
	}
}

// setupRoutes uses the wg-quick policy routing scheme: everything without our mark goes to the
// TUN table, while specific routes of the main table (LAN) still win. The routes die with the
// device, so a crash leaves only rules that point at an empty table.
func setupRoutes(dev string) (func(), error) {
	const rpPath = "/proc/sys/net/ipv4/conf/all/rp_filter"
	oldRP, _ := os.ReadFile(rpPath)
	undo := func() {
		deleteRules()
		if len(oldRP) > 0 {
			_ = os.WriteFile(rpPath, oldRP, 0o644)
		}
	}
	deleteRules() // leftovers of a crashed run

	must := []string{
		"ip addr add 10.0.0.2/32 dev " + dev,
		"ip link set " + dev + " up",
		"ip route add default dev " + dev + " table " + table,
		fmt.Sprintf("ip rule add not fwmark %d table %s priority 10002", mark, table),
		"ip rule add table main suppress_prefixlength 0 priority 10001",
	}
	for _, c := range must {
		if err := run(c); err != nil {
			undo()
			return nil, err
		}
	}
	// Strict reverse path filtering would drop replies to marked sockets.
	_ = os.WriteFile(rpPath, []byte("2"), 0o644)

	// IPv6 goes into the tunnel too, so it cannot leak around it. Skipped if IPv6 is disabled.
	for _, c := range []string{
		"ip -6 addr add fd00:2442::2/128 dev " + dev,
		"ip -6 route add default dev " + dev + " table " + table,
		fmt.Sprintf("ip -6 rule add not fwmark %d table %s priority 10002", mark, table),
		"ip -6 rule add table main suppress_prefixlength 0 priority 10001",
	} {
		_ = run(c)
	}
	// systemd-resolved, if present. Per-link settings vanish with the device.
	if _, err := exec.LookPath("resolvectl"); err == nil {
		_ = run("resolvectl dns " + dev + " 10.0.0.1")
		_ = run("resolvectl domain " + dev + " ~.")
	}
	return undo, nil
}
