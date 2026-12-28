//go:build !android

// Package zapret runs bol-van/zapret2 (nfqws2 on Linux, winws2 on Windows) and picks strategies.
package zapret

import (
	"archive/zip"
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"path"
	"path/filepath"
	"runtime"
	"strings"
	"time"
)

// A pinned release: its binaries run as root, so "latest" is never trusted.
const (
	Version = "v1.0.9"
	url     = "https://github.com/bol-van/zapret2/releases/download/" + Version + "/zapret2-" + Version + ".zip"
	sum     = "e0c9bcc6044e285717bab15a2d32f9cb2ea1c266f51bcea03277d6509e47789f"
)

func platformDir() string {
	arch := map[string]string{"amd64": "x86_64", "arm64": "arm64"}[runtime.GOARCH]
	return runtime.GOOS + "-" + arch
}

// Installed reports whether dir holds this version.
func Installed(dir string) bool {
	b, err := os.ReadFile(filepath.Join(dir, "VERSION"))
	return err == nil && string(b) == Version
}

// Install downloads the release, checks its SHA-256 and unpacks what is needed.
// dir must be writable by administrators only.
func Install(dir string) error {
	client := &http.Client{Timeout: 2 * time.Minute}
	resp, err := client.Get(url)
	if err != nil {
		return fmt.Errorf("скачивание zapret2: %w", err)
	}
	defer resp.Body.Close()
	data, err := io.ReadAll(io.LimitReader(resp.Body, 64<<20))
	if err != nil || resp.StatusCode != http.StatusOK {
		return fmt.Errorf("скачивание zapret2: HTTP %d %v", resp.StatusCode, err)
	}
	return unpack(data, sum, dir)
}

func unpack(data []byte, want, dir string) error {
	got := sha256.Sum256(data)
	if hex.EncodeToString(got[:]) != want {
		return errors.New("SHA-256 архива zapret2 не совпал")
	}
	zr, err := zip.NewReader(bytes.NewReader(data), int64(len(data)))
	if err != nil {
		return err
	}
	bin := "binaries/" + platformDir() + "/"
	n := 0
	for _, f := range zr.File {
		_, name, _ := strings.Cut(f.Name, "/") // drop the top folder
		var sub string
		switch {
		case strings.HasPrefix(name, bin):
			sub = "bin"
		case strings.HasPrefix(name, "lua/"):
			sub = "lua"
		default:
			continue
		}
		if f.FileInfo().IsDir() {
			continue
		}
		rc, err := f.Open()
		if err != nil {
			return err
		}
		body, err := io.ReadAll(io.LimitReader(rc, 32<<20))
		_ = rc.Close()
		if err != nil {
			return err
		}
		if err := os.MkdirAll(filepath.Join(dir, sub), 0o755); err != nil {
			return err
		}
		if err := os.WriteFile(filepath.Join(dir, sub, path.Base(name)), body, 0o755); err != nil {
			return err
		}
		n++
	}
	if n < 3 {
		return errors.New("в архиве zapret2 нет файлов для этой платформы")
	}
	return os.WriteFile(filepath.Join(dir, "VERSION"), []byte(Version), 0o644)
}
