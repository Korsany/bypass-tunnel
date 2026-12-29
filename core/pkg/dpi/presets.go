package dpi

// Preset describes a named unprivileged ciadpi DPI-desync strategy.
type Preset struct {
	ID          string `json:"id"`
	Title       string `json:"title"`
	Description string `json:"description"`
	Args        string `json:"args"`
}

// DefaultPresets puts empirically working direct (non-root, no SO_ATTACH_FILTER, no TCP_MD5SIG)
// strategies first so auto-select finds a working YouTube + Discord config within seconds.
// Benchmarks on RU ISP DPI: fake+TTL4..6 with -Qr passed 5/5 (YT+ytimg+googlevideo+Discord) in 659-931ms.
var DefaultPresets = []Preset{
	{
		// Each -A group is tried when the previous one ends in a reset, a timeout or a broken
		// handshake; ciadpi remembers the winner per server. The families differ on purpose.
		ID:          "auto_chain",
		Title:       "Авто: цепочка стратегий (рекомендуемый)",
		Description: "При сбое соединения ciadpi сам переходит к следующей стратегии и запоминает рабочую",
		// -W1.2:1 switches on silent TSPU drops (no ServerHello) so all 7 families run inside ~8.4s
		// (before YouTube/Discord 10s client timeouts). Multi-split + tlsrec first, neutral fake SNI too.
		Args: "-T3 -W1.2:1 -d1 -d3+s -s6+s -s9+s -s12+s -s15+s -s20+s -r1+s " +
			"-A torst,ssl_err -q1 -r1+s " +
			"-A torst,ssl_err -o1 -r-5+se " +
			"-A torst,ssl_err -r1+s -d1 " +
			"-A torst,ssl_err -s1 -f-1 -n www.gosuslugi.ru -Qr -t4 " +
			"-A torst,ssl_err -f-1 -n www.google.com -Qr -r6 -t6 " +
			"-A torst,ssl_err -s1 -f-1 -n www.google.com -Qr -t8",
	},
	{
		ID:          "yt_multisplit",
		Title:       "YouTube multi-split + Disorder + TLSRec",
		Description: "Дробная сегментация SNI + disorder + tlsrec (без fake)",
		Args:        "-d1 -d3+s -s6+s -s9+s -s12+s -s15+s -s20+s -r1+s -a1",
	},
	{
		ID:          "fake_ttl4_s1",
		Title:       "Fake TTL 4 + Split 1 (рекомендуемый)",
		Description: "Fake TLS с SNI www.google.com, TTL=4 и split по 1 байту",
		Args:        "-s1 -f-1 -n www.google.com -Qr -t4 -a1",
	},
	{
		ID:          "fake_ttl4_r6",
		Title:       "Fake TTL 4 + TLSRec 6",
		Description: "Fake TLS (-Qr) с TTL=4 и -r6 — быстрый обход YT и Discord",
		Args:        "-f-1 -Qr -r6 -t4 -a1",
	},
	{
		ID:          "fake_ttl4_plain",
		Title:       "Fake TTL 4 (Google SNI)",
		Description: "Fake TLS с SNI www.google.com и TTL=4 без split",
		Args:        "-f-1 -n www.google.com -Qr -t4 -a1",
	},
	{
		ID:          "fake_ttl5_r6",
		Title:       "Fake TTL 5 + TLSRec 6",
		Description: "Fake TLS (-Qr) с TTL=5 и -r6 (если ТСПУ дальше 4 хопов)",
		Args:        "-f-1 -n www.google.com -Qr -r6 -t5 -a1",
	},
	{
		ID:          "fake_ttl3_r6",
		Title:       "Fake TTL 3 + TLSRec 6 (мобильные)",
		Description: "Fake TLS (-Qr) с TTL=3 и -r6 (для коротких маршрутов)",
		Args:        "-f-1 -n www.google.com -Qr -r6 -t3 -a1",
	},
	{
		ID:          "fake_ttl6_r6",
		Title:       "Fake TTL 6 + TLSRec 6 (домашние)",
		Description: "Fake TLS (-Qr) с TTL=6 и -r6",
		Args:        "-f-1 -n www.google.com -Qr -r6 -t6 -a1",
	},
	{
		ID:          "fake_ttl2_r6",
		Title:       "Fake TTL 2 + TLSRec 6 (близкий ТСПУ)",
		Description: "Fake TLS (-Qr) с TTL=2 и -r6",
		Args:        "-f-1 -n www.google.com -Qr -r6 -t2 -a1",
	},
	{
		ID:          "fake_ttl4_r1s",
		Title:       "Fake TTL 4 + TLSRec SNI",
		Description: "Fake TLS (-Qr) с TTL=4 и разрезом записи по SNI (-r1+s)",
		Args:        "-f-1 -Qr -r1+s -t4 -a1",
	},
	{
		ID:          "fake_ttl4_m2",
		Title:       "Fake TTL 4 + TLS minor 2",
		Description: "Fake TLS с SNI www.google.com, TTL=4 и -m2",
		Args:        "-f-1 -n www.google.com -Qr -m2 -t4 -a1",
	},
	{
		ID:          "fake_ttl4_s1s_r1s",
		Title:       "Fake TTL 4 + Split/TLSRec SNI",
		Description: "Fake TLS с SNI www.google.com, TTL=4, -s1+s и -r1+s",
		Args:        "-s1+s -f-1 -n www.google.com -Qr -r1+s -t4 -a1",
	},
	{
		ID:          "fake_ttl5_plain",
		Title:       "Fake TTL 5 (Google SNI)",
		Description: "Fake TLS с SNI www.google.com и TTL=5",
		Args:        "-f-1 -n www.google.com -Qr -t5 -a1",
	},
	{
		ID:          "fake_ttl7_r6",
		Title:       "Fake TTL 7 + TLSRec 6",
		Description: "Fake TLS (-Qr) с TTL=7 и -r6",
		Args:        "-f-1 -n www.google.com -Qr -r6 -t7 -a1",
	},
	{
		ID:          "disorder_tls",
		Title:       "Disorder + TLSRec (без fake)",
		Description: "Disorder по SNI + TLS record split — если режутся фейки",
		Args:        "-d1 -d3:5:3+s -r1+s -a1",
	},
	{
		ID:          "oob_tls",
		Title:       "OOB + TLSRec (без fake)",
		Description: "Out-Of-Band + TLS record split по SNI",
		Args:        "-o1 -r1+s -a1",
	},
	{
		ID:          "disoob_tls",
		Title:       "DisOOB + TLSRec (без fake)",
		Description: "Обратный порядок + OOB + TLS record split по SNI",
		Args:        "-q1 -r1+s -a1",
	},
	{
		ID:          "auto_fast_t1",
		Title:       "Авто-цепочка T1 (OOB → Fake TTL 4)",
		Description: "Быстрое переключение (-T1 -At,r,s,c) с OOB на Fake TTL=4",
		Args:        "-T1 -W2:1 -o1 -At,r,s,c -f-1 -n www.google.com -Qr -r6 -t4 -a1",
	},
	{
		ID:          "direct",
		Title:       "Direct (без обхода)",
		Description: "Чистый SOCKS5 без модификации пакетов (для проверки)",
		Args:        "",
	},
}

// legacyPresetAliases keeps previously saved preset IDs working after upgrades.
var legacyPresetAliases = map[string]string{
	"general_alt12":        "fake_ttl4_r6",
	"general_alt11":        "fake_ttl4_s1",
	"general_alt10":        "fake_ttl4_plain",
	"general_alt8":         "fake_ttl5_r6",
	"general_alt6":         "disorder_tls",
	"general_alt2":         "fake_ttl6_r6",
	"general":              "oob_tls",
	"auto_fallback":        "auto_fast_t1",
	"byedpi_auto_chain1":   "fake_ttl4_r6",
	"byedpi_auto_oob":      "fake_ttl6_r6",
	"byedpi_auto_split_tls": "fake_ttl4_s1",
	"byedpi_auto_fake_sni": "fake_ttl4_plain",
	"byedpi_auto_md5":      "fake_ttl5_r6",
	"byedpi_auto_disoob":   "disoob_tls",
	"byedpi_auto_dis_sni":  "fake_ttl4_s1s_r1s",
	"byedpi_disorder_tls":  "disorder_tls",
	"byedpi_disorder_ladder": "disorder_tls",
	"byedpi_oob_tlsrec":    "oob_tls",
	"byedpi_q_o_fake":      "disoob_tls",
	"byedpi_dropsack_dis":  "fake_ttl4_r1s",
	"byedpi_fake_ttl4":     "fake_ttl4_r6",
	"byedpi_fake_ttl8":     "fake_ttl7_r6",
	"byedpi_classic_torst": "auto_fast_t1",
	"byedpi_simple_oob":    "oob_tls",
}

// LookupPreset returns the preset matching id (including legacy aliases), or nil if not found.
func LookupPreset(id string) *Preset {
	if mapped, ok := legacyPresetAliases[id]; ok {
		id = mapped
	}
	for i := range DefaultPresets {
		if DefaultPresets[i].ID == id {
			return &DefaultPresets[i]
		}
	}
	return nil
}
