package netstack

import (
	"context"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"net"
	"net/netip"
	"time"
)

// dialSOCKS5 connects to a local SOCKS5 proxy (ciadpi) and requests a TCP tunnel to targetAddr (domain or IP).
func dialSOCKS5(ctx context.Context, proxyAddr string, host string, port uint16, ip netip.Addr) (net.Conn, error) {
	var d net.Dialer
	d.Timeout = 8 * time.Second
	conn, err := d.DialContext(ctx, "tcp", proxyAddr)
	if err != nil {
		return nil, fmt.Errorf("dial socks5 %s: %w", proxyAddr, err)
	}
	fail := func(err error) (net.Conn, error) {
		_ = conn.Close()
		return nil, err
	}

	_ = conn.SetDeadline(time.Now().Add(8 * time.Second))

	// Greeting: VER=5, NMETHODS=1, METHOD=0 (no auth)
	if _, err := conn.Write([]byte{0x05, 0x01, 0x00}); err != nil {
		return fail(err)
	}
	var greetResp [2]byte
	if _, err := io.ReadFull(conn, greetResp[:]); err != nil {
		return fail(err)
	}
	if greetResp[0] != 0x05 || greetResp[1] != 0x00 {
		return fail(errors.New("socks5 auth rejected"))
	}

	// CONNECT request: prefer numeric IP when known so ciadpi's single-threaded loop
	// doesn't stall on synchronous C getaddrinfo() and always uses our resolved DNS.
	req := make([]byte, 0, 4+1+len(host)+2)
	req = append(req, 0x05, 0x01, 0x00)
	if ip.Is4() {
		a4 := ip.As4()
		req = append(req, 0x01)
		req = append(req, a4[:]...)
	} else if ip.Is6() {
		a16 := ip.As16()
		req = append(req, 0x04)
		req = append(req, a16[:]...)
	} else if host != "" && len(host) <= 255 {
		req = append(req, 0x03, byte(len(host)))
		req = append(req, host...)
	} else {
		return fail(errors.New("socks5 missing target address"))
	}
	var portBuf [2]byte
	binary.BigEndian.PutUint16(portBuf[:], port)
	req = append(req, portBuf[:]...)

	if _, err := conn.Write(req); err != nil {
		return fail(err)
	}

	var respHdr [4]byte
	if _, err := io.ReadFull(conn, respHdr[:]); err != nil {
		return fail(err)
	}
	if respHdr[0] != 0x05 || respHdr[1] != 0x00 {
		return fail(fmt.Errorf("socks5 connect failed: code %d", respHdr[1]))
	}
	// Drain BND.ADDR + BND.PORT
	switch respHdr[3] {
	case 0x01:
		_, err = io.CopyN(io.Discard, conn, 4+2)
	case 0x04:
		_, err = io.CopyN(io.Discard, conn, 16+2)
	case 0x03:
		var lenBuf [1]byte
		if _, err = io.ReadFull(conn, lenBuf[:]); err == nil {
			_, err = io.CopyN(io.Discard, conn, int64(lenBuf[0])+2)
		}
	default:
		return fail(fmt.Errorf("socks5 unknown atyp %d", respHdr[3]))
	}
	if err != nil {
		return fail(err)
	}

	_ = conn.SetDeadline(time.Time{})
	return conn, nil
}
