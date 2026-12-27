//go:build !android

package main

import (
	"fmt"
	"strings"

	"bypass-tunnel/core/pkg/dpi"
)

// checkDPIArgs limits custom ciadpi arguments of an elevated daemon to desync options:
// others write files (cache, pidfile), read arbitrary ones or daemonize.
func checkDPIArgs(raw string, elevated bool) error {
	raw = strings.TrimSpace(raw)
	if !elevated || raw == "" || dpi.LookupPreset(raw) != nil {
		return nil
	}
	for _, a := range strings.Fields(raw) {
		if !strings.HasPrefix(a, "-") {
			continue // value of the previous option
		}
		ok := len(a) >= 2 && strings.IndexByte("AKTMORVQadefgmnoqrst", a[1]) >= 0 ||
			len(a) == 2 && strings.IndexByte("SY", a[1]) >= 0
		if !ok {
			return fmt.Errorf("аргумент ciadpi %q запрещён при запуске с правами администратора", a)
		}
	}
	return nil
}
