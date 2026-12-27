//go:build !windows

package awg

import "golang.org/x/sys/unix"

var (
	errAFNoSupport error = unix.EAFNOSUPPORT
	errAddrInUse   error = unix.EADDRINUSE
)

func setV6Only(fd uintptr) { _ = unix.SetsockoptInt(int(fd), unix.IPPROTO_IPV6, unix.IPV6_V6ONLY, 1) }
