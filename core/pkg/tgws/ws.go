package tgws

import (
	"bufio"
	"context"
	"crypto/rand"
	"crypto/tls"
	"encoding/base64"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"net"
	"strings"
	"sync"
	"syscall"
	"time"
)

const (
	wsOpCont   byte = 0x0
	wsOpBinary byte = 0x2
	wsOpClose  byte = 0x8
	wsOpPing   byte = 0x9
	wsOpPong   byte = 0xA

	wsMaxMsgLen = 16 * 1024 * 1024
)

var tlsSessionCache = tls.NewLRUClientSessionCache(64)

type wsConn struct {
	raw     net.Conn
	br      *bufio.Reader
	writeMu sync.Mutex
	closed  bool
	frag    []byte
}

func dialWS(ctx context.Context, ip, domain, path string, timeout time.Duration, protect ProtectFunc) (*wsConn, error) {
	dialer := protectedDialer(timeout, protect)
	target := net.JoinHostPort(ip, "443")
	tcpConn, err := dialer.DialContext(ctx, "tcp", target)
	if err != nil {
		return nil, err
	}
	if tc, ok := tcpConn.(*net.TCPConn); ok {
		_ = tc.SetNoDelay(true)
		_ = tc.SetReadBuffer(256 * 1024)
		_ = tc.SetWriteBuffer(256 * 1024)
	}

	tlsConn := tls.Client(tcpConn, &tls.Config{
		ServerName:         domain,
		MinVersion:         tls.VersionTLS12,
		ClientSessionCache: tlsSessionCache,
	})
	_ = tlsConn.SetDeadline(time.Now().Add(timeout))
	if err := tlsConn.HandshakeContext(ctx); err != nil {
		_ = tlsConn.Close()
		return nil, err
	}

	var keyBytes [16]byte
	_, _ = rand.Read(keyBytes[:])
	wsKey := base64.StdEncoding.EncodeToString(keyBytes[:])

	req := fmt.Sprintf(
		"GET %s HTTP/1.1\r\nHost: %s\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: %s\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Protocol: binary\r\n\r\n",
		path, domain, wsKey,
	)
	if _, err := io.WriteString(tlsConn, req); err != nil {
		_ = tlsConn.Close()
		return nil, err
	}

	br := bufio.NewReaderSize(tlsConn, 64*1024)
	statusLine, err := br.ReadString('\n')
	if err != nil {
		_ = tlsConn.Close()
		return nil, err
	}
	parts := strings.SplitN(strings.TrimSpace(statusLine), " ", 3)
	if len(parts) < 2 || parts[1] != "101" {
		_ = tlsConn.Close()
		return nil, fmt.Errorf("unexpected WS status: %s", strings.TrimSpace(statusLine))
	}
	for {
		line, err := br.ReadString('\n')
		if err != nil {
			_ = tlsConn.Close()
			return nil, err
		}
		if line == "\r\n" || line == "\n" {
			break
		}
	}
	_ = tlsConn.SetDeadline(time.Time{})

	return &wsConn{raw: tlsConn, br: br}, nil
}

func (c *wsConn) WriteBinary(payload []byte) error {
	return c.writeFrame(wsOpBinary, payload)
}

func (c *wsConn) writeFrame(opcode byte, payload []byte) error {
	c.writeMu.Lock()
	defer c.writeMu.Unlock()
	if c.closed {
		return net.ErrClosed
	}

	var mask [4]byte
	_, _ = rand.Read(mask[:])

	n := len(payload)
	header := make([]byte, 0, 14)
	header = append(header, 0x80|opcode)
	switch {
	case n < 126:
		header = append(header, 0x80|byte(n))
	case n <= 65535:
		header = append(header, 0x80|126, byte(n>>8), byte(n))
	default:
		header = append(header, 0x80|127)
		var len8 [8]byte
		binary.BigEndian.PutUint64(len8[:], uint64(n))
		header = append(header, len8[:]...)
	}
	header = append(header, mask[:]...)

	frame := make([]byte, len(header)+n)
	copy(frame, header)
	for i := range n {
		frame[len(header)+i] = payload[i] ^ mask[i&3]
	}
	_, err := c.raw.Write(frame)
	return err
}

func (c *wsConn) ReadBinary() ([]byte, error) {
	for {
		var hdr [2]byte
		if _, err := io.ReadFull(c.br, hdr[:]); err != nil {
			return nil, err
		}
		fin := hdr[0]&0x80 != 0
		op := hdr[0] & 0x0F
		masked := hdr[1]&0x80 != 0
		plen := int64(hdr[1] & 0x7F)

		switch plen {
		case 126:
			var ext [2]byte
			if _, err := io.ReadFull(c.br, ext[:]); err != nil {
				return nil, err
			}
			plen = int64(binary.BigEndian.Uint16(ext[:]))
		case 127:
			var ext [8]byte
			if _, err := io.ReadFull(c.br, ext[:]); err != nil {
				return nil, err
			}
			plen = int64(binary.BigEndian.Uint64(ext[:]))
		}
		if plen < 0 || plen > wsMaxMsgLen {
			return nil, errors.New("WS frame exceeds maximum size")
		}

		var mask [4]byte
		if masked {
			if _, err := io.ReadFull(c.br, mask[:]); err != nil {
				return nil, err
			}
		}

		data := make([]byte, plen)
		if plen > 0 {
			if _, err := io.ReadFull(c.br, data); err != nil {
				return nil, err
			}
			if masked {
				for i := range data {
					data[i] ^= mask[i&3]
				}
			}
		}

		switch op {
		case wsOpPing:
			_ = c.writeFrame(wsOpPong, data)
		case wsOpPong:
			continue
		case wsOpClose:
			return nil, io.EOF
		case wsOpBinary, wsOpCont:
			if fin && len(c.frag) == 0 {
				return data, nil
			}
			c.frag = append(c.frag, data...)
			if len(c.frag) > wsMaxMsgLen {
				return nil, errors.New("fragmented WS message too large")
			}
			if fin {
				msg := c.frag
				c.frag = nil
				return msg, nil
			}
		default:
			continue
		}
	}
}

func (c *wsConn) Close() error {
	c.writeMu.Lock()
	if c.closed {
		c.writeMu.Unlock()
		return nil
	}
	c.closed = true
	c.writeMu.Unlock()
	_ = c.raw.SetWriteDeadline(time.Now().Add(500 * time.Millisecond))
	return c.raw.Close()
}

func protectedDialer(timeout time.Duration, protect ProtectFunc) *net.Dialer {
	return &net.Dialer{
		Timeout:   timeout,
		KeepAlive: 30 * time.Second,
		Control: func(network, _ string, c syscall.RawConn) error {
			if protect == nil {
				return nil
			}
			var protectErr error
			if err := c.Control(func(fd uintptr) {
				if !protect(int(fd)) {
					protectErr = fmt.Errorf("protect(%d) rejected for %s", fd, network)
				}
			}); err != nil {
				return err
			}
			return protectErr
		},
	}
}
