package netstack

import (
	"encoding/json"
	"net"
	"sort"
	"sync"
	"sync/atomic"
)

type trafficKey struct{ app, route string }

type trafficCount struct{ up, down atomic.Int64 }

// traffic counts bytes per app and route while the router runs. No timers, nothing on disk.
type traffic struct {
	mu sync.Mutex
	m  map[trafficKey]*trafficCount
}

// TrafficRow is one line of TrafficJSON.
type TrafficRow struct {
	App   string `json:"app"`
	Route string `json:"route"`
	Up    int64  `json:"up"`
	Down  int64  `json:"down"`
}

func (t *traffic) counter(app, route string) *trafficCount {
	t.mu.Lock()
	defer t.mu.Unlock()
	if t.m == nil {
		t.m = map[trafficKey]*trafficCount{}
	}
	k := trafficKey{app, route}
	c := t.m[k]
	if c == nil {
		c = &trafficCount{}
		t.m[k] = c
	}
	return c
}

// countedConn wraps the app side of a flow: what is read from it goes up, what is written comes down.
type countedConn struct {
	net.Conn
	c *trafficCount
}

func (c countedConn) Read(p []byte) (int, error) {
	n, err := c.Conn.Read(p)
	c.c.up.Add(int64(n))
	return n, err
}

func (c countedConn) Write(p []byte) (int, error) {
	n, err := c.Conn.Write(p)
	c.c.down.Add(int64(n))
	return n, err
}

// CloseWrite keeps TCP half-close working through the wrapper.
func (c countedConn) CloseWrite() error {
	if cw, ok := c.Conn.(interface{ CloseWrite() error }); ok {
		return cw.CloseWrite()
	}
	return nil
}

// TrafficJSON lists the counters, biggest first.
func (e *Engine) TrafficJSON() string {
	e.traffic.mu.Lock()
	rows := make([]TrafficRow, 0, len(e.traffic.m))
	for k, c := range e.traffic.m {
		rows = append(rows, TrafficRow{k.app, k.route, c.up.Load(), c.down.Load()})
	}
	e.traffic.mu.Unlock()
	sort.Slice(rows, func(a, b int) bool { return rows[a].Up+rows[a].Down > rows[b].Up+rows[b].Down })
	b, _ := json.Marshal(rows)
	return string(b)
}
