//go:build !windows

package netstack

import (
	"errors"
	"io"
	"os"

	"golang.org/x/sys/unix"
)

func openFD(fd int) (io.ReadWriteCloser, error) {
	if fd < 0 {
		return nil, errors.New("invalid tun fd")
	}
	// Non-blocking fd is handled by Go's poller, so Close() interrupts a pending Read immediately.
	_ = unix.SetNonblock(fd, true)
	return os.NewFile(uintptr(fd), "bypass-tun"), nil
}
