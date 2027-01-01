package dpi

import (
	"strings"
	"testing"
	"time"
)

func TestProbeRules(t *testing.T) {
	silent := probeTarget{anyStatus: true}
	if !silent.passes(404, 0) || silent.passes(0, 0) {
		t.Fatal("anyStatus must pass on any answer and only on an answer")
	}
	if _, total := probeTimeouts("auto_chain"); total != 10*time.Second {
		t.Fatal("chain preset must get the long timeout")
	}
	if _, total := probeTimeouts("-o1 -r1+s -a1"); total != 5*time.Second {
		t.Fatal("single strategy keeps the short timeout")
	}
	if strings.Contains(LookupPreset("auto_chain").Args, "-s1 -f-1") {
		t.Fatal("split-before-fake is back in auto_chain")
	}
}

func TestAutoChainStarts(t *testing.T) {
	e := &Engine{}
	if err := e.Start("127.0.0.1:18089", "auto_chain", t.TempDir(), nil); err != nil {
		t.Fatal(err)
	}
	time.Sleep(300 * time.Millisecond)
	if !e.IsRunning() {
		t.Fatal("ciadpi exited")
	}
	e.Stop()
}
