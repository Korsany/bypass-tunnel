// Fair benchmark comparing Go gVisor (same options as pkg/netstack) against core-rs/smoltcp-proto.
// Identical buffer sizes (256 KiB TCP, 16 KiB concurrency), identical deterministic
// xorshift64 drop model, real wall-clock RTT delay, both upload and download.
package main

import (
	"context"
	"flag"
	"fmt"
	"io"
	"net"
	"os"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"gvisor.dev/gvisor/pkg/buffer"
	"gvisor.dev/gvisor/pkg/tcpip"
	"gvisor.dev/gvisor/pkg/tcpip/adapters/gonet"
	"gvisor.dev/gvisor/pkg/tcpip/header"
	"gvisor.dev/gvisor/pkg/tcpip/link/channel"
	"gvisor.dev/gvisor/pkg/tcpip/network/ipv4"
	"gvisor.dev/gvisor/pkg/tcpip/network/ipv6"
	"gvisor.dev/gvisor/pkg/tcpip/stack"
	"gvisor.dev/gvisor/pkg/tcpip/transport/tcp"
	"gvisor.dev/gvisor/pkg/tcpip/transport/udp"
	"gvisor.dev/gvisor/pkg/waiter"
)

const (
	nicID   tcpip.NICID = 1
	tcpBuf              = 256 * 1024
	rngSeed uint64      = 0xDEAD_BEEF_CAFE_BABE
)

type rng struct{ s uint64 }

func (r *rng) next() uint64 {
	x := r.s
	x ^= x << 13
	x ^= x >> 7
	x ^= x << 17
	r.s = x
	return x
}

func (r *rng) shouldDrop(lossBPS uint64) bool {
	return lossBPS > 0 && (r.next()%10000) < lossBPS
}

type queuedPkt struct {
	at    time.Time
	proto tcpip.NetworkProtocolNumber
	data  []byte
}

type wireStats struct {
	sent    atomic.Uint64
	dropped atomic.Uint64
	maxPkt  atomic.Int64
}

func runWire(ctx context.Context, src *channel.Endpoint, dst *channel.Endpoint, delay time.Duration, lossBPS uint64, seed uint64, stats *wireStats, onPkt func(proto tcpip.NetworkProtocolNumber, data []byte)) {
	r := &rng{s: seed}
	if delay == 0 && lossBPS == 0 {
		for {
			pkt := src.ReadContext(ctx)
			if pkt == nil {
				return
			}
			v := pkt.ToView()
			raw := v.AsSlice()
			cp := make([]byte, len(raw))
			copy(cp, raw)
			proto := pkt.NetworkProtocolNumber
			v.Release()
			pkt.DecRef()

			stats.sent.Add(1)
			updateMax(&stats.maxPkt, int64(len(cp)))
			if onPkt != nil {
				onPkt(proto, cp)
			}
			pb := stack.NewPacketBuffer(stack.PacketBufferOptions{
				Payload: buffer.MakeWithData(cp),
			})
			dst.InjectInbound(proto, pb)
			pb.DecRef()
		}
	}

	ch := make(chan queuedPkt, 2048)
	var wg sync.WaitGroup
	wg.Add(1)
	go func() {
		defer wg.Done()
		var timer *time.Timer
		defer func() {
			if timer != nil {
				timer.Stop()
			}
		}()
		for {
			select {
			case <-ctx.Done():
				return
			case qp := <-ch:
				wait := time.Until(qp.at)
				if wait > 0 {
					if timer == nil {
						timer = time.NewTimer(wait)
					} else {
						if !timer.Stop() {
							select {
							case <-timer.C:
							default:
							}
						}
						timer.Reset(wait)
					}
					select {
					case <-ctx.Done():
						return
					case <-timer.C:
					}
				}
				if onPkt != nil {
					onPkt(qp.proto, qp.data)
				}
				pb := stack.NewPacketBuffer(stack.PacketBufferOptions{
					Payload: buffer.MakeWithData(qp.data),
				})
				dst.InjectInbound(qp.proto, pb)
				pb.DecRef()
			}
		}
	}()

	for {
		pkt := src.ReadContext(ctx)
		if pkt == nil {
			wg.Wait()
			return
		}
		v := pkt.ToView()
		raw := v.AsSlice()
		cp := make([]byte, len(raw))
		copy(cp, raw)
		proto := pkt.NetworkProtocolNumber
		v.Release()
		pkt.DecRef()

		stats.sent.Add(1)
		updateMax(&stats.maxPkt, int64(len(cp)))
		if r.shouldDrop(lossBPS) {
			stats.dropped.Add(1)
			continue
		}
		qp := queuedPkt{at: time.Now().Add(delay), proto: proto, data: cp}
		select {
		case ch <- qp:
		case <-ctx.Done():
			wg.Wait()
			return
		}
	}
}

func updateMax(a *atomic.Int64, v int64) {
	for {
		cur := a.Load()
		if v <= cur || a.CompareAndSwap(cur, v) {
			return
		}
	}
}

func makeStack(mtu uint32, bufSize int, cc string, anyIP bool) (*stack.Stack, *channel.Endpoint) {
	s := stack.New(stack.Options{
		NetworkProtocols: []stack.NetworkProtocolFactory{
			ipv4.NewProtocol,
			ipv6.NewProtocol,
		},
		TransportProtocols: []stack.TransportProtocolFactory{
			tcp.NewProtocol,
			udp.NewProtocol,
		},
	})
	ep := channel.New(512, mtu, "")
	if err := s.CreateNIC(nicID, ep); err != nil {
		panic(err)
	}
	if anyIP {
		if err := s.SetPromiscuousMode(nicID, true); err != nil {
			panic(err)
		}
		if err := s.SetSpoofing(nicID, true); err != nil {
			panic(err)
		}
	} else {
		_ = s.AddProtocolAddress(nicID, tcpip.ProtocolAddress{
			Protocol: ipv4.ProtocolNumber,
			AddressWithPrefix: tcpip.AddressWithPrefix{
				Address:   tcpip.AddrFrom4([4]byte{10, 0, 0, 2}),
				PrefixLen: 24,
			},
		}, stack.AddressProperties{})
		_ = s.AddProtocolAddress(nicID, tcpip.ProtocolAddress{
			Protocol: ipv6.ProtocolNumber,
			AddressWithPrefix: tcpip.AddressWithPrefix{
				Address:   tcpip.AddrFrom16([16]byte{0xfd, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2}),
				PrefixLen: 64,
			},
		}, stack.AddressProperties{})
	}
	s.SetRouteTable([]tcpip.Route{
		{Destination: header.IPv4EmptySubnet, NIC: nicID},
		{Destination: header.IPv6EmptySubnet, NIC: nicID},
	})
	sack := tcpip.TCPSACKEnabled(true)
	_ = s.SetTransportProtocolOption(tcp.ProtocolNumber, &sack)
	ccOpt := tcpip.CongestionControlOption(cc)
	if err := s.SetTransportProtocolOption(tcp.ProtocolNumber, &ccOpt); err != nil {
		panic(err)
	}
	_ = s.SetTransportProtocolOption(tcp.ProtocolNumber, &tcpip.TCPReceiveBufferSizeRangeOption{
		Min: bufSize, Default: bufSize, Max: bufSize,
	})
	_ = s.SetTransportProtocolOption(tcp.ProtocolNumber, &tcpip.TCPSendBufferSizeRangeOption{
		Min: bufSize, Default: bufSize, Max: bufSize,
	})
	return s, ep
}

func rssKB() (int, int) {
	b, err := os.ReadFile("/proc/self/status")
	if err != nil {
		return 0, 0
	}
	var rss, hwm int
	for _, line := range strings.Split(string(b), "\n") {
		if strings.HasPrefix(line, "VmRSS:") {
			fields := strings.Fields(line)
			if len(fields) >= 2 {
				rss, _ = strconv.Atoi(fields[1])
			}
		} else if strings.HasPrefix(line, "VmHWM:") {
			fields := strings.Fields(line)
			if len(fields) >= 2 {
				hwm, _ = strconv.Atoi(fields[1])
			}
		}
	}
	return rss, hwm
}

func benchTCP(mtu uint32, total int, rttMS int, lossBPS uint64, dir string, cc string) {
	ctx, cancel := context.WithTimeout(context.Background(), 60*time.Second)
	defer cancel()

	cStack, cEP := makeStack(mtu, tcpBuf, cc, false)
	pStack, pEP := makeStack(mtu, tcpBuf, cc, true)
	defer func() {
		cancel()
		cStack.Close()
		pStack.Close()
	}()

	payload := make([]byte, 32*1024)
	for i := range payload {
		payload[i] = 0xAB
	}

	var recvd atomic.Int64
	done := make(chan struct{})
	var once sync.Once
	finish := func() { once.Do(func() { close(done) }) }

	fwd := tcp.NewForwarder(pStack, 0, 64, func(r *tcp.ForwarderRequest) {
		var wq waiter.Queue
		ep, err := r.CreateEndpoint(&wq)
		if err != nil {
			r.Complete(true)
			return
		}
		r.Complete(false)
		ep.SocketOptions().SetDelayOption(false)
		conn := gonet.NewTCPConn(&wq, ep)
		go func() {
			defer conn.Close()
			if dir == "up" {
				buf := make([]byte, 32*1024)
				for {
					n, err := conn.Read(buf)
					if n > 0 {
						if recvd.Add(int64(n)) >= int64(total) {
							finish()
						}
					}
					if err != nil {
						return
					}
				}
			} else {
				left := total
				for left > 0 {
					chunk := len(payload)
					if left < chunk {
						chunk = left
					}
					n, err := conn.Write(payload[:chunk])
					left -= n
					if err != nil {
						return
					}
				}
			}
		}()
	})
	pStack.SetTransportProtocolHandler(tcp.ProtocolNumber, fwd.HandlePacket)

	oneWay := time.Duration(rttMS) * time.Millisecond / 2
	var c2pStats, p2cStats wireStats
	var wg sync.WaitGroup
	wg.Add(2)
	go func() {
		defer wg.Done()
		runWire(ctx, cEP, pEP, oneWay, lossBPS, rngSeed, &c2pStats, nil)
	}()
	go func() {
		defer wg.Done()
		runWire(ctx, pEP, cEP, oneWay, lossBPS, rngSeed^0x5555_5555_AAAA_AAAA, &p2cStats, nil)
	}()

	t0 := time.Now()
	dst := tcpip.FullAddress{NIC: nicID, Addr: tcpip.AddrFrom4([4]byte{1, 1, 1, 1}), Port: 443}
	conn, err := gonet.DialContextTCP(ctx, cStack, dst, ipv4.ProtocolNumber)
	if err != nil {
		fmt.Printf("ERROR dial rtt=%dms loss=%.1f%% dir=%s: %v\n", rttMS, float64(lossBPS)/100, dir, err)
		cancel()
		wg.Wait()
		return
	}

	if dir == "up" {
		left := total
		for left > 0 {
			chunk := len(payload)
			if left < chunk {
				chunk = left
			}
			n, err := conn.Write(payload[:chunk])
			left -= n
			if err != nil {
				fmt.Printf("ERROR write: %v\n", err)
				break
			}
		}
		select {
		case <-done:
		case <-ctx.Done():
			fmt.Printf("TIMEOUT rtt=%dms loss=%.1f%% dir=up recvd=%d/%d\n", rttMS, float64(lossBPS)/100, recvd.Load(), total)
		}
	} else {
		buf := make([]byte, 32*1024)
		for int(recvd.Load()) < total {
			n, err := conn.Read(buf)
			if n > 0 {
				recvd.Add(int64(n))
			}
			if err != nil {
				if err != io.EOF {
					fmt.Printf("ERROR read: %v\n", err)
				}
				break
			}
		}
	}
	elapsed := time.Since(t0).Seconds()
	_ = conn.Close()
	cancel()
	cEP.Close()
	pEP.Close()
	wg.Wait()

	got := recvd.Load()
	mibs := (float64(got) / (1024 * 1024)) / elapsed
	maxPkt := c2pStats.maxPkt.Load()
	if p := p2cStats.maxPkt.Load(); p > maxPkt {
		maxPkt = p
	}
	fmt.Printf("TCP mtu=%d rtt=%dms loss=%.1f%% dir=%s size=%dMiB: %.2f MiB/s (%.2fs) max_pkt=%d c2p=%d/%d p2c=%d/%d\n",
		mtu, rttMS, float64(lossBPS)/100, dir, total/(1024*1024), mibs, elapsed, maxPkt,
		c2pStats.dropped.Load(), c2pStats.sent.Load(), p2cStats.dropped.Load(), p2cStats.sent.Load())
}

func benchConcurrency(cc string) {
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()

	const flowBuf = 16 * 1024
	cStack, cEP := makeStack(1280, flowBuf, cc, false)
	pStack, pEP := makeStack(1280, flowBuf, cc, true)
	defer func() {
		cancel()
		cStack.Close()
		pStack.Close()
	}()

	var dnsHits atomic.Int64
	tcpFwd := tcp.NewForwarder(pStack, 0, 512, func(r *tcp.ForwarderRequest) {
		var wq waiter.Queue
		ep, err := r.CreateEndpoint(&wq)
		if err != nil {
			r.Complete(true)
			return
		}
		r.Complete(false)
		conn := gonet.NewTCPConn(&wq, ep)
		go func() {
			defer conn.Close()
			buf := make([]byte, 256)
			for {
				n, err := conn.Read(buf)
				if n > 0 {
					_, _ = conn.Write(buf[:n])
				}
				if err != nil {
					return
				}
			}
		}()
	})
	pStack.SetTransportProtocolHandler(tcp.ProtocolNumber, tcpFwd.HandlePacket)

	udpFwd := udp.NewForwarder(pStack, func(r *udp.ForwarderRequest) {
		if r.ID().LocalPort == 53 {
			dnsHits.Add(1)
		}
		var wq waiter.Queue
		ep, err := r.CreateEndpoint(&wq)
		if err != nil {
			return
		}
		conn := gonet.NewUDPConn(pStack, &wq, ep)
		go func() {
			defer conn.Close()
			buf := make([]byte, 1500)
			n, err := conn.Read(buf)
			if err == nil && n > 0 {
				_, _ = conn.Write(buf[:n])
			}
		}()
	})
	pStack.SetTransportProtocolHandler(udp.ProtocolNumber, udpFwd.HandlePacket)

	var c2pStats, p2cStats wireStats
	var wireWG sync.WaitGroup
	wireWG.Add(2)
	go func() {
		defer wireWG.Done()
		runWire(ctx, cEP, pEP, 0, 0, rngSeed, &c2pStats, nil)
	}()
	go func() {
		defer wireWG.Done()
		runWire(ctx, pEP, cEP, 0, 0, rngSeed^1, &p2cStats, nil)
	}()

	var okTCP, okUDP atomic.Int64
	var wg sync.WaitGroup
	var holdMu sync.Mutex
	var openConns []net.Conn

	for i := 0; i < 256; i++ {
		wg.Add(1)
		go func(i int) {
			defer wg.Done()
			var dst tcpip.FullAddress
			var netProto tcpip.NetworkProtocolNumber
			if i%2 == 0 {
				netProto = ipv4.ProtocolNumber
				dst = tcpip.FullAddress{NIC: nicID, Addr: tcpip.AddrFrom4([4]byte{198, 51, 100, byte(i%250 + 1)}), Port: 443}
			} else {
				netProto = ipv6.ProtocolNumber
				dst = tcpip.FullAddress{NIC: nicID, Addr: tcpip.AddrFrom16([16]byte{0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, byte((i + 1) >> 8), byte(i + 1)}), Port: 443}
			}
			conn, err := gonet.DialContextTCP(ctx, cStack, dst, netProto)
			if err != nil {
				return
			}
			if _, err := conn.Write([]byte("ping")); err != nil {
				_ = conn.Close()
				return
			}
			var buf [4]byte
			if _, err := io.ReadFull(conn, buf[:]); err != nil {
				_ = conn.Close()
				return
			}
			okTCP.Add(1)
			holdMu.Lock()
			openConns = append(openConns, conn)
			holdMu.Unlock()
		}(i)
	}

	for i := 0; i < 100; i++ {
		wg.Add(1)
		go func(i int) {
			defer wg.Done()
			port := uint16(443)
			if i < 20 {
				port = 53
			}
			dst := tcpip.FullAddress{NIC: nicID, Addr: tcpip.AddrFrom4([4]byte{8, 8, 8, byte(i%200 + 1)}), Port: port}
			conn, err := gonet.DialUDP(cStack, nil, &dst, ipv4.ProtocolNumber)
			if err != nil {
				return
			}
			defer conn.Close()
			_ = conn.SetDeadline(time.Now().Add(5 * time.Second))
			if _, err := conn.Write([]byte("hello-udp")); err != nil {
				return
			}
			var buf [64]byte
			if n, err := conn.Read(buf[:]); err == nil && n > 0 {
				okUDP.Add(1)
			}
		}(i)
	}

	wg.Wait()
	rss, hwm := rssKB()
	for _, c := range openConns {
		_ = c.Close()
	}
	maxPkt := c2pStats.maxPkt.Load()
	if p := p2cStats.maxPkt.Load(); p > maxPkt {
		maxPkt = p
	}
	fmt.Printf("CONCURRENCY: tcp=%d/256 udp=%d/100 dns_hits=%d max_pkt=%d VmRSS=%d KiB VmHWM=%d KiB\n",
		okTCP.Load(), okUDP.Load(), dnsHits.Load(), maxPkt, rss, hwm)
	cancel()
	cEP.Close()
	pEP.Close()
	wireWG.Wait()
}

func main() {
	cc := flag.String("cc", "reno", "gVisor TCP congestion control (reno|cubic)")
	skipConc := flag.Bool("skip-conc", false, "skip concurrency test")
	flag.Parse()

	r0, _ := rssKB()
	fmt.Printf("STACK=gvisor CC=%s BUF=256KiB RSS_START=%d KiB\n", *cc, r0)

	if !*skipConc {
		benchConcurrency(*cc)
	}

	scenarios := []struct {
		rtt     int
		lossBPS uint64
		mtu     uint32
		total   int
	}{
		{0, 0, 1280, 16 * 1024 * 1024},
		{0, 0, 1400, 16 * 1024 * 1024},
		{50, 0, 1280, 2 * 1024 * 1024},
		{50, 100, 1280, 2 * 1024 * 1024},
		{50, 300, 1280, 2 * 1024 * 1024},
		{150, 100, 1280, 2 * 1024 * 1024},
		{150, 300, 1280, 2 * 1024 * 1024},
		{150, 300, 1400, 2 * 1024 * 1024},
	}

	for _, sc := range scenarios {
		for _, dir := range []string{"up", "down"} {
			benchTCP(sc.mtu, sc.total, sc.rtt, sc.lossBPS, dir, *cc)
		}
	}
	rss, hwm := rssKB()
	fmt.Printf("RSS_END=%d KiB VmHWM=%d KiB\n", rss, hwm)
}
