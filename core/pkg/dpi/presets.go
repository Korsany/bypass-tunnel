package dpi

// Preset describes a named unprivileged ciadpi DPI-desync strategy.
type Preset struct {
	ID          string `json:"id"`
	Title       string `json:"title"`
	Description string `json:"description"`
	Args        string `json:"args"`
}

// DefaultPresets mirrors the priority order of strategies.list using non-root ciadpi flags.
var DefaultPresets = []Preset{
	{
		ID:          "general_alt12",
		Title:       "Alt 12 (TLSRec + Split)",
		Description: "TLS record split + split + disorder + OOB + HTTP hostcase + fake UDP",
		Args:        "-Kt,h,u -s1+s -d2 -o1 -r1+s -Mh,d -a1",
	},
	{
		ID:          "general_alt11",
		Title:       "Alt 11 (Disorder + OOB)",
		Description: "Disorder at pos 1 + out-of-band + TLS record split",
		Args:        "-Kt,h,u -d1 -o1+s -r1+s -Mh,d -a1",
	},
	{
		ID:          "general_alt10",
		Title:       "Alt 10 (Fake TTL + Split)",
		Description: "Fake ClientHello with low TTL + split + fake UDP",
		Args:        "-Kt,h,u -f-1 -t3 -n www.google.com -s1 -r1+s -Mh -a2",
	},
	{
		ID:          "general_alt8",
		Title:       "Alt 8 (Fake Google SNI)",
		Description: "Fake TLS with www.google.com SNI + disorder + UDP fake",
		Args:        "-Kt,h,u -f1 -t4 -n www.google.com -d1 -Mh -a2",
	},
	{
		ID:          "general_alt6",
		Title:       "Alt 6 (Split pos=1)",
		Description: "Minimal split at offset 1 + TLS record split",
		Args:        "-Kt,h,u -s1 -r1+s -Mh",
	},
	{
		ID:          "general_alt2",
		Title:       "Alt 2 (Split pos=2)",
		Description: "Minimal split at offset 2 + disorder + HTTP mod",
		Args:        "-Kt,h,u -s2 -d3+s -Mh,d",
	},
	{
		ID:          "general",
		Title:       "General (OOB + DisOOB)",
		Description: "OOB + DisOOB + TLS record split + fake UDP",
		Args:        "-Kt,h,u -o1 -q1 -r1+s -Mh,d -a1",
	},
	{
		ID:          "auto_fallback",
		Title:       "Auto (On DPI Block)",
		Description: "Trigger disorder + TLSRec only after RST/TLS alert/redirect",
		Args:        "-At,r,s -Kt,h,u -d1 -o1+s -r1+s -Mh,d -a1",
	},
	{
		ID:          "direct",
		Title:       "Direct (No Desync)",
		Description: "Plain SOCKS5 proxy without DPI modification",
		Args:        "",
	},
}

// LookupPreset returns the preset matching id, or nil if not found.
func LookupPreset(id string) *Preset {
	for i := range DefaultPresets {
		if DefaultPresets[i].ID == id {
			return &DefaultPresets[i]
		}
	}
	return nil
}
