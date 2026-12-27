package awg

import "golang.org/x/sys/windows"

var (
	errAFNoSupport error = windows.WSAEAFNOSUPPORT
	errAddrInUse   error = windows.WSAEADDRINUSE
)

func setV6Only(fd uintptr) {
	_ = windows.SetsockoptInt(windows.Handle(fd), windows.IPPROTO_IPV6, windows.IPV6_V6ONLY, 1)
}
