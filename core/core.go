// Package core exposes the unified engine API for Android (gomobile/JNI) and desktop targets.
package core

import "sync"

// Status describes the current engine state.
type Status struct {
	Running bool
	Mode    string
	Profile string
}

var (
	mu      sync.RWMutex
	running bool
	mode    = "idle"
	profile = ""
)

// Start initializes the engine with a JSON configuration payload.
func Start(configJSON string) error {
	mu.Lock()
	defer mu.Unlock()
	running = true
	mode = "stub"
	profile = configJSON
	return nil
}

// Stop shuts down active tunnels and local proxies.
func Stop() error {
	mu.Lock()
	defer mu.Unlock()
	running = false
	mode = "idle"
	return nil
}

// IsRunning reports whether the tunnel engine is currently active.
func IsRunning() bool {
	mu.RLock()
	defer mu.RUnlock()
	return running
}

// CurrentMode returns the active routing mode name.
func CurrentMode() string {
	mu.RLock()
	defer mu.RUnlock()
	return mode
}
