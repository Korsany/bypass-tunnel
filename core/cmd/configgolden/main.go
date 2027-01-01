// Writes *.out next to *.conf so the Rust port can be compared with Go.
// Usage: go run ./cmd/configgolden ../core-rs/tests/golden
package main

import (
	"os"
	"path/filepath"
	"strings"

	"bypass-tunnel/core/pkg/config"
)

func main() {
	files, _ := filepath.Glob(filepath.Join(os.Args[1], "*.conf"))
	for _, f := range files {
		data, err := os.ReadFile(f)
		if err != nil {
			panic(err)
		}
		var out string
		cfg, err := config.ParseAwgConf(filepath.Base(f), data)
		if err == nil {
			out, err = cfg.ToUAPI("")
		}
		if err != nil {
			out = "ERR " + err.Error() + "\n"
		}
		if err := os.WriteFile(strings.TrimSuffix(f, ".conf")+".out", []byte(out), 0o644); err != nil {
			panic(err)
		}
	}
}
