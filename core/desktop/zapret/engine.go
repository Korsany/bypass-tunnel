//go:build !android

package zapret

import (
	"bytes"
	"fmt"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"time"
)

// Group is a set of sites that shares one strategy.
type Group struct {
	ID      string
	Domains []string
	Probes  []Probe
}

// Groups are blocked in different ways, so each gets its own winner.
var Groups = []Group{
	{"youtube", []string{"youtube.com", "youtu.be", "ytimg.com", "ggpht.com", "youtubei.googleapis.com"},
		[]Probe{{"https://www.youtube.com/", 32 << 10}, {"https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg", 8 << 10}}},
	{"googlevideo", []string{"googlevideo.com"},
		[]Probe{{"https://redirector.googlevideo.com/report_mapping?di=no", 16}}},
	{"discord", []string{"discord.com", "discord.gg", "discordapp.com", "discordapp.net", "discord.media"},
		[]Probe{{"https://discord.com/api/v9/experiments", 100}, {"https://cdn.discordapp.com/embed/avatars/0.png", 500}}},
}

// Profile applies one strategy to some domains (all sites when Domains is empty).
type Profile struct {
	Domains  []string
	Strategy Strategy
}

func arguments(dir string, profiles []Profile) []string {
	lua := func(n string) string { return "--lua-init=@" + filepath.Join(dir, "lua", n) }
	args := []string{lua("zapret-lib.lua"), lua("zapret-antidpi.lua")}
	for i, p := range profiles {
		if i > 0 {
			args = append(args, "--new")
		}
		args = append(args, "--filter-tcp=443", "--filter-l7=tls")
		if len(p.Domains) > 0 {
			args = append(args, "--hostlist-domains="+strings.Join(p.Domains, ","))
		}
		args = append(args, "--payload=tls_client_hello")
		for _, d := range p.Strategy.Desync {
			args = append(args, "--lua-desync="+d)
		}
	}
	// QUIC cannot be segmented: a few decoy Initials is the usual answer.
	return append(args, "--new", "--filter-udp=443", "--filter-l7=quic", "--payload=quic_initial",
		"--lua-desync=fake:blob=fake_default_quic:repeats=6")
}

type process struct {
	cmd  *exec.Cmd
	done chan struct{}
	log  *tail
}

// tail keeps the last output for error messages.
type tail struct {
	mu sync.Mutex
	b  []byte
}

func (t *tail) Write(p []byte) (int, error) {
	t.mu.Lock()
	defer t.mu.Unlock()
	t.b = append(t.b, p...)
	if len(t.b) > 600 {
		t.b = t.b[len(t.b)-600:]
	}
	return len(p), nil
}

var (
	ownMu sync.Mutex
	own   = map[int]bool{}
)

// Owns tells the conflict scanner which processes are ours.
func Owns(pid int) bool {
	ownMu.Lock()
	defer ownMu.Unlock()
	return own[pid]
}

func start(dir string, args []string) (*process, error) {
	p := &process{cmd: exec.Command(filepath.Join(dir, "bin", binaryName), args...), done: make(chan struct{}), log: &tail{}}
	p.cmd.Stdout, p.cmd.Stderr = p.log, p.log
	p.cmd.Dir = filepath.Join(dir, "bin")
	prepare(p.cmd)
	if err := p.cmd.Start(); err != nil {
		return nil, err
	}
	ownMu.Lock()
	own[p.cmd.Process.Pid] = true
	ownMu.Unlock()
	go func() {
		_ = p.cmd.Wait()
		ownMu.Lock()
		delete(own, p.cmd.Process.Pid)
		ownMu.Unlock()
		close(p.done)
	}()
	select {
	case <-p.done:
		p.log.mu.Lock()
		defer p.log.mu.Unlock()
		return nil, fmt.Errorf("zapret2 не запустился: %s", bytes.TrimSpace(p.log.b))
	case <-time.After(250 * time.Millisecond):
		return p, nil
	}
}

func (p *process) stop() {
	_ = p.cmd.Process.Kill()
	select {
	case <-p.done:
	case <-time.After(3 * time.Second):
	}
}

// Session is the running bypass.
type Session struct {
	proc *process
	undo func()
}

// Run starts the chosen profiles for the whole system.
func Run(dir string, profiles []Profile) (*Session, error) {
	args := arguments(dir, profiles)
	undo, extra, err := intercept(0, false)
	if err != nil {
		return nil, err
	}
	proc, err := start(dir, append(extra, args...))
	if err != nil {
		undo()
		return nil, err
	}
	return &Session{proc, undo}, nil
}

// Alive reports whether the process is still running.
func (s *Session) Alive() bool {
	select {
	case <-s.proc.done:
		return false
	default:
		return true
	}
}

// Stop ends the process and removes the rules.
func (s *Session) Stop() {
	s.proc.stop()
	s.undo()
}

func itoa(n int) string { return strconv.Itoa(n) }
