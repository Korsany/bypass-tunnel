//go:build !windows && !android

package main

import "os"

func isElevated() bool {
	return os.Geteuid() == 0
}
