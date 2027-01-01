// Echo peer on the reference amneziawg-go: swaps IPv4 addresses and sends back.
package main

import (
	"bufio"
	"fmt"
	"os"
	"strings"

	"github.com/amnezia-vpn/amneziawg-go/v3/conn"
	"github.com/amnezia-vpn/amneziawg-go/v3/device"
	"github.com/amnezia-vpn/amneziawg-go/v3/tun/tuntest"
)

func main() {
	t := tuntest.NewChannelTUN()
	d := device.NewDevice(t.TUN(), conn.NewDefaultBind(), device.NewLogger(device.LogLevelError, "go "))
	cfg := strings.ReplaceAll(os.Args[1], ";", "\n") + "\n"
	if err := d.IpcSet(cfg); err != nil {
		panic(err)
	}
	if err := d.Up(); err != nil {
		panic(err)
	}
	go func() {
		for p := range t.Inbound {
			src := append([]byte(nil), p[12:16]...)
			copy(p[12:16], p[16:20])
			copy(p[16:20], src)
			t.Outbound <- p
		}
	}()
	fmt.Println("ready")
	bufio.NewReader(os.Stdin).ReadString('\n')
	d.Close()
}
