package doh

import (
	"crypto/rand"
	"encoding/binary"
	"errors"
	"net"
	"strings"
)

const (
	typeA     uint16 = 1
	typeCNAME uint16 = 5
	typeAAAA  uint16 = 28
	classIN   uint16 = 1
)

type question struct {
	name  string
	qtype uint16
	qcls  uint16
	end   int
}

func readName(data []byte, off int) (string, int, error) {
	var labels []string
	jumped := false
	end := off
	seen := 0
	for {
		if off >= len(data) {
			return "", 0, errors.New("truncated DNS name")
		}
		l := int(data[off])
		if l == 0 {
			off++
			if !jumped {
				end = off
			}
			break
		}
		if l&0xC0 == 0xC0 {
			if off+1 >= len(data) {
				return "", 0, errors.New("truncated DNS pointer")
			}
			ptr := int(binary.BigEndian.Uint16(data[off:off+2]) & 0x3FFF)
			if !jumped {
				end = off + 2
				jumped = true
			}
			off = ptr
			seen++
			if seen > 32 {
				return "", 0, errors.New("DNS pointer loop")
			}
			continue
		}
		off++
		if off+l > len(data) {
			return "", 0, errors.New("truncated DNS label")
		}
		labels = append(labels, string(data[off:off+l]))
		off += l
		if !jumped {
			end = off
		}
	}
	return strings.ToLower(strings.Join(labels, ".")), end, nil
}

func parseQuestion(query []byte) (question, error) {
	if len(query) < 12 {
		return question{}, errors.New("short DNS query")
	}
	name, off, err := readName(query, 12)
	if err != nil {
		return question{}, err
	}
	if off+4 > len(query) {
		return question{}, errors.New("short DNS question")
	}
	return question{
		name:  name,
		qtype: binary.BigEndian.Uint16(query[off : off+2]),
		qcls:  binary.BigEndian.Uint16(query[off+2 : off+4]),
		end:   off + 4,
	}, nil
}

func minTTL(resp []byte) int {
	if len(resp) < 12 {
		return 0
	}
	qdcount := int(binary.BigEndian.Uint16(resp[4:6]))
	ancount := int(binary.BigEndian.Uint16(resp[6:8]))
	off := 12
	for range qdcount {
		_, next, err := readName(resp, off)
		if err != nil || next+4 > len(resp) {
			return 0
		}
		off = next + 4
	}
	best := 0
	for range ancount {
		_, next, err := readName(resp, off)
		if err != nil || next+10 > len(resp) {
			break
		}
		ttl := int(binary.BigEndian.Uint32(resp[next+4 : next+8]))
		rdlen := int(binary.BigEndian.Uint16(resp[next+8 : next+10]))
		off = next + 10 + rdlen
		if best == 0 || ttl < best {
			best = ttl
		}
	}
	return best
}

func rcode(resp []byte) int {
	if len(resp) < 4 {
		return -1
	}
	return int(resp[3] & 0x0F)
}

func cnameOnlyMiss(resp []byte, qtype uint16) bool {
	if (qtype != typeA && qtype != typeAAAA) || rcode(resp) != 0 || len(resp) < 12 {
		return false
	}
	qdcount := int(binary.BigEndian.Uint16(resp[4:6]))
	ancount := int(binary.BigEndian.Uint16(resp[6:8]))
	off := 12
	for range qdcount {
		_, next, err := readName(resp, off)
		if err != nil || next+4 > len(resp) {
			return false
		}
		off = next + 4
	}
	hasCNAME := false
	hasTarget := false
	for range ancount {
		_, next, err := readName(resp, off)
		if err != nil || next+10 > len(resp) {
			break
		}
		rtype := binary.BigEndian.Uint16(resp[next : next+2])
		rdlen := int(binary.BigEndian.Uint16(resp[next+8 : next+10]))
		off = next + 10 + rdlen
		if rtype == typeCNAME {
			hasCNAME = true
		} else if rtype == qtype {
			hasTarget = true
		}
	}
	return hasCNAME && !hasTarget
}

func extractIPv4Answers(resp []byte) []string {
	if len(resp) < 12 || rcode(resp) != 0 {
		return nil
	}
	qdcount := int(binary.BigEndian.Uint16(resp[4:6]))
	ancount := int(binary.BigEndian.Uint16(resp[6:8]))
	off := 12
	for range qdcount {
		_, next, err := readName(resp, off)
		if err != nil || next+4 > len(resp) {
			return nil
		}
		off = next + 4
	}
	var out []string
	for range ancount {
		_, next, err := readName(resp, off)
		if err != nil || next+10 > len(resp) {
			break
		}
		rtype := binary.BigEndian.Uint16(resp[next : next+2])
		rdlen := int(binary.BigEndian.Uint16(resp[next+8 : next+10]))
		rdataOff := next + 10
		if rdataOff+rdlen > len(resp) {
			break
		}
		if rtype == typeA && rdlen == 4 {
			out = append(out, net.IP(resp[rdataOff:rdataOff+4]).String())
		}
		off = rdataOff + rdlen
	}
	return out
}

func servfail(query []byte) []byte {
	if len(query) < 12 {
		return nil
	}
	out := make([]byte, len(query))
	copy(out, query)
	binary.BigEndian.PutUint16(out[2:4], 0x8000|0x0080|2)
	clear(out[6:12])
	return out
}

func emptyAnswer(query []byte, qend int) []byte {
	if len(query) < 12 || qend > len(query) {
		return nil
	}
	out := make([]byte, qend)
	copy(out[:2], query[:2])
	binary.BigEndian.PutUint16(out[2:4], 0x8000|0x0080)
	binary.BigEndian.PutUint16(out[4:6], 1)
	copy(out[12:qend], query[12:qend])
	return out
}

func buildAQuery(host string) []byte {
	var id [2]byte
	_, _ = rand.Read(id[:])
	out := make([]byte, 0, 12+len(host)+6)
	out = append(out, id[0], id[1], 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00)
	for _, label := range strings.Split(strings.TrimSuffix(host, "."), ".") {
		if label == "" || len(label) > 63 {
			continue
		}
		out = append(out, byte(len(label)))
		out = append(out, label...)
	}
	out = append(out, 0x00, 0x00, byte(typeA), 0x00, byte(classIN))
	return out
}

func extractFirstIPv4(resp []byte) string {
	if len(resp) < 12 || rcode(resp) != 0 {
		return ""
	}
	qdcount := int(binary.BigEndian.Uint16(resp[4:6]))
	ancount := int(binary.BigEndian.Uint16(resp[6:8]))
	off := 12
	for range qdcount {
		_, next, err := readName(resp, off)
		if err != nil || next+4 > len(resp) {
			return ""
		}
		off = next + 4
	}
	for range ancount {
		_, next, err := readName(resp, off)
		if err != nil || next+10 > len(resp) {
			return ""
		}
		rtype := binary.BigEndian.Uint16(resp[next : next+2])
		rdlen := int(binary.BigEndian.Uint16(resp[next+8 : next+10]))
		dataOff := next + 10
		if dataOff+rdlen > len(resp) {
			return ""
		}
		if rtype == typeA && rdlen == 4 {
			return net.IP(resp[dataOff : dataOff+4]).String()
		}
		off = dataOff + rdlen
	}
	return ""
}
