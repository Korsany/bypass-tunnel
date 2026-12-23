package config

import (
	"archive/zip"
	"bufio"
	"bytes"
	"errors"
	"fmt"
	"io"
	"path/filepath"
	"strconv"
	"strings"
)

// AwgConfig represents a parsed AmneziaWG v1 / v1.5 / v2 configuration file.
type AwgConfig struct {
	Name      string
	Interface InterfaceConfig
	Peer      PeerConfig
}

// InterfaceConfig holds standard WireGuard and AmneziaWG obfuscation fields.
type InterfaceConfig struct {
	PrivateKey string
	Address    []string
	DNS        []string
	MTU        int

	// AmneziaWG v1/v1.5/v2 parameters
	Jc   int
	Jmin int
	Jmax int
	S1   int
	S2   int
	S3   int
	S4   int
	H1   string
	H2   string
	H3   string
	H4   string
	I1   string
	I2   string
	I3   string
	I4   string
	I5   string
}

// PeerConfig holds the remote peer parameters.
type PeerConfig struct {
	PublicKey           string
	PresharedKey        string
	AllowedIPs          []string
	Endpoint            string
	PersistentKeepalive int
}

// ParseAwgConf parses a single AmneziaWG .conf payload.
func ParseAwgConf(name string, data []byte) (*AwgConfig, error) {
	cfg := &AwgConfig{Name: name}
	section := ""

	scanner := bufio.NewScanner(bytes.NewReader(data))
	// I1-I5 CPS packets can be long hex strings.
	scanner.Buffer(make([]byte, 0, 64*1024), 1024*1024)

	for lineNum := 1; scanner.Scan(); lineNum++ {
		line := strings.TrimSpace(scanner.Text())
		if line == "" || strings.HasPrefix(line, "#") || strings.HasPrefix(line, ";") {
			continue
		}
		if strings.HasPrefix(line, "[") && strings.HasSuffix(line, "]") {
			section = strings.ToLower(strings.TrimSpace(line[1 : len(line)-1]))
			continue
		}

		key, val, ok := strings.Cut(line, "=")
		if !ok {
			return nil, fmt.Errorf("%s:%d: invalid line %q", name, lineNum, line)
		}
		key = strings.ToLower(strings.TrimSpace(key))
		val = strings.TrimSpace(val)

		switch section {
		case "interface":
			if err := applyInterfaceField(&cfg.Interface, key, val); err != nil {
				return nil, fmt.Errorf("%s:%d: %w", name, lineNum, err)
			}
		case "peer":
			if err := applyPeerField(&cfg.Peer, key, val); err != nil {
				return nil, fmt.Errorf("%s:%d: %w", name, lineNum, err)
			}
		default:
			return nil, fmt.Errorf("%s:%d: unexpected key %q outside [Interface]/[Peer]", name, lineNum, key)
		}
	}
	if err := scanner.Err(); err != nil {
		return nil, fmt.Errorf("%s: scan error: %w", name, err)
	}

	if err := cfg.Validate(); err != nil {
		return nil, fmt.Errorf("%s: %w", name, err)
	}
	return cfg, nil
}

// ParseAwgZip loads and parses all .conf files contained in a zip archive.
func ParseAwgZip(zipPath string) ([]*AwgConfig, error) {
	zr, err := zip.OpenReader(zipPath)
	if err != nil {
		return nil, err
	}
	defer zr.Close()

	var configs []*AwgConfig
	for _, f := range zr.File {
		if f.FileInfo().IsDir() {
			continue
		}
		if !strings.EqualFold(filepath.Ext(f.Name), ".conf") {
			continue
		}
		rc, err := f.Open()
		if err != nil {
			return nil, fmt.Errorf("open %s: %w", f.Name, err)
		}
		data, readErr := io.ReadAll(rc)
		_ = rc.Close()
		if readErr != nil {
			return nil, fmt.Errorf("read %s: %w", f.Name, readErr)
		}
		cfg, err := ParseAwgConf(filepath.Base(f.Name), data)
		if err != nil {
			return nil, err
		}
		configs = append(configs, cfg)
	}
	if len(configs) == 0 {
		return nil, errors.New("zip archive contains no .conf files")
	}
	return configs, nil
}

// Validate checks mandatory WireGuard fields.
func (c *AwgConfig) Validate() error {
	if c.Interface.PrivateKey == "" {
		return errors.New("missing Interface.PrivateKey")
	}
	if len(c.Interface.Address) == 0 {
		return errors.New("missing Interface.Address")
	}
	if c.Peer.PublicKey == "" {
		return errors.New("missing Peer.PublicKey")
	}
	if c.Peer.Endpoint == "" {
		return errors.New("missing Peer.Endpoint")
	}
	return nil
}

func applyInterfaceField(ic *InterfaceConfig, key, val string) error {
	switch key {
	case "privatekey":
		ic.PrivateKey = val
	case "address":
		ic.Address = splitCSV(val)
	case "dns":
		ic.DNS = splitCSV(val)
	case "mtu":
		return setInt(&ic.MTU, key, val)
	case "jc":
		return setInt(&ic.Jc, key, val)
	case "jmin":
		return setInt(&ic.Jmin, key, val)
	case "jmax":
		return setInt(&ic.Jmax, key, val)
	case "s1":
		return setInt(&ic.S1, key, val)
	case "s2":
		return setInt(&ic.S2, key, val)
	case "s3":
		return setInt(&ic.S3, key, val)
	case "s4":
		return setInt(&ic.S4, key, val)
	case "h1":
		ic.H1 = val
	case "h2":
		ic.H2 = val
	case "h3":
		ic.H3 = val
	case "h4":
		ic.H4 = val
	case "i1":
		ic.I1 = val
	case "i2":
		ic.I2 = val
	case "i3":
		ic.I3 = val
	case "i4":
		ic.I4 = val
	case "i5":
		ic.I5 = val
	}
	return nil
}

func applyPeerField(pc *PeerConfig, key, val string) error {
	switch key {
	case "publickey":
		pc.PublicKey = val
	case "presharedkey":
		pc.PresharedKey = val
	case "allowedips":
		pc.AllowedIPs = splitCSV(val)
	case "endpoint":
		pc.Endpoint = val
	case "persistentkeepalive":
		return setInt(&pc.PersistentKeepalive, key, val)
	}
	return nil
}

func setInt(dst *int, key, val string) error {
	n, err := strconv.Atoi(val)
	if err != nil {
		return fmt.Errorf("invalid integer for %s: %q", key, val)
	}
	*dst = n
	return nil
}

func splitCSV(val string) []string {
	parts := strings.Split(val, ",")
	out := make([]string, 0, len(parts))
	for _, p := range parts {
		if s := strings.TrimSpace(p); s != "" {
			out = append(out, s)
		}
	}
	return out
}
