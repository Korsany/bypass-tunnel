//! Fair AWG-side benchmark: awgtun in-process encrypt+decrypt throughput, handshake, RSS.
use awgtun::amnezia::*;
use awgtun::noise::{Tunn, TunnResult};
use awgtun::x25519::{PublicKey, StaticSecret};
use std::time::Instant;

fn ipv4(len: usize) -> Vec<u8> {
    let mut p = vec![0u8; len];
    p[0] = 0x45;
    p[2..4].copy_from_slice(&(len as u16).to_be_bytes());
    p[8] = 64;
    p[9] = 17;
    p[12..16].copy_from_slice(&[10, 0, 0, 2]);
    p[16..20].copy_from_slice(&[10, 0, 0, 1]);
    for (i, b) in p[20..].iter_mut().enumerate() {
        *b = i as u8;
    }
    p
}

fn rss_kb() -> (usize, usize) {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let (mut rss, mut hwm) = (0, 0);
    for line in s.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            rss = rest.split_whitespace().next().and_then(|v| v.parse().ok()).unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("VmHWM:") {
            hwm = rest.split_whitespace().next().and_then(|v| v.parse().ok()).unwrap_or(0);
        }
    }
    (rss, hwm)
}

fn bench(name: &str, cfg: Amnezia2Config, psk: Option<[u8; 32]>, n_pkts: usize, pkt_len: usize) {
    let (ck, sk) = (StaticSecret::from([7u8; 32]), StaticSecret::from([9u8; 32]));
    let (cpub, spub) = (PublicKey::from(&ck), PublicKey::from(&sk));
    let mut cli = Tunn::new_with_amnezia(ck, spub, psk, None, 1, None, cfg.clone()).unwrap();
    let mut srv = Tunn::new_with_amnezia(sk, cpub, psk, None, 2, None, cfg).unwrap();

    let mut out_c = vec![0u8; 2048];
    let mut out_s = vec![0u8; 2048];
    let mut wire = Vec::<Vec<u8>>::new();

    // Handshake
    let t_hs = Instant::now();
    if let TunnResult::WriteToNetwork(d) = cli.format_handshake_initiation(&mut out_c, false) {
        wire.push(d.to_vec());
    }
    while let TunnResult::WriteToNetwork(d) = cli.decapsulate(None, &[], &mut out_c) {
        wire.push(d.to_vec());
    }
    let mut established = false;
    for _ in 0..8 {
        let mut next = Vec::new();
        for pkt in wire.drain(..) {
            match srv.decapsulate(None, &pkt, &mut out_s) {
                TunnResult::WriteToNetwork(d) => next.push(d.to_vec()),
                _ => {}
            }
            while let TunnResult::WriteToNetwork(d) = srv.decapsulate(None, &[], &mut out_s) {
                next.push(d.to_vec());
            }
        }
        for pkt in next {
            match cli.decapsulate(None, &pkt, &mut out_c) {
                TunnResult::WriteToNetwork(d) => {
                    wire.push(d.to_vec());
                    established = true;
                }
                _ => {}
            }
            while let TunnResult::WriteToNetwork(d) = cli.decapsulate(None, &[], &mut out_c) {
                wire.push(d.to_vec());
            }
        }
        if established && !wire.is_empty() {
            // Deliver cookie/confirm or first empty keepalive to server
            for pkt in wire.drain(..) {
                let _ = srv.decapsulate(None, &pkt, &mut out_s);
            }
            break;
        }
    }
    assert!(established, "handshake failed for {name}");
    let hs_us = t_hs.elapsed().as_micros();

    // Sustained one-way upload (cli -> srv)
    let payload = ipv4(pkt_len);
    let mut ok_up = 0usize;
    let t_up = Instant::now();
    for _ in 0..n_pkts {
        if let TunnResult::WriteToNetwork(enc) = cli.encapsulate(&payload, &mut out_c) {
            if let TunnResult::WriteToTunnelV4(dec, _) = srv.decapsulate(None, enc, &mut out_s) {
                if dec.len() == pkt_len {
                    ok_up += 1;
                }
            }
        }
    }
    let dt_up = t_up.elapsed().as_secs_f64();

    // Sustained one-way download (srv -> cli)
    let mut ok_dn = 0usize;
    let t_dn = Instant::now();
    for _ in 0..n_pkts {
        if let TunnResult::WriteToNetwork(enc) = srv.encapsulate(&payload, &mut out_s) {
            if let TunnResult::WriteToTunnelV4(dec, _) = cli.decapsulate(None, enc, &mut out_c) {
                if dec.len() == pkt_len {
                    ok_dn += 1;
                }
            }
        }
    }
    let dt_dn = t_dn.elapsed().as_secs_f64();

    let (rss, hwm) = rss_kb();
    let up_mibs = (ok_up as f64 * pkt_len as f64 / (1024.0 * 1024.0)) / dt_up;
    let dn_mibs = (ok_dn as f64 * pkt_len as f64 / (1024.0 * 1024.0)) / dt_dn;
    println!(
        "AWG={name} hs={hs_us}us pkts={ok_up}/{n_pkts} len={pkt_len}B up={up_mibs:.1} MiB/s ({:.1} kpps) down={dn_mibs:.1} MiB/s ({:.1} kpps) VmRSS={rss} KiB VmHWM={hwm} KiB",
        ok_up as f64 / dt_up / 1000.0,
        ok_dn as f64 / dt_dn / 1000.0,
    );
}

fn bench_udp(name: &str, cfg: Amnezia2Config, psk: Option<[u8; 32]>, n_pkts: usize, pkt_len: usize) {
    use std::net::UdpSocket;
    let (ck, sk) = (StaticSecret::from([7u8; 32]), StaticSecret::from([9u8; 32]));
    let (cpub, spub) = (PublicKey::from(&ck), PublicKey::from(&sk));
    let mut cli = Tunn::new_with_amnezia(ck, spub, psk, None, 1, None, cfg.clone()).unwrap();
    let mut srv = Tunn::new_with_amnezia(sk, cpub, psk, None, 2, None, cfg).unwrap();

    let sock_c = UdpSocket::bind("127.0.0.1:0").unwrap();
    let sock_s = UdpSocket::bind("127.0.0.1:0").unwrap();
    let addr_c = sock_c.local_addr().unwrap();
    let addr_s = sock_s.local_addr().unwrap();
    sock_c.connect(addr_s).unwrap();
    sock_s.connect(addr_c).unwrap();
    sock_c.set_read_timeout(Some(std::time::Duration::from_millis(5))).unwrap();
    sock_s.set_read_timeout(Some(std::time::Duration::from_millis(5))).unwrap();

    let mut out_c = vec![0u8; 2048];
    let mut out_s = vec![0u8; 2048];
    let mut buf = vec![0u8; 2048];

    // Handshake over real UDP
    let t_hs = Instant::now();
    let payload = ipv4(pkt_len);
    if let TunnResult::WriteToNetwork(d) = cli.encapsulate(&payload, &mut out_c) {
        sock_c.send(d).unwrap();
    }
    while let TunnResult::WriteToNetwork(d) = cli.decapsulate(None, &[], &mut out_c) {
        sock_c.send(d).unwrap();
    }
    sock_c.set_nonblocking(true).unwrap();
    sock_s.set_nonblocking(true).unwrap();
    loop {
        let mut progressed = false;
        while let Ok(n) = sock_s.recv(&mut buf) {
            progressed = true;
            match srv.decapsulate(None, &buf[..n], &mut out_s) {
                TunnResult::WriteToNetwork(d) => {
                    sock_s.send(d).unwrap();
                    while let TunnResult::WriteToNetwork(d2) = srv.decapsulate(None, &[], &mut out_s) {
                        sock_s.send(d2).unwrap();
                    }
                }
                TunnResult::WriteToTunnelV4(dec, _) if dec.len() == pkt_len => {
                    progressed = true;
                    break;
                }
                _ => {}
            }
        }
        while let Ok(n) = sock_c.recv(&mut buf) {
            progressed = true;
            if let TunnResult::WriteToNetwork(d) = cli.decapsulate(None, &buf[..n], &mut out_c) {
                sock_c.send(d).unwrap();
                while let TunnResult::WriteToNetwork(d2) = cli.decapsulate(None, &[], &mut out_c) {
                    sock_c.send(d2).unwrap();
                }
            }
        }
        if progressed && srv.time_since_last_handshake().is_some() && cli.time_since_last_handshake().is_some() {
            break;
        }
        std::thread::yield_now();
    }
    let hs_us = t_hs.elapsed().as_micros();
    sock_c.set_nonblocking(false).unwrap();
    sock_s.set_nonblocking(false).unwrap();
    sock_c.set_read_timeout(Some(std::time::Duration::from_millis(50))).unwrap();
    sock_s.set_read_timeout(Some(std::time::Duration::from_millis(50))).unwrap();

    // Receiver thread for upload (cli -> srv)
    let sock_s_rx = sock_s.try_clone().unwrap();
    let rx_handle = std::thread::spawn(move || {
        let mut rbuf = vec![0u8; 2048];
        let mut dec_out = vec![0u8; 2048];
        let mut got = 0usize;
        let mut last = Instant::now();
        let mut idle_misses = 0u32;
        while got < n_pkts && idle_misses < 3 {
            match sock_s_rx.recv(&mut rbuf) {
                Ok(n) => {
                    idle_misses = 0;
                    if let TunnResult::WriteToTunnelV4(dec, _) = srv.decapsulate(None, &rbuf[..n], &mut dec_out) {
                        if dec.len() == pkt_len {
                            got += 1;
                            last = Instant::now();
                        }
                    }
                }
                Err(_) => idle_misses += 1,
            }
        }
        (got, last, srv)
    });

    let t_up = Instant::now();
    for _ in 0..n_pkts {
        if let TunnResult::WriteToNetwork(enc) = cli.encapsulate(&payload, &mut out_c) {
            let _ = sock_c.send(enc);
        }
    }
    let (ok_up, last_up, mut srv) = rx_handle.join().unwrap();
    let dt_up = last_up.duration_since(t_up).as_secs_f64();

    // Receiver thread for download (srv -> cli)
    let sock_c_rx = sock_c.try_clone().unwrap();
    let rx_dn = std::thread::spawn(move || {
        let mut rbuf = vec![0u8; 2048];
        let mut dec_out = vec![0u8; 2048];
        let mut got = 0usize;
        let mut last = Instant::now();
        let mut idle_misses = 0u32;
        while got < n_pkts && idle_misses < 3 {
            match sock_c_rx.recv(&mut rbuf) {
                Ok(n) => {
                    idle_misses = 0;
                    if let TunnResult::WriteToTunnelV4(dec, _) = cli.decapsulate(None, &rbuf[..n], &mut dec_out) {
                        if dec.len() == pkt_len {
                            got += 1;
                            last = Instant::now();
                        }
                    }
                }
                Err(_) => idle_misses += 1,
            }
        }
        (got, last)
    });

    let t_dn = Instant::now();
    for _ in 0..n_pkts {
        if let TunnResult::WriteToNetwork(enc) = srv.encapsulate(&payload, &mut out_s) {
            let _ = sock_s.send(enc);
        }
    }
    let (ok_dn, last_dn) = rx_dn.join().unwrap();
    let dt_dn = last_dn.duration_since(t_dn).as_secs_f64();

    let (rss, hwm) = rss_kb();
    let up_mibs = (ok_up as f64 * pkt_len as f64 / (1024.0 * 1024.0)) / dt_up;
    let dn_mibs = (ok_dn as f64 * pkt_len as f64 / (1024.0 * 1024.0)) / dt_dn;
    println!(
        "UDP={name} hs={hs_us}us up={ok_up}/{n_pkts} dn={ok_dn}/{n_pkts} len={pkt_len}B up={up_mibs:.1} MiB/s ({:.1} kpps) down={dn_mibs:.1} MiB/s ({:.1} kpps) VmRSS={rss} KiB VmHWM={hwm} KiB",
        ok_up as f64 / dt_up / 1000.0,
        ok_dn as f64 / dt_dn / 1000.0,
    );
}

fn main() {
    let (r0, _) = rss_kb();
    println!("IMPL=awgtun-6992ff75 RSS_START={r0} KiB");

    let n = 100_000usize;
    let plain = Amnezia2Config::default();
    bench("plain-wg", plain.clone(), None, n, 1280);

    let mut awg2 = Amnezia2Config::default();
    awg2.junk = JunkConfig::new(5, 40, 70).unwrap();
    awg2.paddings = PaddingConfig::new(50, 60, 20, 12).unwrap();
    awg2.headers = HeaderConfig::new(
        HeaderRange::parse("100000-100999").unwrap(),
        HeaderRange::parse("200000-200999").unwrap(),
        HeaderRange::parse("300000-300999").unwrap(),
        HeaderRange::parse("400000-400999").unwrap(),
    )
    .unwrap();
    awg2.init_packets.i1 = Some(CpsChain::parse("<b 0xc700000001><rc 8><rd 4>").unwrap());
    bench("awg-2.0", awg2.clone(), Some([3u8; 32]), n, 1280);

    bench_udp("plain-wg", plain, None, 50_000, 1280);
    bench_udp("awg-2.0", awg2, Some([3u8; 32]), 50_000, 1280);
}
