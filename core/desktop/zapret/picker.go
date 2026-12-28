//go:build !android

package zapret

import (
	"context"
	"crypto/tls"
	"errors"
	"io"
	"net"
	"net/http"
	"sort"
	"sync"
	"time"
)

// Probe is a download that must deliver MinBytes.
type Probe struct {
	URL      string
	MinBytes int64
}

// Choice is the outcome for one group. Strategy is nil when nothing has to be done
// (Direct) or when nothing helped.
type Choice struct {
	Group    string    `json:"group"`
	Strategy *Strategy `json:"strategy,omitempty"`
	Direct   bool      `json:"direct,omitempty"`
	Millis   int64     `json:"ms,omitempty"`
}

// Picker finds the best strategy per group on the current network.
type Picker struct {
	Dir      string
	Groups   []Group
	Catalog  []Strategy
	Timeout  time.Duration
	Retests  int
	TLS      *tls.Config // tests only
	Dial     string      // tests only: connect here instead of resolving
	Progress func(string)
}

// fetch runs all probes of a group through the slot's strategy and returns the total time.
func (p *Picker) fetch(ctx context.Context, slot int, g Group) (time.Duration, bool) {
	dialer := &net.Dialer{Timeout: p.Timeout}
	if slot >= 0 {
		dialer.Control = markSocket(slot)
	}
	transport := &http.Transport{
		DisableKeepAlives: true, // every probe needs its own ClientHello
		TLSClientConfig:   p.TLS,
		ForceAttemptHTTP2: true,
		DialContext: func(ctx context.Context, network, addr string) (net.Conn, error) {
			if p.Dial != "" {
				addr = p.Dial
			}
			return dialer.DialContext(ctx, "tcp4", addr)
		},
	}
	defer transport.CloseIdleConnections()
	client := &http.Client{Transport: transport, Timeout: p.Timeout}
	begin := time.Now()
	for _, probe := range g.Probes {
		req, err := http.NewRequestWithContext(ctx, http.MethodGet, probe.URL, nil)
		if err != nil {
			return 0, false
		}
		req.Header.Set("User-Agent", "Mozilla/5.0")
		resp, err := client.Do(req)
		if err != nil {
			return 0, false
		}
		n, _ := io.Copy(io.Discard, io.LimitReader(resp.Body, 96<<10))
		_ = resp.Body.Close()
		if resp.StatusCode >= 400 || n < probe.MinBytes {
			return 0, false
		}
	}
	return time.Since(begin), true
}

type result struct {
	index int // position in the catalog
	times []time.Duration
}

// try probes one strategy for the given groups; slot selects queue and mark.
func (p *Picker) try(ctx context.Context, slot int, s Strategy, groups []Group) (map[string]time.Duration, error) {
	undo, extra, err := intercept(slot, true)
	if err != nil {
		return nil, err
	}
	defer undo()
	proc, err := start(p.Dir, append(extra, arguments(p.Dir, []Profile{{Strategy: s}})...))
	if err != nil {
		return nil, err
	}
	defer proc.stop()
	ok := map[string]time.Duration{}
	var mu sync.Mutex
	var wg sync.WaitGroup
	for _, g := range groups {
		wg.Add(1)
		go func(g Group) {
			defer wg.Done()
			if d, good := p.fetch(ctx, slot, g); good {
				mu.Lock()
				ok[g.ID] = d
				mu.Unlock()
			}
		}(g)
	}
	wg.Wait()
	return ok, nil
}

// batch probes several strategies at once.
func (p *Picker) batch(ctx context.Context, idx []int, groups []Group, found map[string]map[int]*result) error {
	var mu sync.Mutex
	var wg sync.WaitGroup
	var failures []error
	slots := make(chan int, Parallel)
	for i := range Parallel {
		slots <- i
	}
	for _, i := range idx {
		slot := <-slots
		wg.Add(1)
		go func(i int) {
			defer wg.Done()
			defer func() { slots <- slot }()
			ok, err := p.try(ctx, slot, p.Catalog[i], groups)
			mu.Lock()
			defer mu.Unlock()
			if err != nil {
				failures = append(failures, err)
				return
			}
			for g, d := range ok {
				r := found[g][i]
				if r == nil {
					r = &result{index: i}
					found[g][i] = r
				}
				r.times = append(r.times, d)
			}
		}(i)
	}
	wg.Wait()
	if len(failures) == len(idx) && len(idx) > 0 {
		return failures[0]
	}
	return nil
}

func median(t []time.Duration) time.Duration {
	sort.Slice(t, func(a, b int) bool { return t[a] < t[b] })
	return t[len(t)/2]
}

// ranked sorts by successes, then speed (in 100 ms steps), then catalog order.
func ranked(m map[int]*result) []*result {
	out := make([]*result, 0, len(m))
	for _, r := range m {
		out = append(out, r)
	}
	sort.Slice(out, func(a, b int) bool {
		x, y := out[a], out[b]
		if len(x.times) != len(y.times) {
			return len(x.times) > len(y.times)
		}
		if bx, by := median(x.times)/(100*time.Millisecond), median(y.times)/(100*time.Millisecond); bx != by {
			return bx < by
		}
		return x.index < y.index
	})
	return out
}

// Pick: 1) groups that work untouched are left alone; 2) the catalog is screened in parallel
// until every other group has a few candidates; 3) the candidates are retested for stability.
func (p *Picker) Pick(ctx context.Context) ([]Choice, error) {
	say := p.Progress
	if say == nil {
		say = func(string) {}
	}
	choices := []Choice{}
	var blocked []Group
	say("Проверяю, что открывается без обхода")
	for _, g := range p.Groups {
		if d, ok := p.fetch(ctx, -1, g); ok {
			choices = append(choices, Choice{Group: g.ID, Direct: true, Millis: d.Milliseconds()})
		} else {
			blocked = append(blocked, g)
		}
	}
	if len(blocked) == 0 {
		return choices, nil
	}
	found := map[string]map[int]*result{}
	for _, g := range blocked {
		found[g.ID] = map[int]*result{}
	}
	for from := 0; from < len(p.Catalog); from += Parallel {
		if ctx.Err() != nil {
			return nil, ctx.Err()
		}
		to := min(from+Parallel, len(p.Catalog))
		say("Стратегии " + itoa(from+1) + "–" + itoa(to) + " из " + itoa(len(p.Catalog)))
		idx := []int{}
		for i := from; i < to; i++ {
			idx = append(idx, i)
		}
		if err := p.batch(ctx, idx, blocked, found); err != nil {
			return nil, err
		}
		enough := true
		for _, g := range blocked {
			enough = enough && len(found[g.ID]) >= 3
		}
		if enough {
			break
		}
	}
	for _, g := range blocked {
		top := ranked(found[g.ID])
		if len(top) > 6 {
			top = top[:6]
		}
		idx := []int{}
		for _, r := range top {
			idx = append(idx, r.index)
		}
		say("Перепроверяю лучшие для " + g.ID)
		for range p.Retests {
			if err := p.batch(ctx, idx, []Group{g}, found); err != nil {
				return nil, err
			}
		}
		c := Choice{Group: g.ID}
		// A winner has to pass most attempts, one lucky hit is not enough.
		if best := ranked(found[g.ID]); len(best) > 0 && 3*len(best[0].times) >= 2*(1+p.Retests) {
			s := p.Catalog[best[0].index]
			c.Strategy, c.Millis = &s, median(best[0].times).Milliseconds()
		}
		choices = append(choices, c)
	}
	if ctx.Err() != nil {
		return nil, ctx.Err()
	}
	return choices, nil
}

// Profiles turns the picker's choices into what Run needs.
func Profiles(choices []Choice) ([]Profile, error) {
	var out []Profile
	for _, c := range choices {
		for _, g := range Groups {
			if g.ID == c.Group && c.Strategy != nil {
				out = append(out, Profile{g.Domains, *c.Strategy})
			}
		}
	}
	if len(out) == 0 {
		return nil, errors.New("обход не нужен или рабочая стратегия не найдена: запусти подбор заново")
	}
	return out, nil
}
