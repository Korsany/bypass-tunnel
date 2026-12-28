package netstack

import (
	"net"
	"testing"
	"time"
)

func TestDecoysPrecedeDiscordDiscovery(t *testing.T) {
	server, err := net.ListenPacket("udp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer server.Close()
	hello := make([]byte, 74)
	hello[1], hello[3] = 1, 70

	for _, first := range [][]byte{hello, []byte("ordinary udp")} {
		conn, err := net.Dial("udp", server.LocalAddr().String())
		if err != nil {
			t.Fatal(err)
		}
		c := &decoyConn{Conn: conn}
		_, _ = c.Write(first)
		_, _ = c.Write(first)

		var sizes []int
		buf := make([]byte, 2048)
		_ = server.SetReadDeadline(time.Now().Add(300 * time.Millisecond))
		for {
			n, _, err := server.ReadFrom(buf)
			if err != nil {
				break
			}
			sizes = append(sizes, n)
		}
		_ = conn.Close()
		want := 2
		if isVoiceHandshake(first) {
			want += decoyRepeats
		}
		if len(sizes) != want || sizes[len(sizes)-1] != len(first) {
			t.Fatalf("got %v, want %d datagrams", sizes, want)
		}
	}
}
