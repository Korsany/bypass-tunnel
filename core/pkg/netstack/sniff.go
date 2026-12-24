package netstack

import (
	"bytes"
	"encoding/binary"
	"strings"
)

// SniffHost attempts to extract the target hostname from the first bytes of a TCP stream
// (TLS ClientHello SNI or HTTP/1.x Host header).
func SniffHost(data []byte) string {
	if len(data) == 0 {
		return ""
	}
	if sni := sniffTLS(data); sni != "" {
		return sni
	}
	return sniffHTTP(data)
}

func sniffTLS(data []byte) string {
	// TLS record header: type(1)=0x16 (Handshake), version(2)=0x03 0x00..0x04, length(2)
	if len(data) < 5 || data[0] != 0x16 || data[1] != 0x03 {
		return ""
	}
	recordLen := int(binary.BigEndian.Uint16(data[3:5]))
	end := 5 + recordLen
	if end > len(data) {
		end = len(data)
	}
	buf := data[5:end]
	// Handshake header: type(1)=0x01 (ClientHello), length(3)
	if len(buf) < 4 || buf[0] != 0x01 {
		return ""
	}
	hsLen := int(buf[1])<<16 | int(buf[2])<<8 | int(buf[3])
	buf = buf[4:]
	if len(buf) > hsLen {
		buf = buf[:hsLen]
	}
	// ClientVersion(2) + Random(32)
	if len(buf) < 34 {
		return ""
	}
	pos := 34
	// SessionID
	if pos+1 > len(buf) {
		return ""
	}
	sidLen := int(buf[pos])
	pos += 1 + sidLen
	// CipherSuites
	if pos+2 > len(buf) {
		return ""
	}
	csLen := int(binary.BigEndian.Uint16(buf[pos : pos+2]))
	pos += 2 + csLen
	// CompressionMethods
	if pos+1 > len(buf) {
		return ""
	}
	cmLen := int(buf[pos])
	pos += 1 + cmLen
	// Extensions
	if pos+2 > len(buf) {
		return ""
	}
	extTotalLen := int(binary.BigEndian.Uint16(buf[pos : pos+2]))
	pos += 2
	extEnd := pos + extTotalLen
	if extEnd > len(buf) {
		extEnd = len(buf)
	}

	for pos+4 <= extEnd {
		extType := binary.BigEndian.Uint16(buf[pos : pos+2])
		extLen := int(binary.BigEndian.Uint16(buf[pos+2 : pos+4]))
		pos += 4
		if pos+extLen > extEnd {
			return ""
		}
		if extType == 0x0000 { // server_name
			extData := buf[pos : pos+extLen]
			if len(extData) < 2 {
				return ""
			}
			listLen := int(binary.BigEndian.Uint16(extData[0:2]))
			if 2+listLen > len(extData) {
				listLen = len(extData) - 2
			}
			p := 2
			for p+3 <= 2+listLen {
				nameType := extData[p]
				nameLen := int(binary.BigEndian.Uint16(extData[p+1 : p+3]))
				p += 3
				if p+nameLen > 2+listLen {
					return ""
				}
				if nameType == 0x00 { // host_name
					return strings.ToLower(strings.TrimSpace(string(extData[p : p+nameLen])))
				}
				p += nameLen
			}
		}
		pos += extLen
	}
	return ""
}

func sniffHTTP(data []byte) string {
	// Quick check for common HTTP methods.
	methods := []string{"GET ", "POST ", "HEAD ", "PUT ", "DELETE ", "OPTIONS ", "PATCH ", "CONNECT "}
	matched := false
	for _, m := range methods {
		if len(data) >= len(m) && bytes.HasPrefix(data, []byte(m)) {
			matched = true
			break
		}
	}
	if !matched {
		return ""
	}
	headerEnd := bytes.Index(data, []byte("\r\n\r\n"))
	if headerEnd < 0 {
		headerEnd = len(data)
	}
	lines := strings.Split(string(data[:headerEnd]), "\r\n")
	for _, line := range lines[1:] {
		if len(line) > 5 && strings.EqualFold(line[:5], "host:") {
			host := strings.TrimSpace(line[5:])
			if idx := strings.IndexByte(host, ':'); idx > 0 {
				host = host[:idx]
			}
			return strings.ToLower(strings.TrimSpace(host))
		}
	}
	return ""
}
