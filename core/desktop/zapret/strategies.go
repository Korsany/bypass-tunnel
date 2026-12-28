//go:build !android

package zapret

import "strings"

// Strategy is a chain of --lua-desync calls applied to the TLS ClientHello.
type Strategy struct {
	ID     string   `json:"id"`
	Desync []string `json:"desync"`
}

// Catalog builds candidates from building blocks, cheapest and least intrusive first:
// ties in the picker are resolved by this order.
func Catalog() []Strategy {
	var out []Strategy
	add := func(d ...string) { out = append(out, Strategy{ID: strings.Join(d, " + "), Desync: d}) }

	// 1. Segmentation only: no fake packets that a router could mangle.
	for _, pos := range []string{"1", "midsld", "1,midsld", "sniext+1,midsld", "1,midsld,-10"} {
		add("multisplit:pos=" + pos)
		add("multidisorder:pos=" + pos)
	}
	add("multisplit:pos=1:seqovl=1")
	add("multidisorder:pos=midsld:seqovl=midsld-1")

	// 2. A decoy ClientHello that the server rejects, alone and with segmentation.
	const decoy = "fake:blob=fake_default_tls:tls_mod=rnd,dupsid,sni=www.google.com:"
	foolings := []string{"tcp_md5", "tcp_ts=-1000", "tcp_seq=-10000", "badsum", "ip_ttl=4:ip6_ttl=4",
		"ip_ttl=3:ip6_ttl=3", "ip_ttl=6:ip6_ttl=6", "tcp_ack=-66000"}
	for _, f := range foolings {
		add(decoy + f)
	}
	for _, f := range foolings {
		add(decoy+f, "multisplit:pos=1,midsld")
		add(decoy+f, "multidisorder:pos=1,midsld")
	}
	// 3. Fakes interleaved with the segments themselves.
	for _, f := range foolings[:5] {
		add("fakedsplit:pos=midsld:" + f)
		add("hostfakesplit:host=www.google.com:" + f)
	}
	return out
}
