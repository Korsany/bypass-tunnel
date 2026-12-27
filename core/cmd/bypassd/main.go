//go:build !android

// bypassd is the desktop daemon and its command line client.
//
//	bypassd serve
//	bypassd ctl up [-tun] [-conf file.conf] [-dpi=false] [-tgws=false]
//	bypassd ctl down | status | log | quit
//	bypassd ctl scan
//	bypassd ctl stop <id>
//
// Protocol (for GUI/TUI): one JSON Request line over 127.0.0.1:47811, one JSON Response line back.
package main

import (
	"bufio"
	"crypto/rand"
	"crypto/subtle"
	"encoding/hex"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"net"
	"os"
	"os/signal"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"

	"bypass-tunnel/core"
	"bypass-tunnel/core/desktop"
)

const addr = "127.0.0.1:47811"

type Request struct {
	Token string `json:"token"`
	Cmd   string `json:"cmd"`
	Tun   bool   `json:"tun,omitempty"`
	DPI   bool   `json:"dpi,omitempty"`
	TGWS  bool   `json:"tgws,omitempty"`
	Conf  string `json:"conf,omitempty"` // AmneziaWG config text
	ID    string `json:"id,omitempty"`   // conflict to stop
}

type Status struct {
	Running  bool   `json:"running"`
	Tun      bool   `json:"tun"`
	DPI      bool   `json:"dpi"`
	TGWS     bool   `json:"tgws"`
	AWG      bool   `json:"awg"`
	DPIAddr  string `json:"dpi_addr,omitempty"`
	TGWSLink string `json:"tgws_link,omitempty"`
}

type Response struct {
	OK     bool            `json:"ok"`
	Error  string          `json:"error,omitempty"`
	Status Status          `json:"status"`
	Log    json.RawMessage `json:"log,omitempty"`
	// Conflicts is set by "scan" and "stop".
	Conflicts []desktop.Conflict `json:"conflicts,omitempty"`
}

type daemon struct {
	mu     sync.Mutex
	tun    *desktop.Tunnel
	status Status
}

func (d *daemon) down() {
	if d.tun != nil {
		d.tun.Close()
		d.tun = nil
	}
	core.Stop()
	d.status = Status{}
}

func (d *daemon) up(r Request) (err error) {
	d.down()
	if r.Conf != "" && !r.Tun {
		return errors.New("AmneziaWG needs TUN mode")
	}
	if !r.Tun && !r.DPI && !r.TGWS {
		return errors.New("nothing to start")
	}
	defer func() {
		if err != nil {
			d.down()
		}
	}()

	// Resolve the endpoint before any route changes.
	endpoint := ""
	if r.Conf != "" {
		var info struct{ Endpoint string }
		raw, err := core.ParseAwgConfigJSON("desktop", r.Conf)
		if err != nil {
			return err
		}
		if err := json.Unmarshal([]byte(raw), &info); err != nil {
			return err
		}
		if endpoint, err = core.ResolveEndpoint(info.Endpoint); err != nil {
			return err
		}
	}

	var protector core.Protector
	if r.Tun {
		if d.tun, err = desktop.Open(); err != nil {
			return fmt.Errorf("open TUN (run the daemon as root/administrator): %w", err)
		}
		protector = d.tun.Protector
		d.status.Tun = true
		if _, err = core.StartDoH("127.0.0.1:5335", "", protector); err != nil {
			return err
		}
	}
	if r.DPI && (!r.Tun || desktop.DPIInTunnel) {
		if err = core.StartDPI("127.0.0.1:1080", "", os.TempDir(), protector); err != nil {
			return err
		}
		d.status.DPI, d.status.DPIAddr = true, "127.0.0.1:1080"
	}
	if r.TGWS {
		secret, err := tgwsSecret()
		if err != nil {
			return err
		}
		if d.status.TGWSLink, err = core.StartTGWS("127.0.0.1:1443", secret, "", protector); err != nil {
			return err
		}
		d.status.TGWS = true
	}
	if r.Conf != "" {
		if err = core.StartAWGNetstack("desktop", r.Conf, endpoint, protector); err != nil {
			return err
		}
		d.status.AWG = true
	}
	if d.tun != nil {
		if err = d.tun.Activate("1.1.1.1:53"); err != nil {
			return err
		}
	}
	d.status.Running = true
	return nil
}

func (d *daemon) handle(r Request) Response {
	d.mu.Lock()
	defer d.mu.Unlock()
	res := Response{OK: true}
	switch r.Cmd {
	case "up":
		if err := d.up(r); err != nil {
			res.OK, res.Error = false, err.Error()
		}
	case "down", "quit":
		d.down()
	case "status":
	case "scan", "stop":
		var stopErr, err error
		if r.Cmd == "stop" {
			stopErr = desktop.Stop(r.ID)
		}
		res.Conflicts, err = desktop.Scan()
		if err = errors.Join(stopErr, err); err != nil {
			res.OK, res.Error = false, err.Error()
		}
	case "log":
		res.Log = json.RawMessage(core.GetFlowLogJSON())
	default:
		res.OK, res.Error = false, "unknown command"
	}
	res.Status = d.status
	return res
}

func configDir() (string, error) {
	base, err := os.UserConfigDir()
	if err != nil {
		return "", err
	}
	dir := filepath.Join(base, "bypass-tunnel")
	return dir, os.MkdirAll(dir, 0o700)
}

func tgwsSecret() (string, error) {
	dir, err := configDir()
	if err != nil {
		return "", err
	}
	path := filepath.Join(dir, "tgws_secret")
	if b, err := os.ReadFile(path); err == nil && len(strings.TrimSpace(string(b))) == 32 {
		return strings.TrimSpace(string(b)), nil
	}
	s := randomHex()
	return s, os.WriteFile(path, []byte(s), 0o600)
}

func randomHex() string {
	b := make([]byte, 16)
	if _, err := rand.Read(b); err != nil {
		panic(err)
	}
	return hex.EncodeToString(b)
}

// Token locations, shared with the GUI: BYPASS_TOKEN_FILE, else the root daemon's file in /run,
// else the per-user file.
const rootToken = "/run/bypass-tunnel.token"

func userToken() (string, error) {
	if x := os.Getenv("XDG_RUNTIME_DIR"); x != "" {
		return filepath.Join(x, "bypass-tunnel.token"), nil
	}
	dir, err := configDir()
	return filepath.Join(dir, "token"), err
}

func tokenPath(server bool) (string, error) {
	if p := os.Getenv("BYPASS_TOKEN_FILE"); p != "" {
		return p, nil
	}
	if runtime.GOOS == "linux" {
		if server && os.Geteuid() == 0 {
			return rootToken, nil
		}
		if !server {
			if _, err := os.ReadFile(rootToken); err == nil {
				return rootToken, nil
			}
		}
	}
	return userToken()
}

func serve() error {
	ln, err := net.Listen("tcp", addr)
	if err != nil {
		return fmt.Errorf("is the daemon already running? %w", err)
	}
	path, err := tokenPath(true)
	if err != nil {
		return err
	}
	token := randomHex()
	_ = os.Remove(path)
	if err := os.WriteFile(path, []byte(token), 0o600); err != nil {
		return err
	}
	// Under sudo, let the invoking user's GUI read the token.
	if uid, err := strconv.Atoi(os.Getenv("SUDO_UID")); err == nil {
		gid, _ := strconv.Atoi(os.Getenv("SUDO_GID"))
		_ = os.Chown(path, uid, gid)
	}

	core.SetFlowLogEnabled(true)
	d := &daemon{}
	quit := make(chan os.Signal, 1)
	signal.Notify(quit, os.Interrupt, syscall.SIGTERM)
	go func() {
		<-quit
		_ = ln.Close()
	}()
	defer func() {
		d.mu.Lock()
		d.down()
		d.mu.Unlock()
		_ = os.Remove(path)
	}()
	fmt.Println("bypassd listening on", addr)

	for {
		conn, err := ln.Accept()
		if err != nil {
			return nil // closed by signal or quit
		}
		go func() {
			defer conn.Close()
			_ = conn.SetDeadline(time.Now().Add(30 * time.Second))
			var r Request
			if json.NewDecoder(io.LimitReader(conn, 64<<10)).Decode(&r) != nil {
				return
			}
			if subtle.ConstantTimeCompare([]byte(r.Token), []byte(token)) != 1 {
				_ = json.NewEncoder(conn).Encode(Response{Error: "bad token"})
				return
			}
			res := d.handle(r)
			_ = json.NewEncoder(conn).Encode(res)
			if r.Cmd == "quit" {
				_ = ln.Close()
			}
		}()
	}
}

func ctl(args []string) error {
	if len(args) == 0 {
		return errors.New("usage: bypassd ctl up|down|status|log|scan|stop <id>|quit")
	}
	fs := flag.NewFlagSet("ctl", flag.ExitOnError)
	tunMode := fs.Bool("tun", false, "route the whole system through TUN")
	dpi := fs.Bool("dpi", true, "start ciadpi (SOCKS5 127.0.0.1:1080)")
	tgws := fs.Bool("tgws", true, "start the Telegram proxy")
	conf := fs.String("conf", "", "AmneziaWG .conf (implies -tun)")
	_ = fs.Parse(args[1:])

	r := Request{Cmd: args[0], Tun: *tunMode, DPI: *dpi, TGWS: *tgws}
	if r.Cmd == "stop" {
		if r.ID = fs.Arg(0); r.ID == "" {
			return errors.New("usage: bypassd ctl stop <id from scan>")
		}
	}
	if *conf != "" {
		b, err := os.ReadFile(*conf)
		if err != nil {
			return err
		}
		r.Conf, r.Tun = string(b), true
	}
	path, err := tokenPath(false)
	if err != nil {
		return err
	}
	token, err := os.ReadFile(path)
	if err != nil {
		return fmt.Errorf("daemon is not running (%w)", err)
	}
	r.Token = strings.TrimSpace(string(token))

	conn, err := net.DialTimeout("tcp", addr, time.Second)
	if err != nil {
		return fmt.Errorf("daemon is not running (%w)", err)
	}
	defer conn.Close()
	if err := json.NewEncoder(conn).Encode(r); err != nil {
		return err
	}
	line, err := bufio.NewReader(conn).ReadString('\n')
	if err != nil {
		return err
	}
	fmt.Print(line)
	var res Response
	if err := json.Unmarshal([]byte(line), &res); err != nil {
		return err
	}
	if !res.OK {
		return errors.New(res.Error)
	}
	return nil
}

func main() {
	var err error
	switch {
	case len(os.Args) > 1 && os.Args[1] == "serve":
		err = serve()
	case len(os.Args) > 1 && os.Args[1] == "ctl":
		err = ctl(os.Args[2:])
	default:
		err = errors.New("usage: bypassd serve | bypassd ctl <command>")
	}
	if err != nil {
		fmt.Fprintln(os.Stderr, "bypassd:", err)
		os.Exit(1)
	}
}
