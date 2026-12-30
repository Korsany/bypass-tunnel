//go:build !windows && !android

package main

import (
	"bytes"
	"fmt"
	"os"
	"os/exec"
	"os/user"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
)

const maxUserFile = 8 << 20

// invoker is the desktop user behind a root daemon started through pkexec or sudo.
func invoker() *user.User {
	if os.Geteuid() != 0 {
		return nil
	}
	for _, key := range []string{"BYPASS_USER_UID", "PKEXEC_UID", "SUDO_UID"} {
		if id := strings.TrimSpace(os.Getenv(key)); id != "" && id != "0" {
			if u, err := user.LookupId(id); err == nil {
				return u
			}
		}
	}
	return nil
}

// asUser runs a command with the user's credentials, so the kernel enforces what a
// client may read or write: symlinks in the user's folders cannot reach root's files.
func asUser(u *user.User, name string, args ...string) *exec.Cmd {
	uid, _ := strconv.ParseUint(u.Uid, 10, 32)
	gid, _ := strconv.ParseUint(u.Gid, 10, 32)
	cmd := exec.Command(name, args...)
	cmd.SysProcAttr = &syscall.SysProcAttr{Credential: &syscall.Credential{Uid: uint32(uid), Gid: uint32(gid)}}
	cmd.Dir = "/"
	return cmd
}

// readUserFile reads a path that came from a client.
func readUserFile(path string) ([]byte, error) {
	u := invoker()
	if u == nil {
		return os.ReadFile(path)
	}
	// head bounds the size and timeout covers FIFOs.
	out, err := asUser(u, "/usr/bin/timeout", "10", "/usr/bin/head", "-c", strconv.Itoa(maxUserFile+1), "--", path).Output()
	if err != nil {
		return nil, fmt.Errorf("не удалось прочитать %s: %w", path, err)
	}
	if len(out) > maxUserFile {
		return nil, fmt.Errorf("файл %s слишком большой", path)
	}
	return out, nil
}

// writeUserFile writes to a path that came from a client.
func writeUserFile(path string, data []byte) error {
	u := invoker()
	if u == nil {
		return os.WriteFile(path, data, 0o600)
	}
	if !filepath.IsAbs(path) {
		return fmt.Errorf("нужен полный путь: %s", path)
	}
	cmd := asUser(u, "/usr/bin/timeout", "10", "/bin/sh", "-c", `umask 077; cat > "$1"`, "sh", path)
	cmd.Stdin = bytes.NewReader(data)
	if out, err := cmd.CombinedOutput(); err != nil {
		return fmt.Errorf("не удалось записать %s: %v %s", path, err, out)
	}
	return nil
}

// privateDir is where a root daemon keeps its own state, away from user-writable folders.
func privateDir() (string, bool, error) {
	if os.Geteuid() != 0 {
		return "", false, nil
	}
	uid := "0"
	if u := invoker(); u != nil {
		uid = u.Uid
	}
	dir := filepath.Join("/var/lib/bypass-tunnel", uid)
	return dir, true, os.MkdirAll(dir, 0o700)
}

// legacyDir is the user's config folder, imported once into the private one.
func legacyDir() string {
	if u := invoker(); u != nil {
		return filepath.Join(u.HomeDir, ".config", "bypass-tunnel")
	}
	return ""
}

// chownToInvoker is only for the token in root-owned /run: elsewhere it would follow symlinks.
func chownToInvoker(path string) {
	if u := invoker(); u != nil {
		uid, _ := strconv.Atoi(u.Uid)
		gid, _ := strconv.Atoi(u.Gid)
		_ = os.Lchown(path, uid, gid)
	}
}
