package zapret

import (
	"os/exec"
	"syscall"
)

const (
	binaryName = "winws2.exe"
	// Parallel is 1: WinDivert cannot tell the probe sockets apart by a mark.
	Parallel = 1
)

func prepare(cmd *exec.Cmd) { cmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true} }

func markSocket(int) func(string, string, syscall.RawConn) error { return nil }

// intercept needs no system rules: winws2 captures through WinDivert itself.
func intercept(int, bool) (func(), []string, error) {
	return func() {}, []string{"--wf-tcp-out=443", "--wf-udp-out=443"}, nil
}
