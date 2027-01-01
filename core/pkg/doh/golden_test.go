package doh

import (
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"os"
	"testing"
)

type nameCase struct {
	Name    string `json:"name"`
	Hex     string `json:"hex"`
	Offset  int    `json:"offset"`
	Want    string `json:"want"`
	WantEnd int    `json:"want_end"`
	WantErr string `json:"want_err"`
}

type questionCase struct {
	Name      string `json:"name"`
	Hex       string `json:"hex"`
	WantName  string `json:"want_name"`
	WantQType uint16 `json:"want_qtype"`
	WantQCls  uint16 `json:"want_qcls"`
	WantEnd   int    `json:"want_end"`
	WantErr   string `json:"want_err"`
}

type respCase struct {
	Name             string   `json:"name"`
	Hex              string   `json:"hex"`
	QType            uint16   `json:"qtype"`
	WantRcode        int      `json:"want_rcode"`
	WantMinTTL       int      `json:"want_min_ttl"`
	WantCNAMEOnly    bool     `json:"want_cname_only"`
	WantIPv4Answers  []string `json:"want_ipv4_answers"`
	WantFirstIPv4    string   `json:"want_first_ipv4"`
}

type buildCase struct {
	Name         string `json:"name"`
	QueryHex     string `json:"query_hex"`
	QEnd         int    `json:"qend"`
	WantServfail string `json:"want_servfail"`
	WantEmpty    string `json:"want_empty"`
}

type dohGolden struct {
	Names     []nameCase     `json:"names"`
	Questions []questionCase `json:"questions"`
	Responses []respCase     `json:"responses"`
	Replies   []buildCase    `json:"replies"`
}

func makeQuery(id uint16, name string, qtype, qcls uint16) []byte {
	out := make([]byte, 12)
	binary.BigEndian.PutUint16(out[0:2], id)
	binary.BigEndian.PutUint16(out[2:4], 0x0100)
	binary.BigEndian.PutUint16(out[4:6], 1)
	if name != "" {
		// simple dot-split labels preserving case
		start := 0
		for i := 0; i <= len(name); i++ {
			if i == len(name) || name[i] == '.' {
				lbl := name[start:i]
				if len(lbl) > 0 {
					out = append(out, byte(len(lbl)))
					out = append(out, lbl...)
				}
				start = i + 1
			}
		}
	}
	out = append(out, 0)
	var tail [4]byte
	binary.BigEndian.PutUint16(tail[0:2], qtype)
	binary.BigEndian.PutUint16(tail[2:4], qcls)
	out = append(out, tail[:]...)
	return out
}

func appendRR(pkt []byte, namePtr uint16, rtype, rcls uint16, ttl uint32, rdata []byte) []byte {
	var hdr [12]byte
	binary.BigEndian.PutUint16(hdr[0:2], 0xC000|namePtr)
	binary.BigEndian.PutUint16(hdr[2:4], rtype)
	binary.BigEndian.PutUint16(hdr[4:6], rcls)
	binary.BigEndian.PutUint32(hdr[6:10], ttl)
	binary.BigEndian.PutUint16(hdr[10:12], uint16(len(rdata)))
	pkt = append(pkt, hdr[:]...)
	return append(pkt, rdata...)
}

func errStr(err error) string {
	if err == nil {
		return ""
	}
	return err.Error()
}

func TestWriteDOHGolden(t *testing.T) {
	dst := os.Getenv("DOH_GOLDEN")
	if dst == "" {
		return
	}

	// Build response fixtures
	qSimple := makeQuery(0xABCD, "ChatGPT.COM.", typeA, classIN)

	rMultiA := append([]byte(nil), qSimple...)
	binary.BigEndian.PutUint16(rMultiA[2:4], 0x8180)
	binary.BigEndian.PutUint16(rMultiA[6:8], 2)
	rMultiA = appendRR(rMultiA, 12, typeA, classIN, 300, []byte{104, 18, 32, 47})
	rMultiA = appendRR(rMultiA, 12, typeA, classIN, 45, []byte{172, 64, 155, 209})

	rZeroTTL := append([]byte(nil), qSimple...)
	binary.BigEndian.PutUint16(rZeroTTL[2:4], 0x8180)
	binary.BigEndian.PutUint16(rZeroTTL[6:8], 2)
	rZeroTTL = appendRR(rZeroTTL, 12, typeA, classIN, 0, []byte{1, 2, 3, 4})
	rZeroTTL = appendRR(rZeroTTL, 12, typeA, classIN, 60, []byte{5, 6, 7, 8})

	rCNAMEOnly := append([]byte(nil), qSimple...)
	binary.BigEndian.PutUint16(rCNAMEOnly[2:4], 0x8180)
	binary.BigEndian.PutUint16(rCNAMEOnly[6:8], 1)
	rCNAMEOnly = appendRR(rCNAMEOnly, 12, typeCNAME, classIN, 90, []byte{3, 'c', 'd', 'n', 0})

	rCNAMEWithA := append([]byte(nil), rCNAMEOnly...)
	binary.BigEndian.PutUint16(rCNAMEWithA[6:8], 2)
	rCNAMEWithA = appendRR(rCNAMEWithA, 12, typeA, classIN, 30, []byte{9, 9, 9, 9})

	rAAAA := makeQuery(0x0102, "example.com", typeAAAA, classIN)
	binary.BigEndian.PutUint16(rAAAA[2:4], 0x8180)
	binary.BigEndian.PutUint16(rAAAA[6:8], 1)
	rAAAA = appendRR(rAAAA, 12, typeAAAA, classIN, 120, make([]byte, 16))

	rNX := append([]byte(nil), qSimple...)
	binary.BigEndian.PutUint16(rNX[2:4], 0x8183) // NXDOMAIN

	rTruncRdata := append([]byte(nil), qSimple...)
	binary.BigEndian.PutUint16(rTruncRdata[2:4], 0x8180)
	binary.BigEndian.PutUint16(rTruncRdata[6:8], 1)
	rTruncRdata = appendRR(rTruncRdata, 12, typeA, classIN, 10, []byte{1, 2}) // rdlen=2 != 4

	nameInputs := []struct {
		name string
		data []byte
		off  int
	}{
		{"simple-mixed-case", qSimple, 12},
		{"compressed-ptr", rMultiA, len(qSimple)},
		{"ptr-chain-and-root", []byte{0x03, 'a', 'b', 'c', 0x00, 0x01, 'x', 0xC0, 0x00}, 5},
		{"root-only", []byte{0x00}, 0},
		{"truncated-name", []byte{0x03, 'a', 'b', 'c'}, 0},
		{"truncated-label", []byte{0x05, 'a', 'b'}, 0},
		{"truncated-ptr", []byte{0xC0}, 0},
		{"ptr-loop-self", []byte{0xC0, 0x00}, 0},
		{"off-past-end", []byte{0x00}, 5},
	}

	g := dohGolden{}
	for _, tc := range nameInputs {
		got, end, err := readName(tc.data, tc.off)
		g.Names = append(g.Names, nameCase{
			Name: tc.name, Hex: hex.EncodeToString(tc.data), Offset: tc.off,
			Want: got, WantEnd: end, WantErr: errStr(err),
		})
	}

	qInputs := []struct {
		name string
		data []byte
	}{
		{"normal-a", qSimple},
		{"short-header", []byte{1, 2, 3, 4}},
		{"short-question", qSimple[:len(qSimple)-2]},
		{"bad-name", append(make([]byte, 12), 0x05, 'a')},
	}
	for _, tc := range qInputs {
		q, err := parseQuestion(tc.data)
		g.Questions = append(g.Questions, questionCase{
			Name: tc.name, Hex: hex.EncodeToString(tc.data),
			WantName: q.name, WantQType: q.qtype, WantQCls: q.qcls, WantEnd: q.end, WantErr: errStr(err),
		})
	}

	respInputs := []struct {
		name  string
		data  []byte
		qtype uint16
	}{
		{"multi-a", rMultiA, typeA},
		{"zero-ttl-then-60", rZeroTTL, typeA},
		{"cname-only-a", rCNAMEOnly, typeA},
		{"cname-only-aaaa", rCNAMEOnly, typeAAAA},
		{"cname-only-txt", rCNAMEOnly, 16},
		{"cname-with-a", rCNAMEWithA, typeA},
		{"aaaa-answer", rAAAA, typeAAAA},
		{"nxdomain", rNX, typeA},
		{"truncated-a-len", rTruncRdata, typeA},
		{"short-resp", []byte{1, 2}, typeA},
	}
	for _, tc := range respInputs {
		ans := extractIPv4Answers(tc.data)
		if ans == nil {
			ans = []string{}
		}
		g.Responses = append(g.Responses, respCase{
			Name: tc.name, Hex: hex.EncodeToString(tc.data), QType: tc.qtype,
			WantRcode: rcode(tc.data), WantMinTTL: minTTL(tc.data),
			WantCNAMEOnly: cnameOnlyMiss(tc.data, tc.qtype),
			WantIPv4Answers: ans, WantFirstIPv4: extractFirstIPv4(tc.data),
		})
	}

	qParsed, _ := parseQuestion(qSimple)
	for _, tc := range []struct {
		name string
		q    []byte
		qend int
	}{
		{"normal", qSimple, qParsed.end},
		{"short", []byte{1, 2, 3}, 3},
		{"qend-past-len", qSimple, len(qSimple) + 5},
	} {
		g.Replies = append(g.Replies, buildCase{
			Name: tc.name, QueryHex: hex.EncodeToString(tc.q), QEnd: tc.qend,
			WantServfail: hex.EncodeToString(servfail(tc.q)),
			WantEmpty:    hex.EncodeToString(emptyAnswer(tc.q, tc.qend)),
		})
	}

	data, err := json.MarshalIndent(g, "", "  ")
	if err != nil {
		t.Fatal(err)
	}
	data = append(data, '\n')
	if err := os.WriteFile(dst, data, 0o644); err != nil {
		t.Fatal(err)
	}
}
