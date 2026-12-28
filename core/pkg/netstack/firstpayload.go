package netstack

import (
	"encoding/binary"
	"net"
	"time"
)

// readFirstPayload returns the client's first bytes. A TLS ClientHello is collected whole:
// post-quantum hellos (~1.8 KB) span several TCP segments, and passing only the first one on
// hides the SNI from both the router and ciadpi's desync, which works on its first read.
func readFirstPayload(conn net.Conn) []byte {
	buf := make([]byte, 4096)
	_ = conn.SetReadDeadline(time.Now().Add(400 * time.Millisecond))
	defer func() { _ = conn.SetReadDeadline(time.Time{}) }()

	n, _ := conn.Read(buf)
	if n < 3 || buf[0] != 0x16 || buf[1] != 0x03 {
		return buf[:n]
	}
	_ = conn.SetReadDeadline(time.Now().Add(2 * time.Second))
	for {
		need := 5
		if n >= 5 {
			need += int(binary.BigEndian.Uint16(buf[3:5]))
		}
		if need > 5+16384 || (n >= 5 && n >= need) {
			return buf[:n]
		}
		if need > len(buf) {
			buf = append(buf, make([]byte, need-len(buf))...)
		}
		m, err := conn.Read(buf[n:])
		n += m
		if err != nil {
			return buf[:n]
		}
	}
}
