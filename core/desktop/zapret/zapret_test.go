package zapret

import "testing"

func TestBadArchiveIsRejected(t *testing.T) {
	if err := unpack([]byte("not zapret"), sum, t.TempDir()); err == nil {
		t.Fatal("accepted")
	}
}
