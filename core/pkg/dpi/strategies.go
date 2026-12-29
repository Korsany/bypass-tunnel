package dpi

import "strings"

// candidateStrategyTemplates is a curated unprivileged subset inspired by
// romanvht/ByeByeDPI's proxytest_strategies.list (omits root-only -S/-Y).
// "{sni}" is replaced with the user's chosen fake SNI (e.g. www.gosuslugi.ru).
var candidateStrategyTemplates = []string{
	// 1. Fast fakes with user-selected SNI across common RU TSPU TTLs
	"-s1 -f-1 -n {sni} -Qr -t4 -a1",
	"-f-1 -n {sni} -Qr -r6 -t4 -a1",
	"-f-1 -n {sni} -Qr -r6 -t3 -a1",
	"-f-1 -n {sni} -Qr -r6 -t5 -a1",
	"-f-1 -n {sni} -Qr -r6 -t6 -a1",
	"-f-1 -n {sni} -Qr -r6 -t2 -a1",
	"-f-1 -n {sni} -Qr -r6 -t7 -a1",
	"-s1 -f-1 -n {sni} -Qr -t8 -a1",
	"-s1+s -f-1 -n {sni} -Qr -r1+s -t4 -a1",
	"-f-1 -n {sni} -Qr -m2 -t4 -a1",
	"-d1 -s1+s -r1+s -f-1 -n {sni} -Qr -t8 -a1",
	"-f-1 -n {sni} -Qr -d1 -a1",
	"-f-1 -n {sni} -Qr -r1+s -a1",
	"-f-1 -n {sni} -Qr -t5 -a1",
	"-f64+se -n {sni} -t5 -a1",
	// 2. OOB / DisOOB (no fake TTL dependency)
	"-o1 -r-5+se -a1",
	"-o1 -r1+s -a1",
	"-o1 -r1+s -s1+s -d3+s -a1",
	"-o1+s -d3+s -a1",
	"-q1 -r1+s -a1",
	"-q1 -r25+s -a1",
	// 3. Pure split / disorder / TLS record split
	"-d1 -d3:5:3+s -r1+s -a1",
	"-d1 -d3+s -s6+s -s9+s -s12+s -s15+s -s20+s -r1+s -a1",
	"-d1 -s1+s -s3+s -s6+s -s9+s -s12+s -s15+s -s20+s -s30+s -a1",
	"-d1 -s3+s -a1",
	"-s4+s -r9+s -a1",
	"-d1+s -r6 -a1",
	"-r1+s -d1 -a1",
	// 4. Adaptive multi-family chain (-W1.2:1 switches on silent TSPU drops)
	"-T3 -W1.2:1 -o1 -r-5+se -A torst,ssl_err -s1 -f-1 -n {sni} -Qr -t4 -A torst,ssl_err -f-1 -n {sni} -Qr -r6 -t6 -A torst,ssl_err -d1 -d3+s -s6+s -s9+s -s12+s -s15+s -s20+s -r1+s",
	"-T2 -W1.2:1 -o1 -A torst,ssl_err -q1 -A torst,ssl_err -f-1 -n {sni} -Qr -r1+s -t4",
}

// CandidateStrategies returns raw ciadpi CLI commands with {sni} filled in.
func CandidateStrategies(sni string) []string {
	sni = strings.TrimSpace(sni)
	if sni == "" {
		sni = "www.gosuslugi.ru"
	}
	out := make([]string, len(candidateStrategyTemplates))
	for i, tpl := range candidateStrategyTemplates {
		out[i] = strings.ReplaceAll(tpl, "{sni}", sni)
	}
	return out
}
