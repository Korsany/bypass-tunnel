//! An idle tunnel must sleep: counts context switches of all threads.
use bypass_core::netstack::{NetstackConfig, NetstackEngine};
use bypass_core::netstack_helpers::{FlowLogger, ReverseDnsCache, Traffic};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn switches() -> u64 {
    std::fs::read_dir("/proc/self/task")
        .unwrap()
        .filter_map(|t| std::fs::read_to_string(t.ok()?.path().join("status")).ok())
        .filter_map(|s| s.lines().find_map(|l| l.strip_prefix("voluntary_ctxt_switches:")?.trim().parse::<u64>().ok()))
        .sum()
}

#[test]
fn idle_netstack_does_not_wake() {
    let mut fds = [0i32; 2];
    assert_eq!(unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_DGRAM, 0, fds.as_mut_ptr()) }, 0);
    let engine = NetstackEngine::start(NetstackConfig {
        tun_fd: fds[0],
        mtu: 1400,
        upstream_dns: "192.0.2.1:53".into(),
        protect: None,
        app_resolver: None,
        policy: Arc::new(|| Arc::new(bypass_core::router::default_policy("smart"))),
        caps: Arc::new(Default::default),
        awg: Arc::new(|| None),
        dpi_addr: Arc::new(String::new),
        ext_socks: Arc::new(Default::default),
        resolve_dns: Arc::new(|_, _, _| Err("none".into())),
        logger: Arc::new(FlowLogger::new(10)),
        dns_cache: Arc::new(ReverseDnsCache::new()),
        traffic: Arc::new(Traffic::default()),
    })
    .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let before = switches();
    std::thread::sleep(Duration::from_secs(3));
    let woke = switches() - before;
    println!("context switches in 3 s idle: {woke}");
    let t = Instant::now();
    engine.stop();
    println!("stop took {:?}", t.elapsed());
    unsafe { libc::close(fds[1]) };
    assert!(woke < 30, "idle netstack woke {woke} times");
    assert!(t.elapsed() < Duration::from_millis(200));
}
