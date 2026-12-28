//go:build linux && !android

package zapret

import (
	"fmt"
	"os/exec"
	"strings"
	"syscall"

	"golang.org/x/sys/unix"
)

const (
	binaryName = "nfqws2"
	// Parallel is how many strategies are probed at once: each has its own queue and socket mark.
	Parallel  = 8
	probeMark = 0x5100
	queueBase = 2440
	injected  = "0x40000000/0x40000000" // nfqws2 marks the packets it sends itself
)

func prepare(cmd *exec.Cmd) {
	cmd.SysProcAttr = &syscall.SysProcAttr{Pdeathsig: syscall.SIGKILL}
}

func markSocket(slot int) func(string, string, syscall.RawConn) error {
	return func(_, _ string, c syscall.RawConn) error {
		var err error
		if e := c.Control(func(fd uintptr) {
			err = unix.SetsockoptInt(int(fd), unix.SOL_SOCKET, unix.SO_MARK, probeMark+slot)
		}); e != nil {
			return e
		}
		return err
	}
}

func ipt(bin, args string) error {
	out, err := exec.Command(bin, append([]string{"-w", "-t", "mangle"}, strings.Fields(args)...)...).CombinedOutput()
	if err != nil {
		return fmt.Errorf("%s %s: %s", bin, args, strings.TrimSpace(string(out)))
	}
	return nil
}

// intercept sends the first packets of HTTPS connections to a queue. For probing, only sockets
// with the slot's mark are caught. --queue-bypass keeps the network working if nfqws2 dies.
func intercept(slot int, probing bool) (func(), []string, error) {
	chain := "BT_ZAPRET" + itoa(slot)
	remove := func() {
		for _, bin := range []string{"iptables", "ip6tables"} {
			for ipt(bin, "-D OUTPUT -j "+chain) == nil {
			}
			_ = ipt(bin, "-F "+chain)
			_ = ipt(bin, "-X "+chain)
		}
	}
	remove() // leftovers of a crashed run

	queue := queueBase + slot
	match := ""
	if probing {
		match = fmt.Sprintf("-m mark --mark %d/0xffff ", probeMark+slot)
	}
	add := func(bin string) error {
		if err := ipt(bin, "-N "+chain); err != nil {
			return err
		}
		if err := ipt(bin, "-A "+chain+" -m mark --mark "+injected+" -j RETURN"); err != nil {
			return err
		}
		for _, proto := range []string{"tcp", "udp"} {
			rule := fmt.Sprintf("-A %s %s-p %s --dport 443", chain, match, proto)
			target := fmt.Sprintf(" -j NFQUEUE --queue-num %d --queue-bypass", queue)
			// Only the handshake needs the userspace round trip; without connbytes queue everything.
			if ipt(bin, rule+" -m connbytes --connbytes-dir original --connbytes-mode packets --connbytes 1:12"+target) != nil {
				if err := ipt(bin, rule+target); err != nil {
					return err
				}
			}
		}
		return ipt(bin, "-I OUTPUT -j "+chain)
	}
	if err := add("iptables"); err != nil {
		remove()
		return nil, nil, fmt.Errorf("нужны root, iptables и модуль nfnetlink_queue: %w", err)
	}
	_ = add("ip6tables") // optional: IPv6 may be disabled
	return remove, []string{"--qnum=" + itoa(queue)}, nil
}
