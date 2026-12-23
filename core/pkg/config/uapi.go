package config

import (
	"encoding/base64"
	"encoding/hex"
	"errors"
	"fmt"
	"net"
	"net/netip"
	"strconv"
	"strings"
)

// ToUAPI converts the parsed AmneziaWG configuration into the line-oriented
// UAPI key=value format expected by amneziawg-go's Device.IpcSet.
// Hostname endpoints are resolved via the system resolver unless resolvedEndpoint is non-empty.
func (c *AwgConfig) ToUAPI(resolvedEndpoint string) (string, error) {
	if err := c.Validate(); err != nil {
		return "", err
	}

	privHex, err := base64KeyToHex(c.Interface.PrivateKey)
	if err != nil {
		return "", fmt.Errorf("invalid Interface.PrivateKey: %w", err)
	}
	pubHex, err := base64KeyToHex(c.Peer.PublicKey)
	if err != nil {
		return "", fmt.Errorf("invalid Peer.PublicKey: %w", err)
	}

	endpoint := resolvedEndpoint
	if endpoint == "" {
		endpoint, err = ResolveEndpoint(c.Peer.Endpoint)
		if err != nil {
			return "", fmt.Errorf("resolve endpoint %q: %w", c.Peer.Endpoint, err)
		}
	}

	var b strings.Builder
	writeKV := func(k, v string) {
		b.WriteString(k)
		b.WriteByte('=')
		b.WriteString(v)
		b.WriteByte('\n')
	}
	writeIntIfPos := func(k string, v int) {
		if v > 0 {
			writeKV(k, strconv.Itoa(v))
		}
	}
	writeStrIfSet := func(k, v string) {
		if v != "" {
			writeKV(k, v)
		}
	}

	writeKV("private_key", privHex)

	// AmneziaWG v1 / v1.5 / v2 obfuscation parameters.
	writeIntIfPos("jc", c.Interface.Jc)
	writeIntIfPos("jmin", c.Interface.Jmin)
	writeIntIfPos("jmax", c.Interface.Jmax)
	writeIntIfPos("s1", c.Interface.S1)
	writeIntIfPos("s2", c.Interface.S2)
	writeIntIfPos("s3", c.Interface.S3)
	writeIntIfPos("s4", c.Interface.S4)
	writeStrIfSet("h1", c.Interface.H1)
	writeStrIfSet("h2", c.Interface.H2)
	writeStrIfSet("h3", c.Interface.H3)
	writeStrIfSet("h4", c.Interface.H4)
	writeStrIfSet("i1", c.Interface.I1)
	writeStrIfSet("i2", c.Interface.I2)
	writeStrIfSet("i3", c.Interface.I3)
	writeStrIfSet("i4", c.Interface.I4)
	writeStrIfSet("i5", c.Interface.I5)

	writeKV("replace_peers", "true")
	writeKV("public_key", pubHex)

	if c.Peer.PresharedKey != "" {
		pskHex, err := base64KeyToHex(c.Peer.PresharedKey)
		if err != nil {
			return "", fmt.Errorf("invalid Peer.PresharedKey: %w", err)
		}
		writeKV("preshared_key", pskHex)
	}

	writeKV("endpoint", endpoint)
	writeIntIfPos("persistent_keepalive_interval", c.Peer.PersistentKeepalive)

	for _, ip := range c.Peer.AllowedIPs {
		writeKV("allowed_ip", ip)
	}

	return b.String(), nil
}

// ResolveEndpoint returns a numeric ip:port string for the given WireGuard endpoint.
func ResolveEndpoint(endpoint string) (string, error) {
	host, portStr, err := net.SplitHostPort(endpoint)
	if err != nil {
		return "", err
	}
	if _, err := netip.ParseAddr(host); err == nil {
		return net.JoinHostPort(host, portStr), nil
	}
	addr, err := net.ResolveUDPAddr("udp", endpoint)
	if err != nil {
		return "", err
	}
	return addr.String(), nil
}

func base64KeyToHex(b64 string) (string, error) {
	raw, err := base64.StdEncoding.DecodeString(strings.TrimSpace(b64))
	if err != nil {
		return "", err
	}
	if len(raw) != 32 {
		return "", errors.New("key must be 32 bytes")
	}
	return hex.EncodeToString(raw), nil
}
