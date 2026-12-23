package dpi

/*
#cgo CFLAGS: -I${SRCDIR}/../../cgo/ciadpi -std=c99 -D_DEFAULT_SOURCE -O2 -Wall -Wno-unused -Wno-unused-parameter -Wno-sign-compare
#include <stdlib.h>
#include "ciadpi_bridge.h"
*/
import "C"

import (
	"encoding/json"
	"errors"
	"net"
	"strings"
	"sync"
	"unsafe"
)

// Engine manages a single embedded ciadpi SOCKS5 proxy instance.
type Engine struct {
	mu           sync.Mutex
	running      bool
	listenAddr   string
	activePreset string
	protectSrv   *protectServer
	done         chan struct{}
	lastErr      error
}

// PresetsJSON returns DefaultPresets encoded as JSON.
func PresetsJSON() (string, error) {
	data, err := json.Marshal(DefaultPresets)
	if err != nil {
		return "", err
	}
	return string(data), nil
}

// Start launches ciadpi on listenAddr (e.g. "127.0.0.1:1080") using either a preset ID or raw CLI args.
// socketDir is used for the temporary Android protect(fd) Unix domain socket when protect is non-nil.
func (e *Engine) Start(listenAddr, presetOrArgs, socketDir string, protect ProtectFunc) error {
	e.mu.Lock()
	defer e.mu.Unlock()

	if e.running {
		return errors.New("ciadpi is already running")
	}
	if listenAddr == "" {
		listenAddr = "127.0.0.1:1080"
	}
	host, port, err := net.SplitHostPort(listenAddr)
	if err != nil {
		return err
	}
	if host == "" {
		host = "127.0.0.1"
	}

	rawArgs := strings.TrimSpace(presetOrArgs)
	presetName := "custom"
	if rawArgs == "" {
		p := DefaultPresets[0]
		rawArgs = p.Args
		presetName = p.ID
	} else if p := LookupPreset(rawArgs); p != nil {
		rawArgs = p.Args
		presetName = p.ID
	}

	var ps *protectServer
	if protect != nil {
		ps, err = startProtectServer(socketDir, protect)
		if err != nil {
			return err
		}
	}

	args := []string{"ciadpi", "-i", host, "-p", port}
	if ps != nil {
		args = append(args, "-P", ps.path)
	}
	if rawArgs != "" {
		args = append(args, strings.Fields(rawArgs)...)
	}

	cArgs := make([]*C.char, len(args))
	for i, a := range args {
		cArgs[i] = C.CString(a)
	}
	done := make(chan struct{})
	e.running = true
	e.listenAddr = net.JoinHostPort(host, port)
	e.activePreset = presetName
	e.protectSrv = ps
	e.done = done
	e.lastErr = nil

	go func() {
		defer close(done)
		defer func() {
			for _, ca := range cArgs {
				C.free(unsafe.Pointer(ca))
			}
		}()

		rc := int(C.ciadpi_run_args(C.int(len(cArgs)), &cArgs[0]))

		e.mu.Lock()
		e.running = false
		if rc != 0 {
			e.lastErr = errors.New("ciadpi exited with non-zero status")
		}
		srv := e.protectSrv
		e.protectSrv = nil
		e.mu.Unlock()
		srv.Close()
	}()

	return nil
}

// Stop requests ciadpi shutdown and waits for the event loop to exit.
func (e *Engine) Stop() {
	e.mu.Lock()
	if !e.running {
		srv := e.protectSrv
		e.protectSrv = nil
		e.mu.Unlock()
		srv.Close()
		return
	}
	done := e.done
	e.mu.Unlock()

	C.ciadpi_request_stop()
	if done != nil {
		<-done
	}
}

// IsRunning reports whether ciadpi is active.
func (e *Engine) IsRunning() bool {
	e.mu.Lock()
	defer e.mu.Unlock()
	return e.running
}

// ListenAddr returns the active SOCKS5 listen address.
func (e *Engine) ListenAddr() string {
	e.mu.Lock()
	defer e.mu.Unlock()
	return e.listenAddr
}

// ActivePreset returns the active preset ID or "custom".
func (e *Engine) ActivePreset() string {
	e.mu.Lock()
	defer e.mu.Unlock()
	return e.activePreset
}
