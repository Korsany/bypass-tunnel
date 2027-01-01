//! Fair benchmark comparing smoltcp 0.12 against Go gVisor (core/cmd/netbench).
//! Identical buffer sizes (256 KiB TCP, 16 KiB concurrency), identical deterministic
//! xorshift64 drop model, real wall-clock RTT delay, both upload and download.

use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::{tcp, udp};
use smoltcp::time::Instant;
use smoltcp::wire::{
    HardwareAddress, IpAddress, IpCidr, IpEndpoint, IpProtocol, Ipv4Address, Ipv4Packet,
    Ipv6Address, Ipv6Packet, TcpPacket, UdpPacket,
};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration as WallDuration, Instant as WallInstant};

const TCP_BUF: usize = 256 * 1024;
const UDP_META: usize = 16;
const UDP_BUF: usize = 16 * 1024;
const RNG_SEED: u64 = 0xDEAD_BEEF_CAFE_BABE;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn should_drop(&mut self, loss_bps: u64) -> bool {
        loss_bps > 0 && (self.next() % 10_000) < loss_bps
    }
}

struct Wire {
    delay_us: i64,
    loss_bps: u64,
    rng: Rng,
    q: VecDeque<(i64, Vec<u8>)>,
    sent: u64,
    dropped: u64,
}

impl Wire {
    fn new(delay_us: i64, loss_bps: u64, seed: u64) -> Self {
        Self { delay_us, loss_bps, rng: Rng(seed), q: VecDeque::new(), sent: 0, dropped: 0 }
    }
    fn push(&mut self, now_us: i64, pkt: Vec<u8>) {
        self.sent += 1;
        if self.rng.should_drop(self.loss_bps) {
            self.dropped += 1;
            return;
        }
        self.q.push_back((now_us + self.delay_us, pkt));
    }
    fn drain_ready(&mut self, now_us: i64, dst: &mut VecDeque<Vec<u8>>) {
        while let Some((at, _)) = self.q.front() {
            if *at <= now_us {
                let (_, pkt) = self.q.pop_front().unwrap();
                dst.push_back(pkt);
            } else {
                break;
            }
        }
    }
    fn next_due_us(&self) -> Option<i64> {
        self.q.front().map(|(at, _)| *at)
    }
}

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
    s.set_congestion_control(tcp::CongestionControl::Reno);
    s.set_reno_initial_window(10);
    s.set_reno_appropriate_byte_counting(true);
    s.set_loss_recovery(true);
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

fn intercept_syn_and_udp(
    pkt: &[u8],
    p_socks: &mut SocketSet<'_>,
    tcp_flows: &mut HashMap<FlowKey, SocketHandle>,
    udp_flows: &mut HashMap<FlowKey, SocketHandle>,
    dns_hits: &mut usize,
    tcp_buf_sz: usize,
) {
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

#[derive(Clone, Copy)]
enum Dir {
    Upload,   // client -> proxy
    Download, // proxy -> client
}

impl Dir {
    fn label(self) -> &'static str {
        match self {
            Dir::Upload => "up",
            Dir::Download => "down",
        }
    }
}

struct BenchRes {
    mibs: f64,
    elapsed_s: f64,
    max_pkt: usize,
    c2p_sent: u64,
    c2p_drop: u64,
    p2c_sent: u64,
    p2c_drop: u64,
}

fn bench_tcp(mtu: usize, total_bytes: usize, rtt_ms: i64, loss_bps: u64, dir: Dir) -> BenchRes {
    let one_way_us = (rtt_ms * 1000) / 2;
    let t0 = WallInstant::now();
    let start = Instant::from_micros(0);

    let mut c_dev = MemDev::new(mtu);
    let mut p_dev = MemDev::new(mtu);
    let mut c_iface = make_iface(&mut c_dev, start, false);
    let mut p_iface = make_iface(&mut p_dev, start, true);
    let mut c_socks = SocketSet::new(vec![]);
    let mut p_socks = SocketSet::new(vec![]);
    let mut tcp_flows = HashMap::new();
    let mut udp_flows = HashMap::new();
    let mut dns_hits = 0usize;

    // Distinct seeds per direction so drop streams are independent & reproducible.
    let mut c2p = Wire::new(one_way_us, loss_bps, RNG_SEED);
    let mut p2c = Wire::new(one_way_us, loss_bps, RNG_SEED ^ 0x5555_5555_AAAA_AAAA);

    let mut c_sock = tcp::Socket::new(
        tcp::SocketBuffer::new(vec![0u8; TCP_BUF]),
        tcp::SocketBuffer::new(vec![0u8; TCP_BUF]),
    );
    c_sock.set_congestion_control(tcp::CongestionControl::Reno);
    c_sock.set_reno_initial_window(10);
    c_sock.set_reno_appropriate_byte_counting(true);
    c_sock.set_loss_recovery(true);
    c_sock.set_ack_delay(None);
    c_sock.set_nagle_enabled(false);
    let dst = IpEndpoint::new(IpAddress::v4(1, 1, 1, 1), 443);
    let c_h = c_socks.add(c_sock);
    c_socks.get_mut::<tcp::Socket>(c_h).connect(c_iface.context(), dst, 40000).unwrap();

    let payload = vec![0xABu8; 32 * 1024];
    let mut recv_buf = vec![0u8; 32 * 1024];
    let mut sent = 0usize;
    let mut recvd = 0usize;
    let mut p_h: Option<SocketHandle> = None;

    let deadline = WallDuration::from_secs(60);
    while recvd < total_bytes {
        if t0.elapsed() > deadline {
            let cs = c_socks.get::<tcp::Socket>(c_h);
            let ps_info = p_h.map(|h| {
                let ps = p_socks.get::<tcp::Socket>(h);
                format!("p={:?}(sq={},rq={})", ps.state(), ps.send_queue(), ps.recv_queue())
            }).unwrap_or_else(|| "p=none".into());
            eprintln!(
                "TIMEOUT rtt={rtt_ms} loss_bps={loss_bps} dir={} sent={sent}/{total_bytes} recvd={recvd}/{total_bytes} c={:?}(sq={},rq={}) {ps_info}",
                dir.label(), cs.state(), cs.send_queue(), cs.recv_queue()
            );
            break;
        }
        let now_us = t0.elapsed().as_micros() as i64;
        let now = Instant::from_micros(now_us);

        c2p.drain_ready(now_us, &mut p_dev.rx);
        p2c.drain_ready(now_us, &mut c_dev.rx);

        for pkt in &p_dev.rx {
            intercept_syn_and_udp(pkt, &mut p_socks, &mut tcp_flows, &mut udp_flows, &mut dns_hits, TCP_BUF);
        }
        if p_h.is_none() {
            p_h = tcp_flows.values().copied().next();
        }

        c_iface.poll(now, &mut c_dev, &mut c_socks);
        p_iface.poll(now, &mut p_dev, &mut p_socks);

        while let Some(pkt) = c_dev.tx.pop_front() {
            c2p.push(now_us, pkt);
        }
        while let Some(pkt) = p_dev.tx.pop_front() {
            p2c.push(now_us, pkt);
        }

        match dir {
            Dir::Upload => {
                let cs = c_socks.get_mut::<tcp::Socket>(c_h);
                while cs.can_send() && sent < total_bytes {
                    let chunk = (total_bytes - sent).min(payload.len());
                    match cs.send_slice(&payload[..chunk]) {
                        Ok(n) if n > 0 => sent += n,
                        _ => break,
                    }
                }
                if let Some(h) = p_h {
                    let ps = p_socks.get_mut::<tcp::Socket>(h);
                    while ps.can_recv() {
                        match ps.recv_slice(&mut recv_buf) {
                            Ok(n) if n > 0 => recvd += n,
                            _ => break,
                        }
                    }
                }
            }
            Dir::Download => {
                if let Some(h) = p_h {
                    let ps = p_socks.get_mut::<tcp::Socket>(h);
                    while ps.can_send() && sent < total_bytes {
                        let chunk = (total_bytes - sent).min(payload.len());
                        match ps.send_slice(&payload[..chunk]) {
                            Ok(n) if n > 0 => sent += n,
                            _ => break,
                        }
                    }
                }
                let cs = c_socks.get_mut::<tcp::Socket>(c_h);
                while cs.can_recv() {
                    match cs.recv_slice(&mut recv_buf) {
                        Ok(n) if n > 0 => recvd += n,
                        _ => break,
                    }
                }
            }
        }

        // Poll once more if we queued data, so segments hit the wire without extra wait.
        c_iface.poll(now, &mut c_dev, &mut c_socks);
        p_iface.poll(now, &mut p_dev, &mut p_socks);
        while let Some(pkt) = c_dev.tx.pop_front() {
            c2p.push(now_us, pkt);
        }
        while let Some(pkt) = p_dev.tx.pop_front() {
            p2c.push(now_us, pkt);
        }

        if rtt_ms > 0 || loss_bps > 0 {
            let now2_us = t0.elapsed().as_micros() as i64;
            let now2 = Instant::from_micros(now2_us);
            let mut wait_us = 2_000i64;
            if let Some(at) = c2p.next_due_us() {
                wait_us = wait_us.min(at - now2_us);
            }
            if let Some(at) = p2c.next_due_us() {
                wait_us = wait_us.min(at - now2_us);
            }
            if let Some(d) = c_iface.poll_delay(now2, &c_socks) {
                wait_us = wait_us.min(d.total_micros() as i64);
            }
            if let Some(d) = p_iface.poll_delay(now2, &p_socks) {
                wait_us = wait_us.min(d.total_micros() as i64);
            }
            if wait_us > 150 {
                std::thread::sleep(WallDuration::from_micros(wait_us.min(5_000) as u64));
            }
        }
    }

    let elapsed_s = t0.elapsed().as_secs_f64();
    let mibs = (recvd as f64 / (1024.0 * 1024.0)) / elapsed_s;
    let max_pkt = c_dev.max_tx_len.max(p_dev.max_tx_len);
    assert!(max_pkt <= mtu, "packet {max_pkt} exceeded MTU {mtu}");
    BenchRes {
        mibs,
        elapsed_s,
        max_pkt,
        c2p_sent: c2p.sent,
        c2p_drop: c2p.dropped,
        p2c_sent: p2c.sent,
        p2c_drop: p2c.dropped,
    }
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

    let idle_delay = p_iface.poll_delay(now, &p_socks);
    assert!(idle_delay.is_none(), "expected no idle wakeup timer, got {idle_delay:?}");

    let flow_buf = 16 * 1024;
    let mut c_tcp = Vec::new();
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

    let mut ok_tcp = 0usize;
    let mut ok_udp = 0usize;
    let mut buf = [0u8; 2048];
    for step in 0..1500i64 {
        let t = Instant::from_millis(step);
        c_iface.poll(t, &mut c_dev, &mut c_socks);
        for pkt in &c_dev.tx {
            intercept_syn_and_udp(pkt, &mut p_socks, &mut tcp_flows, &mut udp_flows, &mut dns_hits, flow_buf);
        }
        while let Some(pkt) = c_dev.tx.pop_front() {
            p_dev.rx.push_back(pkt);
        }
        p_iface.poll(t, &mut p_dev, &mut p_socks);
        while let Some(pkt) = p_dev.tx.pop_front() {
            c_dev.rx.push_back(pkt);
        }
        c_iface.poll(t, &mut c_dev, &mut c_socks);

        for &ph in udp_flows.values() {
            let ps = p_socks.get_mut::<udp::Socket>(ph);
            if let Ok((data, meta)) = ps.recv() {
                let copy = data.to_vec();
                let _ = ps.send_slice(&copy, meta.endpoint);
            }
        }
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
    println!("CONCURRENCY: tcp={ok_tcp}/256 udp={ok_udp}/100 dns_hits={dns_hits} idle_poll={idle_delay:?} max_pkt={max_pkt} VmRSS={rss} KiB VmHWM={hwm} KiB");
    assert_eq!(ok_tcp, 256);
    assert_eq!(ok_udp, 100);
    assert!(dns_hits >= 20);
}

fn main() {
    let (r0, _) = rss_kb();
    println!("STACK=xray-smoltcp-0.14.4 CC=reno+iw10+abc+sack BUF=256KiB RSS_START={r0} KiB");

    test_udp_dns_and_concurrency();

    let scenarios: &[(i64, u64, usize, usize)] = &[
        // (rtt_ms, loss_bps, mtu, total_bytes)
        (0, 0, 1280, 16 * 1024 * 1024),
        (0, 0, 1400, 16 * 1024 * 1024),
        (50, 0, 1280, 2 * 1024 * 1024),
        (50, 100, 1280, 2 * 1024 * 1024),
        (50, 300, 1280, 2 * 1024 * 1024),
        (150, 100, 1280, 2 * 1024 * 1024),
        (150, 300, 1280, 2 * 1024 * 1024),
        (150, 300, 1400, 2 * 1024 * 1024),
    ];

    for &(rtt, loss_bps, mtu, total) in scenarios {
        for dir in [Dir::Upload, Dir::Download] {
            let r = bench_tcp(mtu, total, rtt, loss_bps, dir);
            println!(
                "TCP mtu={mtu} rtt={rtt}ms loss={:.1}% dir={} size={}MiB: {:.2} MiB/s ({:.2}s) max_pkt={} c2p={}/{} p2c={}/{}",
                loss_bps as f64 / 100.0,
                dir.label(),
                total / (1024 * 1024),
                r.mibs,
                r.elapsed_s,
                r.max_pkt,
                r.c2p_drop,
                r.c2p_sent,
                r.p2c_drop,
                r.p2c_sent,
            );
        }
    }
    let (rss, hwm) = rss_kb();
    println!("RSS_END={rss} KiB VmHWM={hwm} KiB");
}
