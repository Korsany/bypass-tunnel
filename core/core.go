// Package core exposes the unified engine API for Android (gomobile) and desktop targets.
package core

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"strings"
	"sync"
	"time"

	"bypass-tunnel/core/pkg/awg"
	"bypass-tunnel/core/pkg/config"
	"bypass-tunnel/core/pkg/doh"
	"bypass-tunnel/core/pkg/dpi"
	"bypass-tunnel/core/pkg/netstack"
	"bypass-tunnel/core/pkg/probe"
	"bypass-tunnel/core/pkg/router"
	"bypass-tunnel/core/pkg/tgws"
	"bypass-tunnel/core/pkg/warpgen"
)

// Protector is implemented on Android by calling VpnService.protect(fd).
type Protector interface {
	Protect(fd int) bool
}

// AppResolver is implemented on Android via ConnectivityManager.getConnectionOwnerUid (API 29+).
type AppResolver interface {
	ResolveApp(proto int, srcIP string, srcPort int, dstIP string, dstPort int) string
}

// ProfileInfo is a JSON-serializable summary of a parsed AmneziaWG profile.
type ProfileInfo struct {
	Name       string   `json:"name"`
	Address    []string `json:"address"`
	DNS        []string `json:"dns"`
	MTU        int      `json:"mtu"`
	Endpoint   string   `json:"endpoint"`
	Routes     []string `json:"routes"`
	AwgVersion string   `json:"awg_version"`
}

var (
	mu         sync.RWMutex
	tunnel     = &awg.Tunnel{}
	dpiEngine  = &dpi.Engine{}
	dohSrv     *doh.Resolver
	dohAddr    = ""
	aiDoH          *doh.AISwitcher
	supercellDoH   *doh.Resolver
	lastAIDNS      = ""
	aiPlainFirst   = true
	aiPreferredDNS = ""
	extSocksAddr      = ""
	extSocksMode      = "off"
	githubRoute       router.Action
	githubProbeCancel context.CancelFunc
	githubProbeGen    uint64
	tgwsSrv           *tgws.Proxy
	routerEng  *netstack.Engine
	flowLogger = netstack.NewFlowLogger(250)
	policy     = router.DefaultPolicy("smart")
	mode       = "idle"
	profile    = ""
)

// ParseAwgConfigJSON parses an AmneziaWG .conf text and returns its ProfileInfo as JSON.
func ParseAwgConfigJSON(name, configText string) (string, error) {
	cfg, err := config.ParseAwgConf(name, []byte(configText))
	if err != nil {
		return "", err
	}
	return marshalProfileInfo(cfg)
}

// ListProfilesFromZip parses all .conf files in a .zip archive and returns a JSON array of ProfileInfo.
func ListProfilesFromZip(zipPath string) (string, error) {
	cfgs, err := config.ParseAwgZip(zipPath)
	if err != nil {
		return "", err
	}
	infos := make([]ProfileInfo, 0, len(cfgs))
	for _, cfg := range cfgs {
		infos = append(infos, toProfileInfo(cfg))
	}
	data, err := json.Marshal(infos)
	if err != nil {
		return "", err
	}
	return string(data), nil
}

// ReadProfileFromZip extracts the named .conf profile from a zip archive as JSON metadata.
func ReadProfileFromZip(zipPath, profileName string) (string, error) {
	cfg, err := findProfileInZip(zipPath, profileName)
	if err != nil {
		return "", err
	}
	return marshalProfileInfo(cfg)
}

// ResolveEndpoint resolves a host:port WireGuard endpoint to numeric ip:port.
// Call this before establishing the Android TUN interface when routing all traffic.
func ResolveEndpoint(endpoint string) (string, error) {
	return config.ResolveEndpoint(endpoint)
}

// StartDoH starts the local UDP+TCP DoH stub resolver on listenAddr (default "127.0.0.1:5335").
// endpointsCSV is an optional comma-separated list of HTTPS DoH URLs.
// Returns the actual bound address.
func StartDoH(listenAddr, endpointsCSV string, protector Protector) (string, error) {
	var protectFn doh.ProtectFunc
	if protector != nil {
		protectFn = protector.Protect
	}

	var endpoints []string
	if strings.TrimSpace(endpointsCSV) != "" {
		for _, part := range strings.Split(endpointsCSV, ",") {
			if s := strings.TrimSpace(part); s != "" {
				endpoints = append(endpoints, s)
			}
		}
	}

	resolver, err := doh.NewResolver(doh.Config{
		Endpoints: endpoints,
		Protect:   protectFn,
	})
	if err != nil {
		return "", err
	}
	addr, err := resolver.StartServer(listenAddr)
	if err != nil {
		return "", err
	}

	mu.Lock()
	old := dohSrv
	dohSrv = resolver
	dohAddr = addr
	mu.Unlock()
	if old != nil {
		old.Stop()
	}
	return addr, nil
}

// StopDoH stops the local DoH stub resolver.
func StopDoH() {
	mu.Lock()
	old := dohSrv
	dohSrv = nil
	dohAddr = ""
	mu.Unlock()
	if old != nil {
		old.Stop()
	}
}

// IsDoHRunning reports whether the local DoH stub resolver is running.
func IsDoHRunning() bool {
	mu.RLock()
	srv := dohSrv
	mu.RUnlock()
	return srv != nil && srv.IsRunning()
}

// ResolveDoH resolves host to an IPv4 address using the active DoH resolver (or default endpoints).
func ResolveDoH(host string) (string, error) {
	mu.RLock()
	srv := dohSrv
	mu.RUnlock()
	if srv == nil {
		var err error
		srv, err = doh.NewResolver(doh.Config{})
		if err != nil {
			return "", err
		}
	}
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	return srv.LookupIPv4(ctx, host)
}

// StartTGWS starts the embedded Telegram MTProto-over-WebSocket proxy on listenAddr (default "127.0.0.1:1443").
// cfWorkersCSV is an optional comma/whitespace-separated list of Cloudflare Worker domains for fallback.
// Returns the tg://proxy link for Telegram.
func StartTGWS(listenAddr, secretHex, cfWorkersCSV string, protector Protector) (string, error) {
	var protectFn tgws.ProtectFunc
	if protector != nil {
		protectFn = protector.Protect
	}

	var workers []string
	if strings.TrimSpace(cfWorkersCSV) != "" {
		normalized := strings.NewReplacer(",", " ", ";", " ", "\n", " ", "\r", " ").Replace(cfWorkersCSV)
		for _, part := range strings.Fields(normalized) {
			if part != "" {
				workers = append(workers, part)
			}
		}
	}

	proxy, err := tgws.NewProxy(tgws.Config{
		ListenAddr:      listenAddr,
		SecretHex:       strings.TrimSpace(secretHex),
		CFWorkerDomains: workers,
		Protect:         protectFn,
	})
	if err != nil {
		return "", err
	}
	link, err := proxy.Start()
	if err != nil {
		return "", err
	}

	mu.Lock()
	old := tgwsSrv
	tgwsSrv = proxy
	mu.Unlock()
	if old != nil {
		old.Stop()
	}
	return link, nil
}

// StopTGWS stops the embedded Telegram WebSocket proxy.
func StopTGWS() {
	mu.Lock()
	old := tgwsSrv
	tgwsSrv = nil
	mu.Unlock()
	if old != nil {
		old.Stop()
	}
}

// IsTGWSRunning reports whether the Telegram WebSocket proxy is active.
func IsTGWSRunning() bool {
	mu.RLock()
	srv := tgwsSrv
	mu.RUnlock()
	return srv != nil && srv.IsRunning()
}

// TGWSProxyLink returns the active tg://proxy link, or empty string if stopped.
func TGWSProxyLink() string {
	mu.RLock()
	srv := tgwsSrv
	mu.RUnlock()
	if srv == nil {
		return ""
	}
	return srv.ProxyLink()
}

// StartDPI starts the embedded ciadpi SOCKS5 DPI-desync proxy on listenAddr (default "127.0.0.1:1080").
// presetOrArgs accepts a preset ID from DPIPresetsJSON() or custom ciadpi CLI flags.
// socketDir should be a writable cache directory on Android for the protect(fd) Unix socket.
func StartDPI(listenAddr, presetOrArgs, socketDir string, protector Protector) error {
	var protectFn dpi.ProtectFunc
	if protector != nil {
		protectFn = protector.Protect
	}
	return dpiEngine.Start(listenAddr, presetOrArgs, socketDir, protectFn)
}

// StopDPI shuts down the embedded ciadpi proxy.
func StopDPI() {
	dpiEngine.Stop()
}

// IsDPIRunning reports whether ciadpi is currently running.
func IsDPIRunning() bool {
	return dpiEngine.IsRunning()
}

// DPIActivePreset returns the active ciadpi preset ID or "custom".
func DPIActivePreset() string {
	return dpiEngine.ActivePreset()
}

// DPIListenAddr returns the SOCKS5 listen address of the active ciadpi proxy.
func DPIListenAddr() string {
	return dpiEngine.ListenAddr()
}

// DPIPresetsJSON returns the built-in ciadpi strategy presets as JSON.
func DPIPresetsJSON() (string, error) {
	return dpi.PresetsJSON()
}

// GetPolicyJSON returns a default routing policy JSON for mode ("smart", "awg_all", "dpi_only").
func GetPolicyJSON(policyMode string) (string, error) {
	return router.DefaultPolicy(policyMode).ToJSON()
}

// SetPolicyJSON replaces the active routing policy from JSON.
func SetPolicyJSON(policyJSON string) error {
	p, err := router.ParsePolicyJSON(policyJSON)
	if err != nil {
		return err
	}
	mu.Lock()
	policy = p
	mu.Unlock()
	return nil
}

// ProbeServicesJSON probes default services (YouTube, TG, Claude, Gemini, Roblox)
// through the active unified router (if running), or directly / via socks5Addr otherwise.
func ProbeServicesJSON(socks5Addr string, timeoutMs int, protector Protector) (string, error) {
	timeout := time.Duration(timeoutMs) * time.Millisecond
	if timeout <= 0 {
		timeout = 5 * time.Second
	}
	mu.RLock()
	eng := routerEng
	mu.RUnlock()

	var results []probe.Result
	if eng != nil {
		results = probe.ProbeAllWithDialer(context.Background(), probe.DefaultTargets, timeout, func(ctx context.Context, network, addr string) (net.Conn, error) {
			host, _, _ := net.SplitHostPort(addr)
			conn, _, err := eng.RouteDialTCP(ctx, host, addr)
			return conn, err
		})
	} else {
		var protectFn probe.ProtectFunc
		if protector != nil {
			protectFn = protector.Protect
		}
		results = probe.ProbeAll(context.Background(), probe.DefaultTargets, strings.TrimSpace(socks5Addr), timeout, protectFn)
	}
	data, err := json.Marshal(results)
	if err != nil {
		return "", err
	}
	return string(data), nil
}

// AutoSelectDPIJSON tests built-in ciadpi presets through listenAddr, keeps the best preset running,
// and returns JSON {"winner":"...","reports":[...]}.
func AutoSelectDPIJSON(listenAddr, socketDir string, timeoutMs int, protector Protector) (string, error) {
	var protectFn dpi.ProtectFunc
	if protector != nil {
		protectFn = protector.Protect
	}
	timeout := time.Duration(timeoutMs) * time.Millisecond
	if timeout <= 0 {
		timeout = 4 * time.Second
	}
	winner, reports, err := probe.AutoSelectDPIPreset(
		context.Background(),
		dpiEngine,
		listenAddr,
		socketDir,
		protectFn,
		probe.DefaultDPITargets,
		timeout,
	)
	payload := struct {
		Winner  string               `json:"winner"`
		Reports []probe.PresetReport `json:"reports"`
		Error   string               `json:"error,omitempty"`
	}{
		Winner:  winner,
		Reports: reports,
	}
	if err != nil {
		payload.Error = err.Error()
	}
	data, mErr := json.Marshal(payload)
	if mErr != nil {
		return "", mErr
	}
	return string(data), err
}

// GenerateWarpConfigJSON registers a fresh Cloudflare WARP profile and returns
// JSON {"name":"...","config":"..."}.
func GenerateWarpConfigJSON(profileType, dnsPreset string, includeIPv6 bool, protector Protector) (string, error) {
	var protectFn warpgen.ProtectFunc
	if protector != nil {
		protectFn = protector.Protect
	}
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	name, text, err := warpgen.Generate(ctx, warpgen.Options{
		ProfileType: profileType,
		DNSPreset:   dnsPreset,
		IncludeIPv6: includeIPv6,
		Protect:     protectFn,
	})
	if err != nil {
		return "", err
	}
	data, err := json.Marshal(struct {
		Name   string `json:"name"`
		Config string `json:"config"`
	}{Name: name, Config: text})
	if err != nil {
		return "", err
	}
	return string(data), nil
}

// StartAWGNetstack starts an AmneziaWG tunnel over an in-memory gVisor netstack (for unified routing).
func StartAWGNetstack(name, configText, resolvedEndpoint string, protector Protector) error {
	cfg, err := config.ParseAwgConf(name, []byte(configText))
	if err != nil {
		return err
	}
	return startAWGNetstackConfig(cfg, resolvedEndpoint, protector)
}

// StartAWGNetstackFromZip starts an AmneziaWG netstack tunnel from a zip archive profile.
func StartAWGNetstackFromZip(zipPath, profileName, resolvedEndpoint string, protector Protector) error {
	cfg, err := findProfileInZip(zipPath, profileName)
	if err != nil {
		return err
	}
	return startAWGNetstackConfig(cfg, resolvedEndpoint, protector)
}

func startAWGNetstackConfig(cfg *config.AwgConfig, resolvedEndpoint string, protector Protector) error {
	var protectFn awg.ProtectFunc
	if protector != nil {
		protectFn = protector.Protect
	}
	if err := tunnel.StartNetstack(cfg, resolvedEndpoint, protectFn); err != nil {
		return err
	}
	mu.Lock()
	mode = "router"
	profile = cfg.Name
	mu.Unlock()
	startGitHubProbe(protector)
	return nil
}

// StartRouter attaches the unified gVisor netstack router to tunFD (taking ownership of the fd).
// Every TCP/UDP/DNS flow is routed to direct, ciadpi, or AWG per live policy & capabilities.
func StartRouter(tunFD, mtu int, upstreamDNS string, protector Protector, appResolver AppResolver) error {
	if tunFD < 0 {
		return errors.New("invalid tun fd")
	}
	return startRouter(netstack.Config{TunFD: tunFD, MTU: mtu, UpstreamDNS: upstreamDNS}, protector, appResolver)
}

func startRouter(base netstack.Config, protector Protector, appResolver AppResolver) error {
	var protectFn netstack.ProtectFunc
	var dohProtectFn doh.ProtectFunc
	if protector != nil {
		protectFn = protector.Protect
		dohProtectFn = protector.Protect
	}
	var appFn netstack.AppResolver
	if appResolver != nil {
		appFn = appResolver.ResolveApp
	}

	// Dedicated smart DNS switcher strictly for AI domains (never assigned to other domains).
	mu.RLock()
	prefID := aiPreferredDNS
	mu.RUnlock()
	aiResolver, aiErr := doh.NewAISwitcher(dohProtectFn)
	var resolveAIFn func(ctx context.Context, query []byte) ([]byte, error)
	if aiErr == nil && aiResolver != nil {
		if prefID != "" {
			aiResolver.SetPreferredProvider(prefID)
		}
		plainThenDoH := doh.PlainThenDoH(tunnel.DialUDP, doh.GeoHidePlainServers, aiResolver.Resolve,
				func(domain, source, result string) {
					flowLogger.Add("dns", "", domain, source, "ai-answer", result)
					if strings.Contains(result, "rcode=0") {
						label := source
						if source == "doh" {
							if pid := aiResolver.ActiveProviderID(); pid != "" {
								label = pid + " (DoH)"
							}
						} else if strings.HasPrefix(source, "37.221.93.") {
							label = "GeoHide (" + strings.TrimSuffix(source, ":53") + ")"
						}
						mu.Lock()
						lastAIDNS = label
						mu.Unlock()
					}
				})
		dohOnly := func(ctx context.Context, query []byte) ([]byte, error) {
				resp, err := aiResolver.Resolve(ctx, query)
				if err == nil {
					if pid := aiResolver.ActiveProviderID(); pid != "" {
						mu.Lock()
						lastAIDNS = pid + " (DoH)"
						mu.Unlock()
					}
				}
			return resp, err
		}
		resolveAIFn = func(ctx context.Context, query []byte) ([]byte, error) {
			mu.RLock()
			plain := aiPlainFirst && aiPreferredDNS == ""
			mu.RUnlock()
			if plain {
				return plainThenDoH(ctx, query)
			}
			return dohOnly(ctx, query)
		}
	}

	// Dedicated DoH resolver strictly for Supercell game domains (HTTP/2, protected direct).
	supercellResolver, scErr := doh.NewResolver(doh.Config{
		Endpoints: []string{"https://dns.nullsproxy.com/dns-query"},
		Protect:   dohProtectFn,
	})
	var resolveSupercellFn func(ctx context.Context, query []byte) ([]byte, error)
	if scErr == nil && supercellResolver != nil {
		resolveSupercellFn = supercellResolver.Resolve
	}

	eng, err := netstack.Start(netstack.Config{
		TunFD:               base.TunFD,
		Device:              base.Device,
		MTU:                 base.MTU,
		Protect:             protectFn,
		AppResolver:         appFn,
		Logger:              flowLogger,
		UpstreamDNS:         base.UpstreamDNS,
		ResolveAIDNS:        resolveAIFn,
		ResolveSupercellDNS: resolveSupercellFn,
		Policy: func() router.Policy {
			mu.RLock()
			defer mu.RUnlock()
			return policy
		},
		Caps: func() router.FlowCaps {
			mu.RLock()
			dohUp := dohSrv != nil && dohSrv.IsRunning()
			extAwg := extSocksAddr != "" && extSocksMode == "awg"
			ghRoute := githubRoute
			mu.RUnlock()
			return router.FlowCaps{
				AWGEnabled:  tunnel.HasNetstack() || extAwg,
				DPIEnabled:  dpiEngine.IsRunning(),
				DoHEnabled:  dohUp,
				GitHubRoute: ghRoute,
			}
		},
		DialTCPAWG: tunnel.DialTCP,
		DialUDPAWG: tunnel.DialUDP,
		DPIAddr:    dpiEngine.ListenAddr,
		ExtSOCKSAddr: func() string {
			mu.RLock()
			defer mu.RUnlock()
			return extSocksAddr
		},
		ExtSOCKSMode: func() string {
			mu.RLock()
			defer mu.RUnlock()
			return extSocksMode
		},
		DoHAddr: func() string {
			mu.RLock()
			defer mu.RUnlock()
			return dohAddr
		},
	})
	if err != nil {
		if aiResolver != nil {
			aiResolver.Stop()
		}
		if supercellResolver != nil {
			supercellResolver.Stop()
		}
		return err
	}

	mu.Lock()
	old := routerEng
	oldAI := aiDoH
	oldSC := supercellDoH
	routerEng = eng
	aiDoH = aiResolver
	supercellDoH = supercellResolver
	lastAIDNS = ""
	if mode == "idle" {
		mode = "router"
	}
	mu.Unlock()
	if old != nil {
		old.Stop()
	}
	if oldAI != nil {
		oldAI.Stop()
	}
	if oldSC != nil {
		oldSC.Stop()
	}
	return nil
}

// StopRouter shuts down the unified gVisor netstack router and smart DNS resolvers.
func StopRouter() {
	mu.Lock()
	old := routerEng
	oldAI := aiDoH
	oldSC := supercellDoH
	routerEng = nil
	aiDoH = nil
	supercellDoH = nil
	lastAIDNS = ""
	mu.Unlock()
	if old != nil {
		old.Stop()
	}
	if oldAI != nil {
		oldAI.Stop()
	}
	if oldSC != nil {
		oldSC.Stop()
	}
}

// TrafficJSON returns bytes per app and route since the router started.
func TrafficJSON() string {
	mu.RLock()
	eng := routerEng
	mu.RUnlock()
	if eng == nil {
		return "[]"
	}
	return eng.TrafficJSON()
}

// IsRouterRunning reports whether the unified router is attached to a TUN.
func IsRouterRunning() bool {
	mu.RLock()
	defer mu.RUnlock()
	return routerEng != nil
}

// GetFlowLogJSON returns the most recent per-connection routing decisions as JSON (newest first).
func GetFlowLogJSON() string {
	return flowLogger.JSON()
}

// ClearFlowLog empties the per-connection routing log buffer.
func ClearFlowLog() {
	flowLogger.Clear()
}

// SetFlowLogEnabled enables or disables per-flow logging at runtime.
func SetFlowLogEnabled(enabled bool) {
	flowLogger.SetEnabled(enabled)
}

// AutoSelectDPIForServiceJSON tests built-in ciadpi presets against serviceID ("youtube" or "discord")
// and returns the ProbeResult JSON. Stops ciadpi if no preset actually loaded data.
func AutoSelectDPIForServiceJSON(serviceID, listenAddr, cacheDir string, protector Protector) string {
	var protectFn dpi.ProtectFunc
	if protector != nil {
		protectFn = protector.Protect
	}
	if strings.TrimSpace(listenAddr) == "" {
		listenAddr = "127.0.0.1:1080"
	}
	res := dpi.AutoSelectForService(dpiEngine, listenAddr, cacheDir, serviceID, protectFn)
	data, err := json.Marshal(res)
	if err != nil {
		return `{"ok":false,"error":"marshal"}`
	}
	return string(data)
}

// DPICandidateStrategiesJSON returns raw ciadpi command-line strategies with {sni} replaced.
func DPICandidateStrategiesJSON(sni string) string {
	data, err := json.Marshal(dpi.CandidateStrategies(sni))
	if err != nil {
		return "[]"
	}
	return string(data)
}

// VerifyDPIStrategyJSON runs a single preset ID or raw ciadpi CLI args against serviceID
// ("youtube", "discord", or "all") and returns ProbeResult JSON including per-target results.
func VerifyDPIStrategyJSON(presetOrArgs, serviceID, listenAddr, cacheDir string, protector Protector) string {
	var protectFn dpi.ProtectFunc
	if protector != nil {
		protectFn = protector.Protect
	}
	if strings.TrimSpace(listenAddr) == "" {
		listenAddr = "127.0.0.1:1080"
	}
	res := dpi.VerifyPreset(dpiEngine, listenAddr, presetOrArgs, cacheDir, serviceID, protectFn)
	data, err := json.Marshal(res)
	if err != nil {
		return `{"ok":false,"error":"marshal"}`
	}
	return string(data)
}

// SelectBestAIDNSJSON probes smart DNS providers (comss, geohide, malw, bezmezhau, geodema)
// for testDomain (default chatgpt.com) and selects the first without explicit region block.
func SelectBestAIDNSJSON(testDomain string, protector Protector) string {
	mu.RLock()
	sw := aiDoH
	mu.RUnlock()
	if sw == nil {
		var pFn doh.ProtectFunc
		if protector != nil {
			pFn = protector.Protect
		}
		var err error
		sw, err = doh.NewAISwitcher(pFn)
		if err != nil {
			return `{"active":"","results":[]}`
		}
		defer sw.Stop()
	}
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	return sw.SelectBestProviderJSON(ctx, testDomain)
}

// ProbeAIHostsJSON probes key Gemini/Antigravity/AI hosts (or comma-separated hostsCSV)
// checking smart DNS substitution against 1.1.1.1 and HTTP/TLS reachability.
func ProbeAIHostsJSON(hostsCSV string, timeoutMs int, protector Protector) string {
	mu.RLock()
	sw := aiDoH
	mu.RUnlock()
	if sw == nil {
		var pFn doh.ProtectFunc
		if protector != nil {
			pFn = protector.Protect
		}
		var err error
		sw, err = doh.NewAISwitcher(pFn)
		if err != nil {
			return `{"results":[]}`
		}
		defer sw.Stop()
	}
	if timeoutMs <= 0 {
		timeoutMs = 10000
	}
	var hosts []string
	for _, h := range strings.Split(hostsCSV, ",") {
		if t := strings.TrimSpace(h); t != "" {
			hosts = append(hosts, t)
		}
	}
	ctx, cancel := context.WithTimeout(context.Background(), time.Duration(timeoutMs)*time.Millisecond)
	defer cancel()
	return sw.ProbeAIHostsJSON(ctx, hosts)
}

// ActiveAIDNSProvider returns the label of the currently active smart AI DNS provider.
func ActiveAIDNSProvider() string {
	mu.RLock()
	last := lastAIDNS
	sw := aiDoH
	mu.RUnlock()
	if last != "" {
		return last
	}
	if sw == nil {
		return ""
	}
	return sw.ActiveProviderID()
}

// SetAIConfig configures whether plain GeoHide UDP DNS is tried before DoH and the preferred AI DoH provider ID.
func SetAIConfig(plainFirst bool, preferredProviderID string) {
	pref := strings.TrimSpace(preferredProviderID)
	mu.Lock()
	if aiPlainFirst != plainFirst || aiPreferredDNS != pref {
		lastAIDNS = ""
	}
	aiPlainFirst = plainFirst
	aiPreferredDNS = pref
	sw := aiDoH
	mu.Unlock()
	if sw != nil {
		sw.SetPreferredProvider(pref)
	}
}

// ClearAIDNSCache clears cached AI DNS answers and resets the active provider label.
func ClearAIDNSCache() {
	mu.Lock()
	lastAIDNS = ""
	sw := aiDoH
	mu.Unlock()
	if sw != nil {
		sw.ClearCache()
	}
}

// CheckAWGHealth verifies both WireGuard handshake and a real HTTPS request through AWG netstack.
func CheckAWGHealth(timeoutMs int) error {
	if timeoutMs <= 0 {
		timeoutMs = 6000
	}
	ctx, cancel := context.WithTimeout(context.Background(), time.Duration(timeoutMs)*time.Millisecond)
	defer cancel()
	return tunnel.ProbeHealth(ctx)
}

// SetExternalSOCKS configures an optional user-run external SOCKS5 proxy (e.g. Aether 127.0.0.1:1819).
// mode must be "off", "ai", or "awg".
func SetExternalSOCKS(addr, mode string) {
	addr = strings.TrimSpace(addr)
	mode = strings.TrimSpace(strings.ToLower(mode))
	if mode != "ai" && mode != "awg" {
		mode = "off"
	}
	mu.Lock()
	extSocksAddr = addr
	extSocksMode = mode
	mu.Unlock()
}

// ProbeAWGTraceJSON probes the active AWG tunnel via cloudflare /cdn-cgi/trace and returns JSON {ok,ip,loc,error}.
func ProbeAWGTraceJSON(timeoutMs int) string {
	if timeoutMs <= 0 {
		timeoutMs = 5000
	}
	ctx, cancel := context.WithTimeout(context.Background(), time.Duration(timeoutMs)*time.Millisecond)
	defer cancel()
	ip, loc, err := tunnel.ProbeTrace(ctx)
	out := map[string]any{"ok": err == nil, "ip": ip, "loc": loc}
	if err != nil {
		out["error"] = err.Error()
	}
	b, _ := json.Marshal(out)
	return string(b)
}

// AWGHandshakeAgeSec returns seconds since the last completed AWG handshake (0 network traffic),
// or -1 if unavailable.
func AWGHandshakeAgeSec() int64 {
	return tunnel.LastHandshakeAgeSec()
}

// SetAWGKeepalivePaused pauses or restores the active AWG peer's persistent_keepalive_interval.
func SetAWGKeepalivePaused(paused bool) {
	tunnel.SetKeepalivePaused(paused)
}

// Stop shuts down active router, tunnels, DPI proxy, DoH, and tg-ws-proxy services and resets engine state.
func Stop() error {
	clearGitHubProbe()
	StopRouter()
	tunnel.Stop()
	StopDPI()
	StopTGWS()
	StopDoH()
	mu.Lock()
	mode = "idle"
	profile = ""
	mu.Unlock()
	return nil
}

// IsRunning reports whether the tunnel engine or unified router is currently active.
func IsRunning() bool {
	return tunnel.IsRunning() || IsRouterRunning()
}

// IsAWGRunning reports whether the AmneziaWG tunnel itself is currently active.
func IsAWGRunning() bool {
	return tunnel.IsRunning()
}

// CurrentMode returns the active routing mode name.
func CurrentMode() string {
	mu.RLock()
	defer mu.RUnlock()
	return mode
}

// CurrentProfile returns the name of the active profile, if any.
func CurrentProfile() string {
	mu.RLock()
	defer mu.RUnlock()
	return profile
}

func findProfileInZip(zipPath, profileName string) (*config.AwgConfig, error) {
	cfgs, err := config.ParseAwgZip(zipPath)
	if err != nil {
		return nil, err
	}
	if profileName == "" {
		return cfgs[0], nil
	}
	for _, cfg := range cfgs {
		if cfg.Name == profileName {
			return cfg, nil
		}
	}
	return nil, fmt.Errorf("profile %q not found in %s", profileName, zipPath)
}

func toProfileInfo(cfg *config.AwgConfig) ProfileInfo {
	routes := cfg.Peer.AllowedIPs
	if len(routes) == 0 {
		routes = []string{"0.0.0.0/0"}
	}
	ic := cfg.Interface
	ver := "WG"
	switch {
	case ic.S3 > 0 || ic.S4 > 0 || ic.I1 != "" || ic.I2 != "" || ic.I3 != "" || ic.I4 != "" || ic.I5 != "":
		ver = "AWG v2"
	case ic.Jc > 0 || ic.S1 > 0 || ic.S2 > 0 || ic.H1 != "" || ic.H2 != "":
		ver = "AWG v1"
	}
	return ProfileInfo{
		Name:       cfg.Name,
		Address:    ic.Address,
		DNS:        ic.DNS,
		MTU:        ic.MTU,
		Endpoint:   cfg.Peer.Endpoint,
		Routes:     routes,
		AwgVersion: ver,
	}
}

func marshalProfileInfo(cfg *config.AwgConfig) (string, error) {
	data, err := json.Marshal(toProfileInfo(cfg))
	if err != nil {
		return "", err
	}
	return string(data), nil
}
