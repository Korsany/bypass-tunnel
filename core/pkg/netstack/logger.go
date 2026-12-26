package netstack

import (
	"encoding/json"
	"sync"
	"sync/atomic"
	"time"
)

// FlowLogEntry describes the routing decision for a single connection or DNS query.
type FlowLogEntry struct {
	Timestamp string `json:"ts"`
	Proto     string `json:"proto"`  // "tcp", "udp", "dns"
	App       string `json:"app"`    // package name or "uid:N" if unknown
	Domain    string `json:"domain"` // sniffed SNI / DNS name
	Dst       string `json:"dst"`    // ip:port
	Route     string `json:"route"`  // "direct", "dpi", "awg", "block", "doh"
	Reason    string `json:"reason"` // e.g. "ai", "blacklist", "youtube", "quic-drop", "default"
}

// FlowLogger stores the most recent routing decisions in a bounded ring buffer.
// Disabled by default to avoid per-flow allocations and locks in the background.
type FlowLogger struct {
	enabled atomic.Bool
	mu      sync.RWMutex
	entries []FlowLogEntry
	max     int
}

// NewFlowLogger creates a ring buffer retaining at most max entries.
func NewFlowLogger(max int) *FlowLogger {
	if max <= 0 {
		max = 200
	}
	return &FlowLogger{
		entries: make([]FlowLogEntry, 0, max),
		max:     max,
	}
}

// SetEnabled turns flow logging on or off at runtime.
func (l *FlowLogger) SetEnabled(enabled bool) {
	l.enabled.Store(enabled)
}

// IsEnabled reports whether flow logging is currently active.
func (l *FlowLogger) IsEnabled() bool {
	return l.enabled.Load()
}

// Add appends a new flow decision to the ring buffer when logging is enabled.
func (l *FlowLogger) Add(proto, app, domain, dst, route, reason string) {
	if !l.enabled.Load() {
		return
	}
	entry := FlowLogEntry{
		Timestamp: time.Now().Format("15:04:05"),
		Proto:     proto,
		App:       app,
		Domain:    domain,
		Dst:       dst,
		Route:     route,
		Reason:    reason,
	}
	l.mu.Lock()
	if len(l.entries) >= l.max {
		copy(l.entries, l.entries[1:])
		l.entries[len(l.entries)-1] = entry
	} else {
		l.entries = append(l.entries, entry)
	}
	l.mu.Unlock()
}

// Clear empties the log buffer.
func (l *FlowLogger) Clear() {
	l.mu.Lock()
	l.entries = l.entries[:0]
	l.mu.Unlock()
}

// Entries returns a snapshot copy of the logged entries (newest last).
func (l *FlowLogger) Entries() []FlowLogEntry {
	l.mu.RLock()
	defer l.mu.RUnlock()
	out := make([]FlowLogEntry, len(l.entries))
	copy(out, l.entries)
	return out
}

// JSON returns all entries serialized as a JSON array (newest first).
func (l *FlowLogger) JSON() string {
	entries := l.Entries()
	for i, j := 0, len(entries)-1; i < j; i, j = i+1, j-1 {
		entries[i], entries[j] = entries[j], entries[i]
	}
	data, err := json.Marshal(entries)
	if err != nil {
		return "[]"
	}
	return string(data)
}
