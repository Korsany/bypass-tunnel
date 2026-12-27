package dpi

import "errors"

// ProtectFunc marks an outbound socket so it bypasses the tunnel.
type ProtectFunc func(fd int) bool

type protectServer struct{ path string }

func startProtectServer(string, ProtectFunc) (*protectServer, error) {
	return nil, errors.New("ciadpi socket protection is not available on Windows yet")
}

func (p *protectServer) Close() {}
