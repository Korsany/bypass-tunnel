package netstack

import (
	"bytes"
	"crypto/tls"
	"net"
	"testing"
	"time"
)

// clientHello captures a real Go ClientHello (post-quantum sized).
func clientHello(t *testing.T) []byte {
	c, s := net.Pipe()
	defer c.Close()
	defer s.Close()
	go func() { _ = tls.Client(c, &tls.Config{ServerName: "www.youtube.com"}).Handshake() }()
	return readFirstPayload(s)
}

func TestSegmentedClientHelloIsReassembled(t *testing.T) {
	hello := clientHello(t)
	if len(hello) < 1300 || SniffHost(hello) != "www.youtube.com" {
		t.Fatalf("unexpected hello: %d bytes", len(hello))
	}
	c, s := net.Pipe()
	defer c.Close()
	defer s.Close()
	go func() {
		for _, part := range [][]byte{hello[:3], hello[3:100], hello[100:1200], hello[1200:]} {
			_, _ = c.Write(part)
			time.Sleep(10 * time.Millisecond)
		}
	}()
	got := readFirstPayload(s)
	if !bytes.Equal(got, hello) || SniffHost(got) != "www.youtube.com" {
		t.Fatalf("got %d of %d bytes", len(got), len(hello))
	}
}
