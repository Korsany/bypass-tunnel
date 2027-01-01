//! awgtun (client) <-> amneziawg-go (echo peer) over loopback UDP.
use awgtun::amnezia::*;
use awgtun::noise::{Tunn, TunnResult};
use awgtun::x25519::{PublicKey, StaticSecret};
use std::io::{BufRead, BufReader, Write};
use std::net::UdpSocket;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

struct P { name: &'static str, jc: u16, s: [u16; 4], h: [&'static str; 4], i1: Option<&'static str>, psk: bool }

fn ipv4(len: usize) -> Vec<u8> {
    let mut p = vec![0u8; len];
    p[0] = 0x45;
    p[2..4].copy_from_slice(&(len as u16).to_be_bytes());
    p[8] = 64;
    p[9] = 17;
    p[12..16].copy_from_slice(&[10, 0, 0, 2]);
    p[16..20].copy_from_slice(&[10, 0, 0, 1]);
    for (i, b) in p[20..].iter_mut().enumerate() { *b = i as u8; }
    p
}

fn run(p: &P, port: u16) -> Result<(), String> {
    let (ck, sk) = (StaticSecret::from([7u8; 32]), StaticSecret::from([9u8; 32]));
    let (cpub, spub) = (PublicKey::from(&ck), PublicKey::from(&sk));
    let psk = p.psk.then_some([3u8; 32]);
    let mut go = format!("private_key={};listen_port={port}", hex::encode([9u8; 32]));
    if p.jc > 0 { go += &format!(";jc={};jmin=40;jmax=70", p.jc); }
    for i in 0..4 {
        if p.s[i] > 0 { go += &format!(";s{}={}", i + 1, p.s[i]); }
        go += &format!(";h{}={}", i + 1, p.h[i]);
    }
    if let Some(v) = p.i1 { go += &format!(";i1={v}"); }
    go += &format!(";public_key={}", hex::encode(cpub.as_bytes()));
    if let Some(k) = psk { go += &format!(";preshared_key={}", hex::encode(k)); }
    go += ";allowed_ip=10.0.0.2/32";

    let h = |i: usize| HeaderRange::parse(p.h[i]).unwrap();
    // The config structs are #[non_exhaustive]: fill them field by field.
    let mut cfg = Amnezia2Config::default();
    if p.jc > 0 { cfg.junk = JunkConfig::new(p.jc, 40, 70).unwrap(); }
    cfg.paddings = PaddingConfig::new(p.s[0], p.s[1], p.s[2], p.s[3]).unwrap();
    cfg.headers = HeaderConfig::new(h(0), h(1), h(2), h(3)).unwrap();
    cfg.init_packets.i1 = p.i1.map(|v| CpsChain::parse(v).unwrap());

    let mut child = Command::new(std::env::var("AWG_PEER").expect("set AWG_PEER to the built core/cmd/awgpeer")).arg(go).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let result = (|| {
        if line.trim() != "ready" { return Err("peer did not start".into()); }
        let mut t = Tunn::new_with_amnezia(ck, spub, psk, None, 1, None, cfg).map_err(|e| e.to_string())?;
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        udp.connect(("127.0.0.1", port)).unwrap();
        udp.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
        let mut out = vec![0u8; 65535];
        let mut buf = vec![0u8; 65535];
        for len in [28usize, 200, 1280, 1420] {
            let want = ipv4(len);
            if let TunnResult::WriteToNetwork(d) = t.encapsulate(&want, &mut out) { udp.send(d).unwrap(); }
            // Drain queued junk / I-packets / initiation.
            while let TunnResult::WriteToNetwork(d) = t.decapsulate(None, &[], &mut out) { udp.send(d).unwrap(); }
            let end = Instant::now() + Duration::from_secs(3);
            loop {
                if Instant::now() > end { return Err(format!("no echo for {len} bytes")); }
                let Ok(n) = udp.recv(&mut buf) else { continue };
                match t.decapsulate(None, &buf[..n], &mut out) {
                    TunnResult::WriteToNetwork(d) => {
                        udp.send(d).unwrap();
                        while let TunnResult::WriteToNetwork(d) = t.decapsulate(None, &[], &mut out) { udp.send(d).unwrap(); }
                    }
                    TunnResult::WriteToTunnelV4(d, _) => {
                        if d.len() == len && d[20..] == want[20..] { break; }
                        return Err(format!("bad echo: {} bytes", d.len()));
                    }
                    TunnResult::Err(e) => return Err(format!("{e:?}")),
                    _ => {}
                }
            }
        }
        Ok(())
    })();
    let _ = child.stdin.take().map(|mut s| s.write_all(b"\n"));
    let _ = child.wait();
    result
}

fn main() {
    let std = ["1", "2", "3", "4"];
    let ranges = ["100000-100999", "200000-200999", "300000-300999", "400000-400999"];
    let cases = [
        P { name: "plain WireGuard", jc: 0, s: [0; 4], h: std, i1: None, psk: false },
        P { name: "AWG 1.0 (jc, s1-s2, h1-h4)", jc: 4, s: [30, 40, 0, 0], h: ["1111", "2222", "3333", "4444"], i1: None, psk: true },
        P { name: "AWG 1.5 (+I1)", jc: 4, s: [30, 40, 0, 0], h: ["1111", "2222", "3333", "4444"], i1: Some("<b 0xc700000001><r 32><t>"), psk: false },
        P { name: "AWG 2.0 (s3-s4, ranges)", jc: 5, s: [50, 60, 20, 12], h: ranges, i1: Some("<b 0xc700000001><rc 8><rd 4>"), psk: true },
    ];
    let mut failed = false;
    for (i, c) in cases.iter().enumerate() {
        match run(c, 51900 + i as u16) {
            Ok(()) => println!("OK   {}", c.name),
            Err(e) => { failed = true; println!("FAIL {}: {e}", c.name) }
        }
    }
    std::process::exit(failed as i32);
}
