package netstack

import (
	"io"
	"net"
	"strings"
	"testing"
)

func TestTrafficCounting(t *testing.T) {
	e := &Engine{}
	app, peer := net.Pipe()
	defer peer.Close()
	c := countedConn{app, e.traffic.counter("a.b", "dpi")}
	go func() {
		_, _ = peer.Write([]byte("abc"))
		_, _ = io.ReadFull(peer, make([]byte, 5))
	}()
	_, _ = io.ReadFull(c, make([]byte, 3))
	_, _ = c.Write([]byte("hello"))
	if got := e.TrafficJSON(); !strings.Contains(got, `"up":3,"down":5`) {
		t.Fatal(got)
	}
}
