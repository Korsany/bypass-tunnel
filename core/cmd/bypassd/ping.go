//go:build !android

package main

import (
	"bytes"
	"net"
	"os/exec"
	"runtime"
	"sort"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"

	"bypass-tunnel/core"
	"bypass-tunnel/core/desktop"
)

const pingCacheTTL = 5 * time.Minute

type pingCacheEntry struct {
	ms int
	at time.Time
}

var (
	pingCacheMu sync.RWMutex
	pingCache   = map[string]pingCacheEntry{}
)

func extractHost(endpoint string) string {
	ep := strings.TrimSpace(endpoint)
	if ep == "" {
		return ""
	}
	if host, _, err := net.SplitHostPort(ep); err == nil {
		return strings.Trim(host, "[]")
	}
	return strings.Trim(ep, "[]")
}

func getCachedPing(host string) (int, bool) {
	if host == "" {
		return 0, false
	}
	pingCacheMu.RLock()
	entry, ok := pingCache[host]
	pingCacheMu.RUnlock()
	if !ok || time.Since(entry.at) > pingCacheTTL {
		return 0, false
	}
	return entry.ms, true
}

func setCachedPing(host string, ms int) {
	if host == "" {
		return
	}
	pingCacheMu.Lock()
	pingCache[host] = pingCacheEntry{ms: ms, at: time.Now()}
	pingCacheMu.Unlock()
}

func parsePingMs(output string) int {
	lower := strings.ToLower(output)
	if strings.Contains(lower, "time<1ms") || strings.Contains(lower, "время<1мс") {
		return 1
	}
	for _, key := range []string{"time=", "время="} {
		idx := strings.Index(lower, key)
		if idx < 0 {
			continue
		}
		rest := lower[idx+len(key):]
		var buf strings.Builder
		for _, r := range rest {
			if (r >= '0' && r <= '9') || r == '.' {
				buf.WriteRune(r)
			} else {
				break
			}
		}
		if buf.Len() > 0 {
			if v, err := strconv.ParseFloat(buf.String(), 64); err == nil {
				ms := int(v + 0.5)
				if ms < 1 {
					ms = 1
				}
				return ms
			}
		}
	}
	return -1
}

func probeHostPing(host string, protector core.Protector) int {
	if host == "" {
		return -1
	}
	var cmd *exec.Cmd
	if runtime.GOOS == "windows" {
		cmd = exec.Command("ping", "-n", "1", "-w", "1000", host)
	} else {
		args := []string{"-c", "1", "-W", "1", "-n"}
		if protector != nil {
			if mark := desktop.BypassMark(); mark > 0 {
				args = append(args, "-m", strconv.Itoa(mark))
			}
		}
		args = append(args, host)
		cmd = exec.Command("ping", args...)
	}
	hideWindow(cmd)
	var out bytes.Buffer
	cmd.Stdout = &out
	cmd.Stderr = &out
	if err := cmd.Run(); err == nil {
		if ms := parsePingMs(out.String()); ms > 0 {
			return ms
		}
	}
	// Fallback when ICMP is blocked: measure TCP handshake to :443 through the TUN-bypass protector.
	dialer := net.Dialer{Timeout: 1000 * time.Millisecond}
	if protector != nil {
		dialer.Control = func(network, address string, c syscall.RawConn) error {
			_ = c.Control(func(fd uintptr) {
				protector.Protect(int(fd))
			})
			return nil
		}
	}
	start := time.Now()
	conn, err := dialer.Dial("tcp", net.JoinHostPort(host, "443"))
	if err == nil {
		_ = conn.Close()
		ms := int(time.Since(start).Milliseconds())
		if ms < 1 {
			ms = 1
		}
		return ms
	}
	return -1
}

func applyCachedPings(profiles []ProfileMeta) []ProfileMeta {
	for i := range profiles {
		host := extractHost(profiles[i].Endpoint)
		if ms, ok := getCachedPing(host); ok {
			profiles[i].PingMs = ms
		}
	}
	return profiles
}

func measureProfilePings(profiles []ProfileMeta, force bool, protector core.Protector) []ProfileMeta {
	hosts := map[string]struct{}{}
	for i := range profiles {
		host := extractHost(profiles[i].Endpoint)
		if host == "" {
			profiles[i].PingMs = -1
			continue
		}
		if !force {
			if ms, ok := getCachedPing(host); ok {
				profiles[i].PingMs = ms
				continue
			}
		}
		hosts[host] = struct{}{}
	}

	if len(hosts) > 0 {
		jobs := make(chan string, len(hosts))
		for h := range hosts {
			jobs <- h
		}
		close(jobs)

		workers := 12
		if len(hosts) < workers {
			workers = len(hosts)
		}
		var wg sync.WaitGroup
		wg.Add(workers)
		for i := 0; i < workers; i++ {
			go func() {
				defer wg.Done()
				for h := range jobs {
					setCachedPing(h, probeHostPing(h, protector))
				}
			}()
		}
		wg.Wait()
	}

	return applyCachedPings(profiles)
}

func sortProfilesByPing(profiles []ProfileMeta) []ProfileMeta {
	out := make([]ProfileMeta, len(profiles))
	copy(out, profiles)
	rank := func(ms int) int {
		switch {
		case ms > 0:
			return 0
		case ms == 0:
			return 1
		default:
			return 2
		}
	}
	sort.Slice(out, func(i, j int) bool {
		ri, rj := rank(out[i].PingMs), rank(out[j].PingMs)
		if ri != rj {
			return ri < rj
		}
		if ri == 0 && out[i].PingMs != out[j].PingMs {
			return out[i].PingMs < out[j].PingMs
		}
		return out[i].Name < out[j].Name
	})
	return out
}
