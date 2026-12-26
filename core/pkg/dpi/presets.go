package dpi

// Preset describes a named unprivileged ciadpi DPI-desync strategy.
type Preset struct {
	ID          string `json:"id"`
	Title       string `json:"title"`
	Description string `json:"description"`
	Args        string `json:"args"`
}

// DefaultPresets are proven unprivileged ciadpi v17.3 strategies sourced from
// romanvht/ByeByeDPI proxytest_strategies.list and community YouTube/Discord configs.
// Multi-stage -At,r,s,c chains come first so a single ciadpi instance can adapt to both
// YouTube (googlevideo/ytimg) and Discord on Russian ISP DPI.
var DefaultPresets = []Preset{
	{
		ID:          "byedpi_auto_chain1",
		Title:       "Авто-цепочка 1 (ByeByeDPI #1)",
		Description: "Split + Fake + Disorder + OOB + TLSRec с автопереключением (-At,r,s,c)",
		Args:        "-s3:5:2+sm -f-200 -Qr -a1 -At,r,s,c -d1 -s4+sm -s8+sm -d10:3:4+sm -a1 -At,r,s,c -o2 -f-30 -At,r,s,c -Mh -r6+s -s2:7:2+sm -s16:6:3+sm -f-250 -a1 -At,r,s,c -s3+sm -s6+sm -s7+sm -q30+sm -a1",
	},
	{
		ID:          "byedpi_auto_oob",
		Title:       "Авто OOB + Fake TTL 6",
		Description: "OOB → Fake → OOB → TLSRec + Fake TTL 6 (-At,r,s,c)",
		Args:        "-o1 -a1 -At,r,s,c -f-1 -a1 -At,r,s,c -o1 -a1 -At,r,s,c -r1+s -f-1 -t6 -a1",
	},
	{
		ID:          "byedpi_auto_split_tls",
		Title:       "Авто OOB + Split лесенка",
		Description: "OOB → серия split по SNI + TLSRec (-At,r,s,c)",
		Args:        "-o1 -a1 -At,r,s,c -s1 -s5+s -s10+s -s15+s -s20+s -r1+s -a1 -At,r,s,c -s1 -s5+s -s10+s -s15+s -s20+s -a1",
	},
	{
		ID:          "byedpi_auto_fake_sni",
		Title:       "Авто Fake SNI + Disorder",
		Description: "Fake TLS с rand/SNI → Disorder → OOB → TLSRec",
		Args:        "-n www.google.com -Qr -s1+sm -f-204 -a1 -At,r,s,c -d1 -s3+s -s5+s -a1 -At,r,s,c -o2 -f-43 -a1 -At,r,s,c -r6 -Mh -s1+s -s3+sm -a1",
	},
	{
		ID:          "byedpi_auto_md5",
		Title:       "Авто OOB + Fake MD5Sig",
		Description: "OOB → Fake → Disorder → Fake с TCP MD5 (-S)",
		Args:        "-o1 -a1 -At,r,s,c -f-1 -a1 -At,r,s,c -d1+sm -a1 -At,r,s,c -n www.google.com -Qr -f1 -d1+sm -s2+sm -S -a1",
	},
	{
		ID:          "byedpi_auto_disoob",
		Title:       "Авто Disorder + DisOOB",
		Description: "Disorder + DisOOB → Split/Disorder лесенка по SNI",
		Args:        "-d1 -q2 -a1 -At,r,s,c -s5 -o1+s -d3+s -s6+s -d9+s -s12+s -d15+s -s20+s -d25+s -s30+s -d35+s -a1",
	},
	{
		ID:          "byedpi_auto_dis_sni",
		Title:       "Авто Disorder SNI + Split",
		Description: "Disorder по SNI → Fake + TLSRec → широкая split лесенка",
		Args:        "-d1+s -s50+s -a1 -At,r,s,c -f20 -r2+s -a1 -At,r,s,c -d2 -s1+s -s5+s -s10+s -s15+s -s25+s -s35+s -s50+s -s60+s -a1",
	},
	{
		ID:          "byedpi_disorder_tls",
		Title:       "Disorder + TLSRec (быстрый)",
		Description: "Короткий disorder по SNI + TLS record split",
		Args:        "-d1 -d3:5:3+s -r1+s -a1",
	},
	{
		ID:          "byedpi_disorder_ladder",
		Title:       "Disorder + Split лесенка",
		Description: "Повторяющийся disorder/split через 3–5 байт по SNI",
		Args:        "-d1 -s1+s -d3+s -s6+s -d9+s -s12+s -d15+s -s20+s -d25+s -s30+s -d35+s -a1",
	},
	{
		ID:          "byedpi_oob_tlsrec",
		Title:       "OOB + TLSRec end + Fake",
		Description: "OOB с -r-5+se → Disorder + Fake rand SNI",
		Args:        "-o1 -r-5+se -a1 -At,r,s,c -d1 -n www.google.com -Qr -f-1 -a1",
	},
	{
		ID:          "byedpi_q_o_fake",
		Title:       "DisOOB → OOB → Fake",
		Description: "Перебор DisOOB, OOB и Fake+TLSRec при блокировке",
		Args:        "-q1 -a1 -At,r,s,c -o1 -a1 -At,r,s,c -f-1 -r1+s -a1",
	},
	{
		ID:          "byedpi_dropsack_dis",
		Title:       "Drop-SACK + Disorder/OOB",
		Description: "Сброс SACK (-Y) + Disorder + TLSRec → OOB",
		Args:        "-Y -d1 -s1+s -r1+s -Mh,d -At,r,s,c -Y -o1 -r1+s -a1",
	},
	{
		ID:          "byedpi_fake_ttl4",
		Title:       "Fake TTL 4 + TLSRec (мобильные)",
		Description: "Низкий TTL=4 с rand TLS-фейком и -r6",
		Args:        "-f-1 -n www.google.com -Qr -r6 -t4 -a1",
	},
	{
		ID:          "byedpi_fake_ttl8",
		Title:       "Fake TTL 8 + Disorder (домашние)",
		Description: "Disorder + Split + TLSRec + Fake TTL=8",
		Args:        "-d1 -s1+s -r1+s -f-1 -t8 -a1",
	},
	{
		ID:          "byedpi_classic_torst",
		Title:       "Классика torst (GitHub/Reddit)",
		Description: "Split/OOB/Disorder + TLSRec с -Ar/-At/-As",
		Args:        "-s0 -o1 -d1 -r1+s -Ar -o1 -At -f-1 -r1+s -As",
	},
	{
		ID:          "byedpi_simple_oob",
		Title:       "OOB + Disorder (минимум)",
		Description: "Простой OOB/Disorder по SNI + TLSRec без фейков",
		Args:        "-o1+s -d3+s -r1+s -a1",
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
	"general_alt12": "byedpi_auto_chain1",
	"general_alt11": "byedpi_auto_disoob",
	"general_alt10": "byedpi_fake_ttl4",
	"general_alt8":  "byedpi_fake_ttl8",
	"general_alt6":  "byedpi_disorder_tls",
	"general_alt2":  "byedpi_disorder_ladder",
	"general":       "byedpi_q_o_fake",
	"auto_fallback": "byedpi_classic_torst",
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
