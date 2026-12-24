package doh

import (
	"context"
	"errors"
	"fmt"
	"net"
	"net/netip"
	"time"
)

// GeoHidePlainServers are the DNS addresses of the GeoHide WG profile.
var GeoHidePlainServers = []string{"37.221.93.141:53", "37.221.93.128:53"}

// DialUDPFunc opens a UDP socket to addr, e.g. through the AWG tunnel.
type DialUDPFunc func(addr netip.AddrPort) (net.PacketConn, error)

// PlainThenDoH asks servers with plain DNS over dial (same path as a WG profile
// with that DNS) and uses fallback only if none of them gives an address.
// note receives a short description of each result for the flow log.
func PlainThenDoH(
	dial DialUDPFunc,
	servers []string,
	fallback func(context.Context, []byte) ([]byte, error),
	note func(domain, source, result string),
) func(context.Context, []byte) ([]byte, error) {
	return func(ctx context.Context, query []byte) ([]byte, error) {
		domain, qtype := "", uint16(0)
		if q, err := parseQuestion(query); err == nil {
			domain, qtype = q.name, uint16(q.qtype)
		}
		report := func(source string, resp []byte, err error) {
			if note == nil {
				return
			}
			if err != nil {
				note(domain, source, fmt.Sprintf("type=%d error: %v", qtype, err))
				return
			}
			note(domain, source, fmt.Sprintf("type=%d rcode=%d ip=%s", qtype, rcode(resp), extractFirstIPv4(resp)))
		}

		for _, server := range servers {
			resp, err := plainExchange(dial, server, query)
			report(server, resp, err)
			// An empty AAAA/HTTPS answer is normal, an empty A answer is not.
			if err == nil && rcode(resp) == 0 && (qtype != 1 || usableIPv4(resp)) {
				return resp, nil
			}
		}
		if fallback == nil {
			return nil, errors.New("plain AI DNS failed")
		}
		resp, err := fallback(ctx, query)
		report("doh", resp, err)
		return resp, err
	}
}

func usableIPv4(resp []byte) bool {
	ip, err := netip.ParseAddr(extractFirstIPv4(resp))
	return err == nil && !ip.IsUnspecified() && !ip.IsLoopback()
}

func plainExchange(dial DialUDPFunc, server string, query []byte) ([]byte, error) {
	addr, err := netip.ParseAddrPort(server)
	if err != nil {
		return nil, err
	}
	conn, err := dial(addr)
	if err != nil {
		return nil, err
	}
	defer conn.Close()
	_ = conn.SetDeadline(time.Now().Add(1500 * time.Millisecond))
	if _, err := conn.WriteTo(query, net.UDPAddrFromAddrPort(addr)); err != nil {
		return nil, err
	}
	buf := make([]byte, 4096)
	n, _, err := conn.ReadFrom(buf)
	if err != nil {
		return nil, err
	}
	if n < 12 || buf[0] != query[0] || buf[1] != query[1] {
		return nil, errors.New("bad DNS reply")
	}
	return buf[:n], nil
}
