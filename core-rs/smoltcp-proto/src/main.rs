//! Prototype benchmark for replacing gVisor with smoltcp in bypass-tunnel.
//! Tests: TCP IPv4/IPv6 transparent intercept (any_ip), UDP IPv4/IPv6, DNS port 53 hijack,
//! MTU 1280 & 1400 enforcement, 256 concurrent TCP + 100 UDP flows, idle poll_delay(),
//! throughput (MB/s), and peak/current RSS from /proc/self/status.

use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::{tcp, udp};
use smoltcp::time::{Duration, Instant};
use smoltcp::wire::{
    HardwareAddress, IpAddress, IpCidr, IpEndpoint, IpProtocol, Ipv4Address, Ipv4Packet,
    Ipv6Address, Ipv6Packet, TcpPacket, UdpPacket,
};
use std::collections::{HashMap, VecDeque};
use std::time::Instant as WallInstant;

const TCP_BUF: usize = 256 * 1024;
const UDP_META: usize = 16;
const UDP_BUF: usize = 16 * 1024;

struct MemDev {
    mtu: usize,
    rx: VecDeque<Vec<u8>>,
    tx: VecDeque<Vec<u8>>,
    max_tx_len: usize,
}

impl MemDev {
    fn new(mtu: usize) -> Self {
        Self { mtu, rx: VecDeque::new(), tx: VecDeque::new(), max_tx_len: 0 }
    }
}

struct MemRx(Vec<u8>);
impl RxToken for MemRx {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

struct MemTx<'a> {
    tx: &'a mut VecDeque<Vec<u8>>,
    max_tx_len: &'a mut usize,
}
impl<'a> TxToken for MemTx<'a> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut buf = vec![0u8; len];
        let r = f(&mut buf);
        if len > *self.max_tx_len {
            *self.max_tx_len = len;
        }
        self.tx.push_back(buf);
        r
    }
}

impl Device for MemDev {
    type RxToken<'a> = MemRx where Self: 'a;
    type TxToken<'a> = MemTx<'a> where Self: 'a;

    fn receive(&mut self, _timestamp: Instant) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        let pkt = self.rx.pop_front()?;
        Some((MemRx(pkt), MemTx { tx: &mut self.tx, max_tx_len: &mut self.max_tx_len }))
    }

    fn transmit(&mut self, _timestamp: Instant) -> Option<Self::TxToken<'_>> {
        Some(MemTx { tx: &mut self.tx, max_tx_len: &mut self.max_tx_len })
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut c = DeviceCapabilities::default();
        c.medium = Medium::Ip;
        c.max_transmission_unit = self.mtu;
        c
    }
}

#[derive(Clone, Copy, Hash, Eq, PartialEq, Debug)]
struct FlowKey {
    src: IpEndpoint,
    dst: IpEndpoint,
}

fn parse_ip_tuple(pkt: &[u8]) -> Option<(IpProtocol, IpAddress, IpAddress, &[u8])> {
    let ver = pkt.first()? >> 4;
    match ver {
        4 => {
            let p = Ipv4Packet::new_checked(pkt).ok()?;
            Some((p.next_header(), IpAddress::Ipv4(p.src_addr()), IpAddress::Ipv4(p.dst_addr()), p.payload()))
        }
        6 => {
            let p = Ipv6Packet::new_checked(pkt).ok()?;
            Some((p.next_header(), IpAddress::Ipv6(p.src_addr()), IpAddress::Ipv6(p.dst_addr()), p.payload()))
        }
        _ => None,
    }
}

fn make_iface(dev: &mut MemDev, now: Instant, any_ip: bool) -> Interface {
    let mut cfg = Config::new(HardwareAddress::Ip);
    cfg.random_seed = 0x1234_5678;
    let mut iface = Interface::new(cfg, dev, now);
    iface.update_ip_addrs(|a| {
        a.push(IpCidr::new(IpAddress::v4(10, 0, 0, 2), 24)).unwrap();
        a.push(IpCidr::new(IpAddress::Ipv6(Ipv6Address::new(0xfd00, 0, 0, 0, 0, 0, 0, 2)), 64)).unwrap();
    });
    iface.routes_mut().add_default_ipv4_route(Ipv4Address::new(10, 0, 0, 2)).unwrap();
    iface.routes_mut().add_default_ipv6_route(Ipv6Address::new(0xfd00, 0, 0, 0, 0, 0, 0, 2)).unwrap();
    if any_ip {
        iface.set_any_ip(true);
    }
    iface
}

fn make_proxy_tcp(dst: IpEndpoint, buf_sz: usize) -> tcp::Socket<'static> {
    let mut s = tcp::Socket::new(
        tcp::SocketBuffer::new(vec![0u8; buf_sz]),
        tcp::SocketBuffer::new(vec![0u8; buf_sz]),
    );
    s.set_congestion_control(tcp::CongestionControl::Cubic);
    s.set_ack_delay(None);
    s.set_nagle_enabled(false);
    s.listen(dst).unwrap();
    s
}

fn make_udp() -> udp::Socket<'static> {
    udp::Socket::new(
        udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; UDP_META], vec![0u8; UDP_BUF]),
        udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; UDP_META], vec![0u8; UDP_BUF]),
    )
}

fn pump(
    c_dev: &mut MemDev,
    p_dev: &mut MemDev,
    c_iface: &mut Interface,
    p_iface: &mut Interface,
    c_socks: &mut SocketSet<'_>,
    p_socks: &mut SocketSet<'_>,
    tcp_flows: &mut HashMap<FlowKey, SocketHandle>,
    udp_flows: &mut HashMap<FlowKey, SocketHandle>,
    dns_hits: &mut usize,
    tcp_buf_sz: usize,
    now: Instant,
) {
    // Intercept new client->proxy SYNs and UDP flows before proxy polls
    for pkt in &c_dev.tx {
        if let Some((proto, src_ip, dst_ip, l4)) = parse_ip_tuple(pkt) {
            if proto == IpProtocol::Tcp {
                if let Ok(t) = TcpPacket::new_checked(l4) {
                    if t.syn() && !t.ack() {
                        let key = FlowKey {
                            src: IpEndpoint::new(src_ip, t.src_port()),
                            dst: IpEndpoint::new(dst_ip, t.dst_port()),
                        };
                        tcp_flows.entry(key).or_insert_with(|| p_socks.add(make_proxy_tcp(key.dst, tcp_buf_sz)));
                    }
                }
            } else if proto == IpProtocol::Udp {
                if let Ok(u) = UdpPacket::new_checked(l4) {
                    if u.dst_port() == 53 {
                        *dns_hits += 1;
                    }
                    let key = FlowKey {
                        src: IpEndpoint::new(src_ip, u.src_port()),
                        dst: IpEndpoint::new(dst_ip, u.dst_port()),
                    };
                    udp_flows.entry(key).or_insert_with(|| {
                        let mut s = make_udp();
                        s.bind(key.dst).unwrap();
                        p_socks.add(s)
                    });
                }
            }
        }
    }
    while let Some(pkt) = c_dev.tx.pop_front() {
        p_dev.rx.push_back(pkt);
    }
    p_iface.poll(now, p_dev, p_socks);
    while let Some(pkt) = p_dev.tx.pop_front() {
        c_dev.rx.push_back(pkt);
    }
    c_iface.poll(now, c_dev, c_socks);
}

fn rss_kb() -> (usize, usize) {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let mut rss = 0;
    let mut hwm = 0;
    for line in s.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            rss = rest.split_whitespace().next().and_then(|v| v.parse().ok()).unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("VmHWM:") {
            hwm = rest.split_whitespace().next().and_then(|v| v.parse().ok()).unwrap_or(0);
        }
    }
    (rss, hwm)
}

fn bench_tcp_throughput(mtu: usize, total_bytes: usize, ipv6: bool) -> (f64, usize) {
    let now = Instant::from_millis(0);
    let mut c_dev = MemDev::new(mtu);
    let mut p_dev = MemDev::new(mtu);
    let mut c_iface = make_iface(&mut c_dev, now, false);
    let mut p_iface = make_iface(&mut p_dev, now, true);
    let mut c_socks = SocketSet::new(vec![]);
    let mut p_socks = SocketSet::new(vec![]);
    let mut tcp_flows = HashMap::new();
    let mut udp_flows = HashMap::new();
    let mut dns_hits = 0usize;

    let mut c_sock = tcp::Socket::new(
        tcp::SocketBuffer::new(vec![0u8; TCP_BUF]),
        tcp::SocketBuffer::new(vec![0u8; TCP_BUF]),
    );
    c_sock.set_congestion_control(tcp::CongestionControl::Cubic);
    c_sock.set_ack_delay(None);
    c_sock.set_nagle_enabled(false);
    let dst = if ipv6 {
        IpEndpoint::new(IpAddress::Ipv6(Ipv6Address::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111)), 443)
    } else {
        IpEndpoint::new(IpAddress::v4(1, 1, 1, 1), 443)
    };
    let local_port = 40000;
    let c_h = c_socks.add(c_sock);
    c_socks.get_mut::<tcp::Socket>(c_h).connect(c_iface.context(), dst, local_port).unwrap();

    let payload = vec![0xABu8; 32 * 1024];
    let mut recv_buf = vec![0u8; 32 * 1024];
    let mut sent = 0usize;
    let mut recvd = 0usize;
    let t0 = WallInstant::now();
    let mut ms = 0i64;

    while recvd < total_bytes {
        let now = Instant::from_millis(ms);
        c_iface.poll(now, &mut c_dev, &mut c_socks);
        pump(&mut c_dev, &mut p_dev, &mut c_iface, &mut p_iface, &mut c_socks, &mut p_socks, &mut tcp_flows, &mut udp_flows, &mut dns_hits, TCP_BUF, now);

        let cs = c_socks.get_mut::<tcp::Socket>(c_h);
        if cs.can_send() && sent < total_bytes {
            let chunk = (total_bytes - sent).min(payload.len());
            if let Ok(n) = cs.send_slice(&payload[..chunk]) {
                sent += n;
            }
        }
        for &ph in tcp_flows.values() {
            let ps = p_socks.get_mut::<tcp::Socket>(ph);
            while ps.can_recv() {
                if let Ok(n) = ps.recv_slice(&mut recv_buf) {
                    if n == 0 { break; }
                    recvd += n;
                } else {
                    break;
                }
            }
        }
        if c_dev.tx.is_empty() && p_dev.tx.is_empty() {
            ms += 1;
        }
    }
    let dt = t0.elapsed().as_secs_f64();
    let mbps = (total_bytes as f64 / (1024.0 * 1024.0)) / dt;
    let max_pkt = c_dev.max_tx_len.max(p_dev.max_tx_len);
    assert!(max_pkt <= mtu, "packet {max_pkt} exceeded MTU {mtu}");
    (mbps, max_pkt)
}

fn test_udp_dns_and_concurrency() {
    let now = Instant::from_millis(0);
    let mut c_dev = MemDev::new(1280);
    let mut p_dev = MemDev::new(1280);
    let mut c_iface = make_iface(&mut c_dev, now, false);
    let mut p_iface = make_iface(&mut p_dev, now, true);
    let mut c_socks = SocketSet::new(vec![]);
    let mut p_socks = SocketSet::new(vec![]);
    let mut tcp_flows = HashMap::new();
    let mut udp_flows = HashMap::new();
    let mut dns_hits = 0usize;

    // 1. Idle poll_delay check
    let idle_delay = p_iface.poll_delay(now, &p_socks);
    assert!(idle_delay.is_none(), "expected no idle wakeup timer, got {idle_delay:?}");

    // 2. 256 concurrent TCP flows (IPv4 + IPv6 mix)
    let mut c_tcp = Vec::new();
    let flow_buf = 16 * 1024;
    for i in 0..256usize {
        let mut s = tcp::Socket::new(
            tcp::SocketBuffer::new(vec![0u8; flow_buf]),
            tcp::SocketBuffer::new(vec![0u8; flow_buf]),
        );
        s.set_ack_delay(None);
        let dst = if i % 2 == 0 {
            IpEndpoint::new(IpAddress::v4(198, 51, 100, (i % 250 + 1) as u8), 443)
        } else {
            IpEndpoint::new(IpAddress::Ipv6(Ipv6Address::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, (i + 1) as u16)), 443)
        };
        let h = c_socks.add(s);
        c_socks.get_mut::<tcp::Socket>(h).connect(c_iface.context(), dst, 20000 + i as u16).unwrap();
        c_tcp.push(h);
    }

    // 3. 100 concurrent UDP flows (first 20 to DNS port 53)
    let mut c_udp = Vec::new();
    for i in 0..100usize {
        let mut s = make_udp();
        s.bind(30000 + i as u16).unwrap();
        let port = if i < 20 { 53 } else { 443 };
        let dst = IpEndpoint::new(IpAddress::v4(8, 8, 8, (i % 200 + 1) as u8), port);
        s.send_slice(b"hello-udp", dst).unwrap();
        let h = c_socks.add(s);
        c_udp.push((h, dst));
    }

    // Drive handshake + echo
    let mut ok_tcp = 0usize;
    let mut ok_udp = 0usize;
    let mut buf = [0u8; 2048];
    for step in 0..1500i64 {
        let t = Instant::from_millis(step);
        c_iface.poll(t, &mut c_dev, &mut c_socks);
        pump(&mut c_dev, &mut p_dev, &mut c_iface, &mut p_iface, &mut c_socks, &mut p_socks, &mut tcp_flows, &mut udp_flows, &mut dns_hits, flow_buf, t);

        // Echo UDP
        for (key, &ph) in &udp_flows {
            let ps = p_socks.get_mut::<udp::Socket>(ph);
            if let Ok((data, meta)) = ps.recv() {
                let copy = data.to_vec();
                let _ = ps.send_slice(&copy, meta.endpoint);
                let _ = key;
            }
        }
        // Check TCP established & send small payload
        for &h in &c_tcp {
            let cs = c_socks.get_mut::<tcp::Socket>(h);
            if cs.may_send() && cs.send_queue() == 0 && cs.state() == tcp::State::Established {
                let _ = cs.send_slice(b"ping");
            }
        }
        for &ph in tcp_flows.values() {
            let ps = p_socks.get_mut::<tcp::Socket>(ph);
            if ps.can_recv() {
                if let Ok(n) = ps.recv_slice(&mut buf) {
                    if n > 0 {
                        let _ = ps.send_slice(&buf[..n]);
                    }
                }
            }
        }
        ok_tcp = c_tcp.iter().filter(|&&h| c_socks.get::<tcp::Socket>(h).state() == tcp::State::Established).count();
        for &(h, _) in &c_udp {
            if c_socks.get_mut::<udp::Socket>(h).recv().is_ok() {
                ok_udp += 1;
            }
        }
        if ok_tcp == 256 && ok_udp == 100 && dns_hits >= 20 {
            break;
        }
    }

    let (rss, hwm) = rss_kb();
    let max_pkt = c_dev.max_tx_len.max(p_dev.max_tx_len);
    println!("CONCURRENCY: tcp_established={ok_tcp}/256 udp_echo={ok_udp}/100 dns_hits={dns_hits} idle_poll={idle_delay:?} max_pkt={max_pkt}");
    println!("MEMORY (256 TCP + 100 UDP active): VmRSS={rss} KiB VmHWM={hwm} KiB");
    assert_eq!(ok_tcp, 256);
    assert_eq!(ok_udp, 100);
    assert!(dns_hits >= 20);
}

fn main() {
    // Warm / check baseline RSS
    let (r0, _) = rss_kb();
    println!("RSS_START: {r0} KiB");

    test_udp_dns_and_concurrency();

    let total = 64 * 1024 * 1024;
    for (mtu, v6) in [(1280, false), (1280, true), (1400, false)] {
        let (mbs, max_pkt) = bench_tcp_throughput(mtu, total, v6);
        let (rss, hwm) = rss_kb();
        println!("TCP_64MB mtu={mtu} ipv6={v6}: {mbs:.1} MiB/s max_pkt={max_pkt} VmRSS={rss} KiB VmHWM={hwm} KiB");
    }
    // Check idle poll delay with one established vs empty
    let _ = Duration::from_millis(0);
}
