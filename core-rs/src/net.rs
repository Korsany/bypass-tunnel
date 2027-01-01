//! Protected socket helpers: call `protect(fd)` before `connect()` so Android
//! VpnService never routes outbound core sockets back into the TUN interface.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::os::fd::FromRawFd;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub type ProtectFn = Arc<dyn Fn(i32) -> bool + Send + Sync>;

pub fn clear_timeouts(stream: &TcpStream) -> io::Result<()> {
    stream.set_read_timeout(None)?;
    stream.set_write_timeout(None)?;
    Ok(())
}

fn to_sockaddr(addr: SocketAddr) -> (libc::sockaddr_storage, libc::socklen_t, i32) {
    let mut storage: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
    match addr {
        SocketAddr::V4(v4) => {
            let sin = libc::sockaddr_in {
                sin_family: libc::AF_INET as libc::sa_family_t,
                sin_port: v4.port().to_be(),
                sin_addr: libc::in_addr {
                    s_addr: u32::from_ne_bytes(v4.ip().octets()),
                },
                sin_zero: [0; 8],
            };
            unsafe {
                std::ptr::write(&mut storage as *mut _ as *mut libc::sockaddr_in, sin);
            }
            (
                storage,
                std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
                libc::AF_INET,
            )
        }
        SocketAddr::V6(v6) => {
            let sin6 = libc::sockaddr_in6 {
                sin6_family: libc::AF_INET6 as libc::sa_family_t,
                sin6_port: v6.port().to_be(),
                sin6_flowinfo: v6.flowinfo(),
                sin6_addr: libc::in6_addr {
                    s6_addr: v6.ip().octets(),
                },
                sin6_scope_id: v6.scope_id(),
            };
            unsafe {
                std::ptr::write(&mut storage as *mut _ as *mut libc::sockaddr_in6, sin6);
            }
            (
                storage,
                std::mem::size_of::<libc::sockaddr_in6>() as libc::socklen_t,
                libc::AF_INET6,
            )
        }
    }
}

pub fn connect_tcp_protected(
    addr: SocketAddr,
    timeout: Duration,
    protect: Option<&ProtectFn>,
) -> io::Result<TcpStream> {
    let (storage, len, domain) = to_sockaddr(addr);
    let fd = unsafe { libc::socket(domain, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let close_guard = FdGuard(fd);

    if let Some(p) = protect {
        if !p(fd) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("protect({fd}) rejected for tcp"),
            ));
        }
    }

    // Non-blocking connect so timeout is strictly respected.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL, 0) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }

    let rc = unsafe {
        libc::connect(
            fd,
            &storage as *const _ as *const libc::sockaddr,
            len,
        )
    };
    if rc != 0 {
        let err = io::Error::last_os_error();
        if err.raw_os_error() != Some(libc::EINPROGRESS)
            && err.raw_os_error() != Some(libc::EINTR)
        {
            return Err(err);
        }
        let deadline = if timeout.is_zero() {
            None
        } else {
            Instant::now().checked_add(timeout)
        };
        loop {
            let timeout_ms = match deadline {
                Some(dl) => {
                    let rem = dl.saturating_duration_since(Instant::now());
                    if rem.is_zero() {
                        return Err(io::Error::new(io::ErrorKind::TimedOut, "tcp connect timeout"));
                    }
                    rem.as_millis().clamp(1, i32::MAX as u128) as i32
                }
                None => -1,
            };
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLOUT,
                revents: 0,
            };
            let pr = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
            if pr == 0 {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "tcp connect timeout"));
            }
            if pr < 0 {
                let pe = io::Error::last_os_error();
                if pe.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                return Err(pe);
            }
            break;
        }
        let mut so_err: libc::c_int = 0;
        let mut optlen = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
        let gr = unsafe {
            libc::getsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_ERROR,
                &mut so_err as *mut _ as *mut libc::c_void,
                &mut optlen,
            )
        };
        if gr != 0 {
            return Err(io::Error::last_os_error());
        }
        if so_err != 0 {
            return Err(io::Error::from_raw_os_error(so_err));
        }
    }

    // Restore blocking mode for normal TcpStream read/write with SO_*TIMEO.
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let _ = unsafe {
        let one: libc::c_int = 1;
        libc::setsockopt(
            fd,
            libc::IPPROTO_TCP,
            libc::TCP_NODELAY,
            &one as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        )
    };

    let stream = unsafe { TcpStream::from_raw_fd(close_guard.release()) };
    let io_timeout = if timeout.is_zero() { None } else { Some(timeout) };
    stream.set_read_timeout(io_timeout)?;
    stream.set_write_timeout(io_timeout)?;
    Ok(stream)
}

pub fn connect_tcp_host_protected(
    host: &str,
    port: u16,
    timeout: Duration,
    protect: Option<&ProtectFn>,
) -> io::Result<TcpStream> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return connect_tcp_protected(SocketAddr::new(ip, port), timeout, protect);
    }
    let addrs: Vec<SocketAddr> = (host, port).to_socket_addrs()?.collect();
    if addrs.is_empty() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "no addresses"));
    }
    let deadline = if timeout.is_zero() {
        None
    } else {
        Instant::now().checked_add(timeout)
    };
    let mut last_err = io::Error::new(io::ErrorKind::Other, "connect failed");
    for addr in addrs {
        let rem = match deadline {
            Some(dl) => {
                let r = dl.saturating_duration_since(Instant::now());
                if r.is_zero() {
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "tcp connect timeout"));
                }
                r
            }
            None => Duration::ZERO,
        };
        match connect_tcp_protected(addr, rem, protect) {
            Ok(s) => return Ok(s),
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

pub fn bind_udp_protected(
    ipv6: bool,
    port: u16,
    protect: Option<&ProtectFn>,
) -> io::Result<UdpSocket> {
    let bind_addr = if ipv6 {
        SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), port)
    } else {
        SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port)
    };
    let (storage, len, domain) = to_sockaddr(bind_addr);
    let fd = unsafe { libc::socket(domain, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let close_guard = FdGuard(fd);
    if let Some(p) = protect {
        if !p(fd) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("protect({fd}) rejected for udp"),
            ));
        }
    }
    let rc = unsafe {
        libc::bind(
            fd,
            &storage as *const _ as *const libc::sockaddr,
            len,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { UdpSocket::from_raw_fd(close_guard.release()) })
}

pub fn connect_udp_protected(
    addr: SocketAddr,
    timeout: Duration,
    protect: Option<&ProtectFn>,
) -> io::Result<UdpSocket> {
    let sock = bind_udp_protected(addr.is_ipv6(), 0, protect)?;
    sock.connect(addr)?;
    let io_timeout = if timeout.is_zero() { None } else { Some(timeout) };
    sock.set_read_timeout(io_timeout)?;
    sock.set_write_timeout(io_timeout)?;
    Ok(sock)
}

struct FdGuard(libc::c_int);
impl FdGuard {
    fn release(self) -> libc::c_int {
        let fd = self.0;
        std::mem::forget(self);
        fd
    }
}
impl Drop for FdGuard {
    fn drop(&mut self) {
        if self.0 >= 0 {
            unsafe {
                libc::close(self.0);
            }
        }
    }
}
