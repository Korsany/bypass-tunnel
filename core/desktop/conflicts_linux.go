//go:build linux && !android

package desktop

import (
	"errors"
	"fmt"
	"os"
	"os/exec"
	"os/user"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"time"
)

func processName(pid int) string {
	dir := "/proc/" + strconv.Itoa(pid)
	// The exe link gives the full name; comm is cut at 15 characters but readable without root.
	if exe, err := os.Readlink(dir + "/exe"); err == nil {
		return filepath.Base(strings.TrimSuffix(exe, " (deleted)"))
	}
	comm, _ := os.ReadFile(dir + "/comm")
	return strings.TrimSpace(string(comm))
}

func listProcesses() (map[int]string, error) {
	entries, err := os.ReadDir("/proc")
	if err != nil {
		return nil, err
	}
	out := map[int]string{}
	for _, e := range entries {
		if pid, err := strconv.Atoi(e.Name()); err == nil && pid != os.Getpid() {
			if name := processName(pid); name != "" {
				out[pid] = name
			}
		}
	}
	return out, nil
}

func invokerUser() (username, uid string) {
	for _, key := range []string{"PKEXEC_UID", "SUDO_UID"} {
		if u := strings.TrimSpace(os.Getenv(key)); u != "" && u != "0" {
			if usr, err := user.LookupId(u); err == nil {
				return usr.Username, usr.Uid
			}
		}
	}
	if os.Geteuid() != 0 {
		if usr, err := user.Current(); err == nil {
			return usr.Username, usr.Uid
		}
	}
	return "", ""
}

func userSystemctlCmd(args ...string) *exec.Cmd {
	if os.Geteuid() != 0 {
		return exec.Command("systemctl", append([]string{"--user"}, args...)...)
	}
	username, uid := invokerUser()
	if username == "" || uid == "" {
		return nil
	}
	envArgs := []string{
		"-u", username,
		"env",
		"XDG_RUNTIME_DIR=/run/user/" + uid,
		"DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/" + uid + "/bus",
		"systemctl", "--user",
	}
	return exec.Command("sudo", append(envArgs, args...)...)
}

func unitFullName(name string) string {
	if strings.HasSuffix(name, ".service") || strings.HasSuffix(name, ".timer") {
		return name
	}
	return name + ".service"
}

// listServices returns active system and user systemd services (without ".service")
// and timers (keeping ".timer"). User units are prefixed with "user:".
func listServices() []string {
	var out []string
	collect := func(cmd *exec.Cmd, prefix string) {
		if cmd == nil {
			return
		}
		raw, err := cmd.Output()
		if err != nil {
			return
		}
		for _, line := range strings.Split(string(raw), "\n") {
			if f := strings.Fields(line); len(f) > 0 {
				unit := f[0]
				if strings.HasSuffix(unit, ".service") {
					unit = strings.TrimSuffix(unit, ".service")
				}
				out = append(out, prefix+unit)
			}
		}
	}
	collect(exec.Command("systemctl", "list-units", "--type=service,timer", "--state=active,activating",
		"--no-legend", "--plain", "--no-pager"), "")
	collect(userSystemctlCmd("list-units", "--type=service,timer", "--state=active,activating",
		"--no-legend", "--plain", "--no-pager"), "user:")
	return out
}

func stopService(name string) error {
	var cmd *exec.Cmd
	if unit, isUser := strings.CutPrefix(name, "user:"); isUser {
		cmd = userSystemctlCmd("stop", unitFullName(unit))
		if cmd == nil {
			return fmt.Errorf("служба %s: не удалось определить пользователя для systemctl --user", name)
		}
	} else {
		cmd = exec.Command("systemctl", "stop", unitFullName(name))
	}
	out, err := cmd.CombinedOutput()
	if err != nil {
		return fmt.Errorf("служба %s: %s (нужны права root)", name, strings.TrimSpace(string(out)))
	}
	return nil
}

func startService(name string) error {
	var cmd *exec.Cmd
	if unit, isUser := strings.CutPrefix(name, "user:"); isUser {
		cmd = userSystemctlCmd("start", unitFullName(unit))
		if cmd == nil {
			return fmt.Errorf("служба %s: не удалось определить пользователя для systemctl --user", name)
		}
	} else {
		cmd = exec.Command("systemctl", "start", unitFullName(name))
	}
	out, err := cmd.CombinedOutput()
	if err != nil {
		return fmt.Errorf("служба %s: %s", name, strings.TrimSpace(string(out)))
	}
	return nil
}

// cleanupZapretResiduals removes leftover nftables table inet zapretunix if still present.
func cleanupZapretResiduals() {
	if os.Geteuid() != 0 {
		return
	}
	if _, err := exec.LookPath("nft"); err != nil {
		return
	}
	if err := exec.Command("nft", "list", "table", "inet", "zapretunix").Run(); err == nil {
		_ = exec.Command("nft", "delete", "table", "inet", "zapretunix").Run()
	}
}

// stopProcess sends SIGTERM, then SIGKILL. The name is rechecked because PIDs get reused.
func stopProcess(pid int, names []string) error {
	for _, sig := range []syscall.Signal{syscall.SIGTERM, syscall.SIGKILL} {
		if !alive(pid, names) {
			return nil
		}
		if err := syscall.Kill(pid, sig); err != nil && !errors.Is(err, syscall.ESRCH) {
			return fmt.Errorf("pid %d: %w (нужны права root)", pid, err)
		}
		for i := 0; i < 20 && alive(pid, names); i++ {
			time.Sleep(50 * time.Millisecond)
		}
	}
	if alive(pid, names) {
		return fmt.Errorf("pid %d не завершился", pid)
	}
	return nil
}

func alive(pid int, names []string) bool {
	stat, err := os.ReadFile("/proc/" + strconv.Itoa(pid) + "/stat")
	if err != nil {
		return false
	}
	// A zombie is already dead, its parent just has not collected it.
	if i := strings.LastIndexByte(string(stat), ')'); i >= 0 && strings.HasPrefix(strings.TrimSpace(string(stat[i+1:])), "Z") {
		return false
	}
	return matches(normalize(processName(pid)), names)
}

func isOwnService(low string) bool {
	return low == "bypass-tunneld" || low == "bypass-tunnel"
}

func isOwnProcess(pid int) bool {
	if pid == os.Getpid() {
		return true
	}
	exe, err := os.Readlink("/proc/" + strconv.Itoa(pid) + "/exe")
	if err != nil {
		return false
	}
	exe = strings.TrimSuffix(exe, " (deleted)")
	return strings.HasPrefix(exe, "/usr/local/lib/bypass-tunnel/")
}

