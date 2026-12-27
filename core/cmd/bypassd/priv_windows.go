//go:build windows && !android

package main

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"syscall"

	"golang.org/x/sys/windows"
)

// Only administrators can command an elevated daemon on Windows, so client paths need no downgrade.
func readUserFile(path string) ([]byte, error)     { return os.ReadFile(path) }
func writeUserFile(path string, data []byte) error { return os.WriteFile(path, data, 0o600) }

// privateDir lives under Program Files (users cannot create anything there) and is closed to them.
func privateDir() (string, bool, error) {
	if !isElevated() {
		return "", false, nil
	}
	base, err := windows.KnownFolderPath(windows.FOLDERID_ProgramFiles, 0)
	if err != nil {
		return "", true, err
	}
	dir := filepath.Join(base, "BypassTunnel", "data")
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return "", true, err
	}
	cmd := exec.Command(filepath.Join(os.Getenv("SystemRoot"), "System32", "icacls.exe"), dir,
		"/inheritance:r", "/grant:r", "*S-1-5-18:(OI)(CI)F", "*S-1-5-32-544:(OI)(CI)F")
	cmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true}
	if out, err := cmd.CombinedOutput(); err != nil {
		return "", true, fmt.Errorf("icacls: %v: %s", err, out)
	}
	return dir, true, nil
}

func legacyDir() string {
	if base, err := os.UserConfigDir(); err == nil {
		return filepath.Join(base, "bypass-tunnel")
	}
	return ""
}

func chownToInvoker(string) {}
