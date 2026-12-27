//go:build !linux

package awg

func setMark(uintptr, uint32) error { return nil }
