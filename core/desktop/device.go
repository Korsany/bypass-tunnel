//go:build !android

// Package desktop holds the Linux/Windows platform layer: TUN device, routes, socket protection.
package desktop

import (
	"errors"
	"io"
	"sync"

	"github.com/amnezia-vpn/amneziawg-go/v3/tun"
)

const (
	MTU      = 1420
	headroom = 16
	bufSize  = headroom + 2048
)

// device adapts the batched tun.Device to one IP packet per Read/Write.
type device struct {
	dev     tun.Device
	bufs    [][]byte
	sizes   []int
	n, next int

	wmu  sync.Mutex
	wbuf []byte
}

func openDevice(name string) (tun.Device, io.ReadWriteCloser, error) {
	dev, err := tun.CreateTUN(name, MTU)
	if err != nil {
		return nil, nil, err
	}
	go func() {
		for range dev.Events() {
		}
	}()
	d := &device{dev: dev, wbuf: make([]byte, bufSize)}
	d.bufs = make([][]byte, dev.BatchSize())
	d.sizes = make([]int, len(d.bufs))
	for i := range d.bufs {
		d.bufs[i] = make([]byte, bufSize)
	}
	return dev, d, nil
}

func (d *device) Read(p []byte) (int, error) {
	for {
		for d.next < d.n {
			i := d.next
			d.next++
			if d.sizes[i] > 0 {
				return copy(p, d.bufs[i][headroom:headroom+d.sizes[i]]), nil
			}
		}
		n, err := d.dev.Read(d.bufs, d.sizes, headroom)
		if err != nil && !errors.Is(err, tun.ErrTooManySegments) {
			return 0, err
		}
		d.n, d.next = n, 0
	}
}

func (d *device) Write(p []byte) (int, error) {
	if len(p) > bufSize-headroom {
		return 0, io.ErrShortWrite
	}
	d.wmu.Lock()
	defer d.wmu.Unlock()
	copy(d.wbuf[headroom:], p)
	if _, err := d.dev.Write([][]byte{d.wbuf[:headroom+len(p)]}, headroom); err != nil {
		return 0, err
	}
	return len(p), nil
}

func (d *device) Close() error { return d.dev.Close() }
