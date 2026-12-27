//go:build !windows

package dpi

import (
	"net"
	"os"
	"path/filepath"
	"sync"
	"syscall"
)

// ProtectFunc marks an outbound socket fd so it bypasses Android's VpnService tunnel.
type ProtectFunc func(fd int) bool

type protectServer struct {
	path    string
	ln      *net.UnixListener
	protect ProtectFunc
	wg      sync.WaitGroup
}

func startProtectServer(socketDir string, protect ProtectFunc) (*protectServer, error) {
	if socketDir == "" {
		socketDir = os.TempDir()
	}
	path := filepath.Join(socketDir, "ciadpi_protect.sock")
	_ = os.Remove(path)

	ln, err := net.ListenUnix("unix", &net.UnixAddr{Name: path, Net: "unix"})
	if err != nil {
		return nil, err
	}

	ps := &protectServer{
		path:    path,
		ln:      ln,
		protect: protect,
	}
	ps.wg.Add(1)
	go ps.serve()
	return ps, nil
}

func (p *protectServer) serve() {
	defer p.wg.Done()
	for {
		conn, err := p.ln.AcceptUnix()
		if err != nil {
			return
		}
		p.handleConn(conn)
	}
}

func (p *protectServer) handleConn(conn *net.UnixConn) {
	defer conn.Close()

	var buf [16]byte
	oob := make([]byte, syscall.CmsgSpace(4))
	_, oobn, _, _, err := conn.ReadMsgUnix(buf[:], oob)
	if err != nil || oobn == 0 {
		return
	}

	cmsgs, err := syscall.ParseSocketControlMessage(oob[:oobn])
	if err != nil {
		return
	}
	ack := []byte{'1'}
	for _, cm := range cmsgs {
		fds, err := syscall.ParseUnixRights(&cm)
		if err != nil {
			continue
		}
		for _, fd := range fds {
			if p.protect != nil && !p.protect(fd) {
				ack = []byte{'0'}
			}
			_ = syscall.Close(fd)
		}
	}
	_, _ = conn.Write(ack)
}

func (p *protectServer) Close() {
	if p == nil {
		return
	}
	_ = p.ln.Close()
	p.wg.Wait()
	_ = os.Remove(p.path)
}
