//go:build linux && !android

package desktop

import (
	"errors"
	"fmt"
	"os"
	"os/exec"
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

// listServices returns active systemd units without ".service"; empty on other init systems.
func listServices() []string {
	raw, err := exec.Command("systemctl", "list-units", "--type=service", "--state=active",
		"--no-legend", "--plain", "--no-pager").Output()
	if err != nil {
		return nil
	}
	var out []string
	for _, line := range strings.Split(string(raw), "\n") {
		if f := strings.Fields(line); len(f) > 0 {
			out = append(out, strings.TrimSuffix(f[0], ".service"))
		}
	}
	return out
}

func stopService(name string) error {
	out, err := exec.Command("systemctl", "stop", name+".service").CombinedOutput()
	if err != nil {
		return fmt.Errorf("служба %s: %s (нужны права root)", name, strings.TrimSpace(string(out)))
	}
	return nil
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
