package tgws

import (
	"bytes"
	"crypto/aes"
	"crypto/cipher"
	"crypto/rand"
	"crypto/sha256"
	"encoding/binary"
	"errors"
)

const (
	handshakeLen = 64
	skipLen      = 8
	prekeyLen    = 32
	ivLen        = 16
	protoTagPos  = 56
	dcIdxPos     = 60
)

var (
	protoAbridged     = []byte{0xef, 0xef, 0xef, 0xef}
	protoIntermediate = []byte{0xee, 0xee, 0xee, 0xee}
	protoSecure       = []byte{0xdd, 0xdd, 0xdd, 0xdd}

	reservedContinue = []byte{0x00, 0x00, 0x00, 0x00}
	reservedStarts   = [][]byte{
		[]byte("HEAD"),
		[]byte("POST"),
		[]byte("GET "),
		[]byte("OPTI"),
		{0xee, 0xee, 0xee, 0xee},
		{0xdd, 0xdd, 0xdd, 0xdd},
		{0x16, 0x03, 0x01, 0x02},
	}
)

type clientHandshake struct {
	dcID      int
	dcIdx     int16
	isMedia   bool
	protoTag  [4]byte
	clientDec cipher.Stream // decrypts bytes from client (already advanced by 64)
	clientEnc cipher.Stream // encrypts bytes to client (starts at 0)
}

type relayHandshake struct {
	initPacket []byte
	relayEnc   cipher.Stream // encrypts bytes to Telegram DC (already advanced by 64)
	relayDec   cipher.Stream // decrypts bytes from Telegram DC (starts at 0)
}

func parseClientHandshake(handshake []byte, secret []byte) (*clientHandshake, error) {
	if len(handshake) != handshakeLen {
		return nil, errors.New("invalid handshake length")
	}

	prekeyAndIV := handshake[skipLen : skipLen+prekeyLen+ivLen]
	decPrekey := prekeyAndIV[:prekeyLen]
	decIV := prekeyAndIV[prekeyLen:]

	decKeyHash := sha256.New()
	decKeyHash.Write(decPrekey)
	decKeyHash.Write(secret)
	decKey := decKeyHash.Sum(nil)

	decStream, err := newAESCTR(decKey, decIV)
	if err != nil {
		return nil, err
	}

	decrypted := make([]byte, handshakeLen)
	decStream.XORKeyStream(decrypted, handshake)

	tag := decrypted[protoTagPos : protoTagPos+4]
	if !bytes.Equal(tag, protoAbridged) && !bytes.Equal(tag, protoIntermediate) && !bytes.Equal(tag, protoSecure) {
		return nil, errors.New("unsupported MTProto transport tag or bad secret")
	}

	dcIdx := int16(binary.LittleEndian.Uint16(decrypted[dcIdxPos : dcIdxPos+2]))
	dcID := int(dcIdx)
	isMedia := dcIdx < 0
	if dcID < 0 {
		dcID = -dcID
	}
	if dcID == 0 {
		return nil, errors.New("invalid DC id 0")
	}

	rev := reverseBytes(prekeyAndIV)
	encKeyHash := sha256.New()
	encKeyHash.Write(rev[:prekeyLen])
	encKeyHash.Write(secret)
	encKey := encKeyHash.Sum(nil)

	encStream, err := newAESCTR(encKey, rev[prekeyLen:])
	if err != nil {
		return nil, err
	}

	ch := &clientHandshake{
		dcID:      dcID,
		dcIdx:     dcIdx,
		isMedia:   isMedia,
		clientDec: decStream,
		clientEnc: encStream,
	}
	copy(ch.protoTag[:], tag)
	return ch, nil
}

func generateRelayHandshake(protoTag [4]byte, dcIdx int16) (*relayHandshake, error) {
	rnd := make([]byte, handshakeLen)
	for {
		if _, err := rand.Read(rnd); err != nil {
			return nil, err
		}
		if rnd[0] == 0xef {
			continue
		}
		if bytes.Equal(rnd[4:8], reservedContinue) {
			continue
		}
		reserved := false
		for _, prefix := range reservedStarts {
			if bytes.Equal(rnd[:4], prefix) {
				reserved = true
				break
			}
		}
		if !reserved {
			break
		}
	}

	prekeyAndIV := rnd[skipLen : skipLen+prekeyLen+ivLen]
	encKey := prekeyAndIV[:prekeyLen]
	encIV := prekeyAndIV[prekeyLen:]

	encStream, err := newAESCTR(encKey, encIV)
	if err != nil {
		return nil, err
	}

	// Advance stream by 64 bytes and write encrypted tail (protoTag + dcIdx + 2 random bytes).
	keystream := make([]byte, handshakeLen)
	encStream.XORKeyStream(keystream, rnd)

	tailPlain := make([]byte, 8)
	copy(tailPlain[:4], protoTag[:])
	binary.LittleEndian.PutUint16(tailPlain[4:6], uint16(dcIdx))
	_, _ = rand.Read(tailPlain[6:8])

	initPacket := make([]byte, handshakeLen)
	copy(initPacket, rnd)
	for i := range 8 {
		ksByte := keystream[protoTagPos+i] ^ rnd[protoTagPos+i]
		initPacket[protoTagPos+i] = tailPlain[i] ^ ksByte
	}

	rev := reverseBytes(prekeyAndIV)
	decStream, err := newAESCTR(rev[:prekeyLen], rev[prekeyLen:])
	if err != nil {
		return nil, err
	}

	return &relayHandshake{
		initPacket: initPacket,
		relayEnc:   encStream,
		relayDec:   decStream,
	}, nil
}

func newAESCTR(key, iv []byte) (cipher.Stream, error) {
	block, err := aes.NewCipher(key)
	if err != nil {
		return nil, err
	}
	return cipher.NewCTR(block, iv), nil
}

func reverseBytes(src []byte) []byte {
	dst := make([]byte, len(src))
	for i := range src {
		dst[i] = src[len(src)-1-i]
	}
	return dst
}
