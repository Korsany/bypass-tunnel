// Fair AWG-side benchmark: amneziawg-go loopback handshake, throughput (up/down), RSS.
package main

import (
	"crypto/ecdh"
	"encoding/binary"
	"encoding/hex"
	"fmt"
	"net"
	"os"
	"strconv"
	"strings"
	"time"

	"github.com/amnezia-vpn/amneziawg-go/v3/conn"
	"github.com/amnezia-vpn/amneziawg-go/v3/device"
	"github.com/amnezia-vpn/amneziawg-go/v3/tun/tuntest"
)

func ipv4(length int, src, dst [4]byte) []byte {
	p := make([]byte, length)
	p[0] = 0x45
	binary.BigEndian.PutUint16(p[2:4], uint16(length))
	p[8] = 64
	p[9] = 17
	copy(p[12:16], src[:])
	copy(p[16:20], dst[:])
	for i := 20; i < length; i++ {
		p[i] = byte(i - 20)
	}
	return p
}

func rssKB() (int, int) {
	b, err := os.ReadFile("/proc/self/status")
	if err != nil {
		return 0, 0
	}
	var rss, hwm int
	for _, line := range strings.Split(string(b), "\n") {
		if strings.HasPrefix(line, "VmRSS:") {
			f := strings.Fields(line)
			if len(f) >= 2 {
				rss, _ = strconv.Atoi(f[1])
			}
		} else if strings.HasPrefix(line, "VmHWM:") {
			f := strings.Fields(line)
			if len(f) >= 2 {
				hwm, _ = strconv.Atoi(f[1])
			}
		}
	}
	return rss, hwm
}

func freePort() int {
	pc, err := net.ListenPacket("udp4", "127.0.0.1:0")
	if err != nil {
		panic(err)
	}
	p := pc.LocalAddr().(*net.UDPAddr).Port
	_ = pc.Close()
	return p
}

func keyPair(b byte) (string, string) {
	var priv [32]byte
	for i := range priv {
		priv[i] = b
	}
	k, err := ecdh.X25519().NewPrivateKey(priv[:])
	if err != nil {
		panic(err)
	}
	return hex.EncodeToString(priv[:]), hex.EncodeToString(k.PublicKey().Bytes())
}

func bench(name string, extra string, psk bool, nPkts int, pktLen int) {
	privC, pubC := keyPair(7)
	privS, pubS := keyPair(9)
	pskHex := ""
	if psk {
		pskHex = "preshared_key=" + strings.Repeat("03", 32) + "\n"
	}
	pC, pS := freePort(), freePort()
	tC, tS := tuntest.NewChannelTUN(), tuntest.NewChannelTUN()
	dC := device.NewDevice(tC.TUN(), conn.NewDefaultBind(), device.NewLogger(device.LogLevelError, "c "))
	dS := device.NewDevice(tS.TUN(), conn.NewDefaultBind(), device.NewLogger(device.LogLevelError, "s "))
	defer dC.Close()
	defer dS.Close()

	cfgC := fmt.Sprintf("private_key=%s\nlisten_port=%d\n%spublic_key=%s\n%sendpoint=127.0.0.1:%d\nallowed_ip=10.0.0.1/32\n",
		privC, pC, extra, pubS, pskHex, pS)
	cfgS := fmt.Sprintf("private_key=%s\nlisten_port=%d\n%spublic_key=%s\n%sendpoint=127.0.0.1:%d\nallowed_ip=10.0.0.2/32\n",
		privS, pS, extra, pubC, pskHex, pC)
	if err := dC.IpcSet(cfgC); err != nil {
		panic(err)
	}
	if err := dS.IpcSet(cfgS); err != nil {
		panic(err)
	}
	if err := dC.Up(); err != nil {
		panic(err)
	}
	if err := dS.Up(); err != nil {
		panic(err)
	}

	// Handshake via first packet
	probeUp := ipv4(pktLen, [4]byte{10, 0, 0, 2}, [4]byte{10, 0, 0, 1})
	probeDn := ipv4(pktLen, [4]byte{10, 0, 0, 1}, [4]byte{10, 0, 0, 2})
	tHS := time.Now()
	tC.Outbound <- probeUp
	select {
	case <-tS.Inbound:
	case <-time.After(5 * time.Second):
		panic("handshake timeout on " + name)
	}
	hsUS := time.Since(tHS).Microseconds()
	rssHS, _ := rssKB()
	fmt.Printf("  [idle-after-hs %s] VmRSS=%d KiB\n", name, rssHS)

	// Sustained upload (cli -> srv)
	done := make(chan int, 1)
	go func() {
		got := 0
		timeout := time.After(30 * time.Second)
		for got < nPkts {
			select {
			case p := <-tS.Inbound:
				if len(p) == pktLen {
					got++
				}
			case <-timeout:
				done <- got
				return
			}
		}
		done <- got
	}()
	tUp := time.Now()
	for i := 0; i < nPkts; i++ {
		tC.Outbound <- probeUp
	}
	okUp := <-done
	dtUp := time.Since(tUp).Seconds()

	// Sustained download (srv -> cli)
	go func() {
		got := 0
		timeout := time.After(30 * time.Second)
		for got < nPkts {
			select {
			case p := <-tC.Inbound:
				if len(p) == pktLen {
					got++
				}
			case <-timeout:
				done <- got
				return
			}
		}
		done <- got
	}()
	tDn := time.Now()
	for i := 0; i < nPkts; i++ {
		tS.Outbound <- probeDn
	}
	okDn := <-done
	dtDn := time.Since(tDn).Seconds()

	rss, hwm := rssKB()
	upMiBs := (float64(okUp) * float64(pktLen) / (1024 * 1024)) / dtUp
	dnMiBs := (float64(okDn) * float64(pktLen) / (1024 * 1024)) / dtDn
	fmt.Printf("AWG=%s hs=%dus up_pkts=%d/%d dn_pkts=%d/%d len=%dB up=%.1f MiB/s (%.1f kpps) down=%.1f MiB/s (%.1f kpps) VmRSS=%d KiB VmHWM=%d KiB\n",
		name, hsUS, okUp, nPkts, okDn, nPkts, pktLen, upMiBs, float64(okUp)/dtUp/1000, dnMiBs, float64(okDn)/dtDn/1000, rss, hwm)
}

func main() {
	r0, _ := rssKB()
	fmt.Printf("IMPL=amneziawg-go-v3.1.20261221 RSS_START=%d KiB\n", r0)

	const n = 50000
	bench("plain-wg", "h1=1\nh2=2\nh3=3\nh4=4\n", false, n, 1280)
	awg2 := "jc=5\njmin=40\njmax=70\ns1=50\ns2=60\ns3=20\ns4=12\nh1=100000-100999\nh2=200000-200999\nh3=300000-300999\nh4=400000-400999\ni1=<b 0xc700000001><rc 8><rd 4>\n"
	bench("awg-2.0", awg2, true, n, 1280)
}
