//go:build !windows && !android

package main

import "os/exec"

func hideWindow(_ *exec.Cmd) {}
