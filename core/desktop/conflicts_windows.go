package desktop

import (
	"fmt"
	"os"
	"strings"
	"time"
	"unsafe"

	"golang.org/x/sys/windows"
	"golang.org/x/sys/windows/svc"
	"golang.org/x/sys/windows/svc/mgr"
)

func listProcesses() (map[int]string, error) {
	snap, err := windows.CreateToolhelp32Snapshot(windows.TH32CS_SNAPPROCESS, 0)
	if err != nil {
		return nil, err
	}
	defer windows.CloseHandle(snap)
	out := map[int]string{}
	var e windows.ProcessEntry32
	e.Size = uint32(unsafe.Sizeof(e))
	for err = windows.Process32First(snap, &e); err == nil; err = windows.Process32Next(snap, &e) {
		if pid := int(e.ProcessID); pid != os.Getpid() {
			out[pid] = windows.UTF16ToString(e.ExeFile[:])
		}
	}
	return out, nil
}

// openSCM asks only for the rights it needs, so scanning works without administrator.
func openSCM(access uint32) (*mgr.Mgr, error) {
	h, err := windows.OpenSCManager(nil, nil, access)
	if err != nil {
		return nil, err
	}
	return &mgr.Mgr{Handle: h}, nil
}

func openService(m *mgr.Mgr, name string, access uint32) (*mgr.Service, error) {
	p, err := windows.UTF16PtrFromString(name)
	if err != nil {
		return nil, err
	}
	h, err := windows.OpenService(m.Handle, p, access)
	if err != nil {
		return nil, err
	}
	return &mgr.Service{Name: name, Handle: h}, nil
}

// listServices returns running services.
func listServices() []string {
	m, err := openSCM(windows.SC_MANAGER_CONNECT | windows.SC_MANAGER_ENUMERATE_SERVICE)
	if err != nil {
		return nil
	}
	defer m.Disconnect()
	names, err := m.ListServices()
	if err != nil {
		return nil
	}
	var out []string
	for _, name := range names {
		s, err := openService(m, name, windows.SERVICE_QUERY_STATUS)
		if err != nil {
			continue
		}
		if st, err := s.Query(); err == nil && st.State != svc.Stopped {
			out = append(out, name)
		}
		s.Close()
	}
	return out
}

func stopService(name string) error {
	m, err := openSCM(windows.SC_MANAGER_CONNECT)
	if err != nil {
		return err
	}
	defer m.Disconnect()
	s, err := openService(m, name, windows.SERVICE_STOP|windows.SERVICE_QUERY_STATUS)
	if err != nil {
		return fmt.Errorf("служба %s: %w (нужны права администратора)", name, err)
	}
	defer s.Close()
	st, err := s.Control(svc.Stop)
	for i := 0; err == nil && st.State != svc.Stopped && i < 50; i++ {
		time.Sleep(100 * time.Millisecond)
		st, err = s.Query()
	}
	if err != nil || st.State != svc.Stopped {
		return fmt.Errorf("служба %s не остановилась: %v", name, err)
	}
	return nil
}

func stopProcess(pid int, names []string) error {
	h, err := windows.OpenProcess(windows.PROCESS_TERMINATE|windows.PROCESS_QUERY_LIMITED_INFORMATION|windows.SYNCHRONIZE, false, uint32(pid))
	if err != nil {
		if now, e := listProcesses(); e == nil && now[pid] == "" {
			return nil // already gone, for example together with its service
		}
		return fmt.Errorf("pid %d: %w (нужны права администратора)", pid, err)
	}
	defer windows.CloseHandle(h)
	// The handle pins the PID; make sure it still is the program we listed.
	if now, err := listProcesses(); err != nil || !matches(normalize(now[pid]), names) {
		return err
	}
	if err := windows.TerminateProcess(h, 1); err != nil {
		return fmt.Errorf("pid %d: %w", pid, err)
	}
	_, err = windows.WaitForSingleObject(h, 2000)
	return err
}

func startService(name string) error {
	m, err := openSCM(windows.SC_MANAGER_CONNECT)
	if err != nil {
		return err
	}
	defer m.Disconnect()
	s, err := openService(m, name, windows.SERVICE_START|windows.SERVICE_QUERY_STATUS)
	if err != nil {
		return fmt.Errorf("служба %s: %w (нужны права администратора)", name, err)
	}
	defer s.Close()
	if err := s.Start(); err != nil {
		return fmt.Errorf("служба %s не запустилась: %w", name, err)
	}
	return nil
}

func cleanupZapretResiduals() {}

func isOwnService(low string) bool {
	return low == "bypass-tunneld" || low == "bypass-tunnel" || low == "bypasstunnel"
}

func isOwnProcess(pid int) bool {
	if pid == os.Getpid() {
		return true
	}
	h, err := windows.OpenProcess(windows.PROCESS_QUERY_LIMITED_INFORMATION, false, uint32(pid))
	if err != nil {
		return false
	}
	defer windows.CloseHandle(h)
	buf := make([]uint16, 1024)
	n := uint32(len(buf))
	if err := windows.QueryFullProcessImageName(h, 0, &buf[0], &n); err != nil {
		return false
	}
	exe := strings.ToLower(windows.UTF16ToString(buf[:n]))
	pf := strings.ToLower(strings.TrimRight(os.Getenv("ProgramFiles"), `\`))
	return pf != "" && strings.HasPrefix(exe, pf+`\bypasstunnel\`)
}

