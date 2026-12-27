package netstack

import (
	"errors"
	"io"
)

func openFD(int) (io.ReadWriteCloser, error) {
	return nil, errors.New("TUN file descriptors are not available on Windows: set Config.Device")
}
