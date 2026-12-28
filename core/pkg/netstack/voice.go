package netstack

import (
	_ "embed"
	"encoding/binary"
	"net"
)

// A captured QUIC Initial for www.google.com from bol-van/zapret2 (MIT).
//
//go:embed decoy_quic.bin
var decoyQUIC []byte

const decoyRepeats = 6

// isVoiceHandshake matches the first datagram of Discord voice/screen share (IP discovery)
// and of WebRTC (STUN), which DPI recognises and drops.
func isVoiceHandshake(b []byte) bool {
	if len(b) == 74 && binary.BigEndian.Uint16(b) == 1 && binary.BigEndian.Uint16(b[2:]) == 70 {
		return true
	}
	return len(b) >= 20 && b[0]&0xC0 == 0 && binary.BigEndian.Uint32(b[4:]) == 0x2112A442
}

// decoyConn sends decoys ahead of a voice handshake, so a DPI that classifies a UDP flow by
// its first packets sees ordinary QUIC. The voice server ignores the unknown datagrams.
type decoyConn struct {
	net.Conn
	seen bool // only the flow's first datagram counts; Write has a single caller
}

func (c *decoyConn) Write(b []byte) (int, error) {
	if !c.seen {
		c.seen = true
		if isVoiceHandshake(b) {
			for range decoyRepeats {
				_, _ = c.Conn.Write(decoyQUIC)
			}
		}
	}
	return c.Conn.Write(b)
}
