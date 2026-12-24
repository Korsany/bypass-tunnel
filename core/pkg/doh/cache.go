package doh

import (
	"sync"
	"time"
)

type cacheKey struct {
	name  string
	qtype uint16
	qcls  uint16
}

type cacheEntry struct {
	expires time.Time
	payload []byte
}

type dnsCache struct {
	mu       sync.Mutex
	maxItems int
	items    map[cacheKey]cacheEntry
}

func newDNSCache(maxItems int) *dnsCache {
	if maxItems <= 0 {
		maxItems = 4096
	}
	return &dnsCache{
		maxItems: maxItems,
		items:    make(map[cacheKey]cacheEntry, 256),
	}
}

func (c *dnsCache) get(k cacheKey) []byte {
	now := time.Now()
	c.mu.Lock()
	defer c.mu.Unlock()
	entry, ok := c.items[k]
	if !ok {
		return nil
	}
	if !entry.expires.After(now) {
		delete(c.items, k)
		return nil
	}
	out := make([]byte, len(entry.payload))
	copy(out, entry.payload)
	return out
}

func (c *dnsCache) put(k cacheKey, payload []byte, ttl time.Duration) {
	if ttl <= 0 {
		return
	}
	cp := make([]byte, len(payload))
	copy(cp, payload)

	now := time.Now()
	c.mu.Lock()
	defer c.mu.Unlock()
	if len(c.items) >= c.maxItems {
		for ek, ev := range c.items {
			if !ev.expires.After(now) {
				delete(c.items, ek)
			}
		}
		if len(c.items) >= c.maxItems {
			for ek := range c.items {
				delete(c.items, ek)
				break
			}
		}
	}
	c.items[k] = cacheEntry{
		expires: now.Add(ttl),
		payload: cp,
	}
}

func (c *dnsCache) clear() {
	c.mu.Lock()
	clear(c.items)
	c.mu.Unlock()
}

