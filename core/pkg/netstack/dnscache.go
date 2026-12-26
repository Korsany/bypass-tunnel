package netstack

import (
	"encoding/binary"
	"net/netip"
	"strings"
	"sync"
	"time"
)

type dnsCacheEntry struct {
	domain  string
	expires time.Time
}

type respCacheEntry struct {
	payload []byte
	expires time.Time
}

// ReverseDNSCache maps resolved IP addresses back to the queried hostname,
// caches DNS wire responses to prevent duplicate upstream bursts,
// and tracks domains whose smart AI DNS resolution recently failed.
type ReverseDNSCache struct {
	mu              sync.RWMutex
	entries         map[netip.Addr]dnsCacheEntry
	aiFailed        map[string]time.Time
	supercellFailed map[string]time.Time
	respCache       map[string]respCacheEntry
}

// NewReverseDNSCache creates an empty reverse DNS cache.
func NewReverseDNSCache() *ReverseDNSCache {
	return &ReverseDNSCache{
		entries:         make(map[netip.Addr]dnsCacheEntry, 256),
		aiFailed:        make(map[string]time.Time, 32),
		supercellFailed: make(map[string]time.Time, 16),
		respCache:       make(map[string]respCacheEntry, 256),
	}
}

// GetDNSResponse returns a cached DNS wire reply with the transaction ID rewritten to match query.
func (c *ReverseDNSCache) GetDNSResponse(query []byte) []byte {
	key := dnsQuestionKey(query)
	if key == "" {
		return nil
	}
	c.mu.RLock()
	e, ok := c.respCache[key]
	c.mu.RUnlock()
	if !ok || time.Now().After(e.expires) || len(e.payload) < 12 {
		return nil
	}
	out := make([]byte, len(e.payload))
	copy(out, e.payload)
	out[0] = query[0]
	out[1] = query[1]
	return out
}

// PutDNSResponse stores a DNS wire reply for ttl (clamped to 15s..120s).
func (c *ReverseDNSCache) PutDNSResponse(query, resp []byte, ttl time.Duration) {
	key := dnsQuestionKey(query)
	if key == "" || len(resp) < 12 {
		return
	}
	if ttl < 15*time.Second {
		ttl = 15 * time.Second
	}
	if ttl > 120*time.Second {
		ttl = 120 * time.Second
	}
	cp := make([]byte, len(resp))
	copy(cp, resp)
	c.mu.Lock()
	if len(c.respCache) > 1024 {
		now := time.Now()
		for k, v := range c.respCache {
			if now.After(v.expires) {
				delete(c.respCache, k)
			}
		}
	}
	c.respCache[key] = respCacheEntry{payload: cp, expires: time.Now().Add(ttl)}
	c.mu.Unlock()
}

func dnsQuestionKey(pkt []byte) string {
	if len(pkt) < 12 || binary.BigEndian.Uint16(pkt[4:6]) == 0 {
		return ""
	}
	name, next, ok := readDNSName(pkt, 12)
	if !ok || next+4 > len(pkt) {
		return ""
	}
	qtype := binary.BigEndian.Uint16(pkt[next : next+2])
	return strings.ToLower(strings.TrimSuffix(name, ".")) + ":" + string(byte(qtype>>8)) + string(byte(qtype&0xff))
}

// MarkAIFailed records that smart AI DNS failed for domain for the given TTL.
func (c *ReverseDNSCache) MarkAIFailed(domain string, ttl time.Duration) {
	d := strings.ToLower(strings.TrimSuffix(strings.TrimSpace(domain), "."))
	if d == "" {
		return
	}
	if ttl <= 0 {
		ttl = 60 * time.Second
	}
	c.mu.Lock()
	c.aiFailed[d] = time.Now().Add(ttl)
	c.mu.Unlock()
}

// ClearAIFailed clears any prior AI DNS failure marker for domain.
func (c *ReverseDNSCache) ClearAIFailed(domain string) {
	d := strings.ToLower(strings.TrimSuffix(strings.TrimSpace(domain), "."))
	if d == "" {
		return
	}
	c.mu.Lock()
	delete(c.aiFailed, d)
	c.mu.Unlock()
}

// IsAIFailed reports whether domain recently failed smart AI DNS resolution.
func (c *ReverseDNSCache) IsAIFailed(domain string) bool {
	d := strings.ToLower(strings.TrimSuffix(strings.TrimSpace(domain), "."))
	if d == "" {
		return false
	}
	c.mu.RLock()
	exp, ok := c.aiFailed[d]
	c.mu.RUnlock()
	return ok && time.Now().Before(exp)
}

// MarkSupercellFailed records that Null's Proxy DNS failed for domain for the given TTL.
func (c *ReverseDNSCache) MarkSupercellFailed(domain string, ttl time.Duration) {
	d := strings.ToLower(strings.TrimSuffix(strings.TrimSpace(domain), "."))
	if d == "" {
		return
	}
	if ttl <= 0 {
		ttl = 60 * time.Second
	}
	c.mu.Lock()
	c.supercellFailed[d] = time.Now().Add(ttl)
	c.mu.Unlock()
}

// ClearSupercellFailed clears any prior Null's Proxy DNS failure marker for domain.
func (c *ReverseDNSCache) ClearSupercellFailed(domain string) {
	d := strings.ToLower(strings.TrimSuffix(strings.TrimSpace(domain), "."))
	if d == "" {
		return
	}
	c.mu.Lock()
	delete(c.supercellFailed, d)
	c.mu.Unlock()
}

// IsSupercellFailed reports whether domain recently failed Null's Proxy DNS resolution.
func (c *ReverseDNSCache) IsSupercellFailed(domain string) bool {
	d := strings.ToLower(strings.TrimSuffix(strings.TrimSpace(domain), "."))
	if d == "" {
		return false
	}
	c.mu.RLock()
	exp, ok := c.supercellFailed[d]
	c.mu.RUnlock()
	return ok && time.Now().Before(exp)
}

// Record stores an IP -> domain mapping for ttl duration.
func (c *ReverseDNSCache) Record(ip netip.Addr, domain string, ttl time.Duration) {
	if !ip.IsValid() || domain == "" {
		return
	}
	ip = ip.Unmap()
	d := strings.ToLower(strings.TrimSuffix(strings.TrimSpace(domain), "."))
	if d == "" {
		return
	}
	if ttl < 30*time.Second {
		ttl = 30 * time.Second
	}
	if ttl > 10*time.Minute {
		ttl = 10 * time.Minute
	}
	c.mu.Lock()
	c.entries[ip] = dnsCacheEntry{
		domain:  d,
		expires: time.Now().Add(ttl),
	}
	// Light periodic cleanup if cache grows large.
	if len(c.entries) > 2048 {
		now := time.Now()
		for k, v := range c.entries {
			if now.After(v.expires) {
				delete(c.entries, k)
			}
		}
	}
	c.mu.Unlock()
}

// Lookup returns the cached domain for ip, if present and unexpired.
func (c *ReverseDNSCache) Lookup(ip netip.Addr) string {
	if !ip.IsValid() {
		return ""
	}
	ip = ip.Unmap()
	c.mu.RLock()
	e, ok := c.entries[ip]
	c.mu.RUnlock()
	if !ok || time.Now().After(e.expires) {
		return ""
	}
	return e.domain
}

// ParseDNSQueryDomain extracts the first question hostname from a raw DNS wire packet.
func ParseDNSQueryDomain(pkt []byte) string {
	if len(pkt) < 12 {
		return ""
	}
	qdCount := binary.BigEndian.Uint16(pkt[4:6])
	if qdCount == 0 {
		return ""
	}
	name, _, ok := readDNSName(pkt, 12)
	if !ok {
		return ""
	}
	return strings.ToLower(strings.TrimSuffix(name, "."))
}

// RecordDNSResponse parses A/AAAA answers from a raw DNS response and stores IP->domain mappings.
func (c *ReverseDNSCache) RecordDNSResponse(pkt []byte) string {
	if len(pkt) < 12 {
		return ""
	}
	qdCount := int(binary.BigEndian.Uint16(pkt[4:6]))
	anCount := int(binary.BigEndian.Uint16(pkt[6:8]))
	if qdCount == 0 {
		return ""
	}
	off := 12
	queryDomain := ""
	for i := 0; i < qdCount; i++ {
		name, next, ok := readDNSName(pkt, off)
		if !ok || next+4 > len(pkt) {
			return queryDomain
		}
		if i == 0 {
			queryDomain = strings.ToLower(strings.TrimSuffix(name, "."))
		}
		off = next + 4 // qtype(2) + qclass(2)
	}

	for i := 0; i < anCount; i++ {
		name, next, ok := readDNSName(pkt, off)
		if !ok || next+10 > len(pkt) {
			break
		}
		rtype := binary.BigEndian.Uint16(pkt[next : next+2])
		ttlSec := binary.BigEndian.Uint32(pkt[next+4 : next+8])
		rdLen := int(binary.BigEndian.Uint16(pkt[next+8 : next+10]))
		rdataStart := next + 10
		rdataEnd := rdataStart + rdLen
		if rdataEnd > len(pkt) {
			break
		}
		domain := strings.ToLower(strings.TrimSuffix(name, "."))
		if domain == "" {
			domain = queryDomain
		}
		ttl := time.Duration(ttlSec) * time.Second
		if rtype == 1 && rdLen == 4 { // A
			if ip, ok := netip.AddrFromSlice(pkt[rdataStart:rdataEnd]); ok {
				c.Record(ip, queryDomain, ttl)
				if domain != queryDomain {
					c.Record(ip, domain, ttl)
				}
			}
		} else if rtype == 28 && rdLen == 16 { // AAAA
			if ip, ok := netip.AddrFromSlice(pkt[rdataStart:rdataEnd]); ok {
				c.Record(ip, queryDomain, ttl)
				if domain != queryDomain {
					c.Record(ip, domain, ttl)
				}
			}
		}
		off = rdataEnd
	}
	return queryDomain
}

func readDNSName(pkt []byte, off int) (string, int, bool) {
	var labels []string
	origNext := -1
	jumps := 0
	for {
		if off >= len(pkt) {
			return "", 0, false
		}
		l := int(pkt[off])
		if l == 0 {
			if origNext < 0 {
				origNext = off + 1
			}
			break
		}
		// Compression pointer: 11xxxxxx
		if l&0xC0 == 0xC0 {
			if off+1 >= len(pkt) {
				return "", 0, false
			}
			ptr := int(binary.BigEndian.Uint16(pkt[off:off+2]) & 0x3FFF)
			if origNext < 0 {
				origNext = off + 2
			}
			off = ptr
			jumps++
			if jumps > 16 {
				return "", 0, false
			}
			continue
		}
		off++
		if off+l > len(pkt) {
			return "", 0, false
		}
		labels = append(labels, string(pkt[off:off+l]))
		off += l
	}
	return strings.Join(labels, "."), origNext, true
}
