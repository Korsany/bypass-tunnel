//go:build !android

package main

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"runtime"
	"sync"
	"time"

	"bypass-tunnel/core/desktop"
	"bypass-tunnel/core/desktop/zapret"
)

// ZapretState is what "zapret_status" reports.
type ZapretState struct {
	Installed bool            `json:"installed"`
	Running   bool            `json:"running"`
	Busy      bool            `json:"busy"`
	Progress  string          `json:"progress,omitempty"`
	Error     string          `json:"error,omitempty"`
	Network   string          `json:"network"`
	Choices   []zapret.Choice `json:"choices,omitempty"`
}

// Install and pick take minutes, so they run in the background with their own lock.
var zap struct {
	sync.Mutex
	session  *zapret.Session
	cancel   context.CancelFunc
	done     chan struct{}
	progress string
	err      string
}

func zapretDir() (string, error) {
	if !isElevated() {
		return "", errors.New("zapret2 нужны права root/администратора")
	}
	if runtime.GOOS == "windows" {
		return filepath.Join(os.Getenv("ProgramFiles"), "BypassTunnel", "zapret2"), nil
	}
	return "/usr/local/lib/bypass-tunnel/zapret2", nil
}

func savedChoices() map[string][]zapret.Choice {
	out := map[string][]zapret.Choice{}
	if dir, err := configDir(); err == nil {
		if b, err := os.ReadFile(filepath.Join(dir, "zapret.json")); err == nil {
			_ = json.Unmarshal(b, &out)
		}
	}
	return out
}

func saveChoices(network string, c []zapret.Choice) error {
	dir, err := configDir()
	if err != nil {
		return err
	}
	all := savedChoices()
	all[network] = c
	b, _ := json.MarshalIndent(all, "", "  ")
	return os.WriteFile(filepath.Join(dir, "zapret.json"), b, 0o600)
}

func otherZapret() error {
	found, err := desktop.Scan()
	if err != nil {
		return err
	}
	for _, c := range found {
		if c.ID == "zapret" {
			return errors.New("уже запущен другой zapret: останови его (bypassd ctl stop zapret)")
		}
	}
	return nil
}

// background runs one long job at a time. The caller holds zap.Mutex.
func background(cancellable bool, job func(ctx context.Context, say func(string)) error) error {
	if zap.done != nil {
		select {
		case <-zap.done:
		default:
			return errors.New("zapret2 занят: дождись окончания или сделай down")
		}
	}
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Minute)
	done := make(chan struct{})
	zap.cancel, zap.done, zap.err, zap.progress = nil, done, "", "Запуск"
	if cancellable {
		zap.cancel = cancel // an install is left to finish, so "down" stays instant
	}
	say := func(s string) {
		zap.Lock()
		zap.progress = s
		zap.Unlock()
	}
	go func() {
		defer close(done)
		defer cancel()
		err := job(ctx, say)
		zap.Lock()
		defer zap.Unlock()
		zap.progress = "Готово"
		if err != nil {
			zap.err, zap.progress = err.Error(), ""
		}
	}()
	return nil
}

// stopZapret cancels a running job, waits for its cleanup and stops the bypass.
func stopZapret() {
	zap.Lock()
	cancel, done := zap.cancel, zap.done
	zap.Unlock()
	if cancel != nil {
		cancel()
		<-done
	}
	zap.Lock()
	defer zap.Unlock()
	if zap.session != nil {
		zap.session.Stop()
		zap.session = nil
	}
}

func zapretCommand(cmd string, tunnelActive bool) (ZapretState, error) {
	network := detectNetworkKey()
	dir, err := zapretDir()
	if err == nil && cmd != "zapret_status" && tunnelActive {
		err = errors.New("сначала выключи туннель (ctl down): zapret2 работает вместо него")
	}
	if err == nil && (cmd == "zapret_pick" || cmd == "zapret_up") {
		if !zapret.Installed(dir) {
			err = errors.New("zapret2 не установлен: ctl zapret_install")
		} else {
			err = otherZapret()
		}
	}
	if err == nil && cmd == "zapret_pick" {
		stopZapret() // probes must not pass through an active strategy
	}

	zap.Lock()
	defer zap.Unlock()
	if err == nil {
		switch cmd {
		case "zapret_install":
			err = background(false, func(_ context.Context, say func(string)) error {
				say("Скачиваю zapret2 " + zapret.Version)
				return zapret.Install(dir)
			})
		case "zapret_pick":
			err = background(true, func(ctx context.Context, say func(string)) error {
				p := &zapret.Picker{Dir: dir, Groups: zapret.Groups, Catalog: zapret.Catalog(),
					Timeout: 4 * time.Second, Retests: 2, Progress: say}
				choices, err := p.Pick(ctx)
				if err != nil {
					return err
				}
				return saveChoices(network, choices)
			})
		case "zapret_up":
			var profiles []zapret.Profile
			if profiles, err = zapret.Profiles(savedChoices()[network]); err == nil {
				if zap.session != nil {
					zap.session.Stop()
				}
				zap.session, err = zapret.Run(dir, profiles)
			}
		}
	}

	st := ZapretState{Network: network, Progress: zap.progress, Error: zap.err, Choices: savedChoices()[network]}
	st.Installed = dir != "" && zapret.Installed(dir)
	st.Running = zap.session != nil && zap.session.Alive()
	if zap.done != nil {
		select {
		case <-zap.done:
		default:
			st.Busy = true
		}
	}
	return st, err
}
