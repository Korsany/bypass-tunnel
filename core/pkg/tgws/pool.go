package tgws

import (
	"sync"
	"time"
)

const (
	poolPerKey = 2
	poolMaxAge = 75 * time.Second
)

type dcKey struct {
	dcID    int
	isMedia bool
}

type pooledWS struct {
	conn    *wsConn
	created time.Time
}

type wsPool struct {
	mu        sync.Mutex
	idle      map[dcKey][]pooledWS
	refilling map[dcKey]bool
	closed    bool
}

func newWSPool() *wsPool {
	return &wsPool{
		idle:      make(map[dcKey][]pooledWS),
		refilling: make(map[dcKey]bool),
	}
}

func (p *wsPool) Get(key dcKey, dial func() (*wsConn, error)) *wsConn {
	now := time.Now()
	p.mu.Lock()
	if p.closed {
		p.mu.Unlock()
		return nil
	}
	bucket := p.idle[key]
	var got *wsConn
	for len(bucket) > 0 {
		item := bucket[0]
		bucket = bucket[1:]
		if now.Sub(item.created) < poolMaxAge && !item.conn.closed {
			got = item.conn
			break
		}
		_ = item.conn.Close()
	}
	p.idle[key] = bucket
	needRefill := len(bucket) < poolPerKey && !p.refilling[key]
	if needRefill {
		p.refilling[key] = true
	}
	p.mu.Unlock()

	if needRefill {
		go p.refill(key, dial)
	}
	return got
}

func (p *wsPool) Warmup(key dcKey, dial func() (*wsConn, error)) {
	p.mu.Lock()
	if p.closed || p.refilling[key] || len(p.idle[key]) >= poolPerKey {
		p.mu.Unlock()
		return
	}
	p.refilling[key] = true
	p.mu.Unlock()
	go p.refill(key, dial)
}

func (p *wsPool) refill(key dcKey, dial func() (*wsConn, error)) {
	defer func() {
		p.mu.Lock()
		delete(p.refilling, key)
		p.mu.Unlock()
	}()

	for range poolPerKey {
		p.mu.Lock()
		if p.closed || len(p.idle[key]) >= poolPerKey {
			p.mu.Unlock()
			return
		}
		p.mu.Unlock()

		ws, err := dial()
		if err != nil {
			return
		}

		p.mu.Lock()
		if p.closed || len(p.idle[key]) >= poolPerKey {
			p.mu.Unlock()
			_ = ws.Close()
			return
		}
		p.idle[key] = append(p.idle[key], pooledWS{conn: ws, created: time.Now()})
		p.mu.Unlock()
	}
}

func (p *wsPool) CloseAll() {
	p.mu.Lock()
	p.closed = true
	all := p.idle
	p.idle = make(map[dcKey][]pooledWS)
	p.mu.Unlock()

	for _, bucket := range all {
		for _, item := range bucket {
			_ = item.conn.Close()
		}
	}
}
