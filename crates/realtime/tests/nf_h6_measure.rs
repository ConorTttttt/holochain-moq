//! NF-H6 measurement harness (NOT a pass/fail regression test). Real QUIC / WebTransport on
//! loopback, synthetic payloads. Every test here is `#[ignore]` and does nothing unless
//! `NFH6_ROLE` is set; it is driven by `docs/network-foundations/nf-h6-measure.sh`, which starts
//! the SERVER role and the CLIENT role as two separate OS processes so the publisher's RSS is
//! measured alone (an in-process attacker would pollute it).
//!
//! Environment:
//!   NFH6_ROLE   = server | client
//!   NFH6_DIR    = shared scratch directory (rendezvous files, results)
//! server:
//!   NFH6_MAX_PER_SOURCE (optional) overrides `PreAdmissionLimits::max_per_source` (default 8)
//! client:
//!   NFH6_SCEN   = hold | oversize | valid | denied
//!   NFH6_MODE   = https (WebTransport, default) | moqt (raw QUIC)      [hold/oversize]
//!   NFH6_N      = number of connections / viewers (hold, valid, denied)
//!   NFH6_SIZE   = oversize control-object size in bytes (oversize)
//!
//! Output: `$DIR/server.txt`, `$DIR/rss.csv`, `$DIR/server-summary.txt`, `$DIR/client.txt`.

mod support;

use bytes::Bytes;
use holochain_moq_protocol::{SessionId, TransportIdentity};
use holochain_moq_realtime::{
    quic_transport::{ClientEndpoint, PreAdmissionLimits},
    transport::{Publication, Subscription},
};
use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use support::*;

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

fn proc_kib(field: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find(|l| l.starts_with(field))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|v| v.parse().ok())
        .unwrap()
}

/// glibc `mallinfo2` (declared here; no new dependency). `uordblks + hblkhd` = bytes the program
/// still holds allocated; `fordblks` = freed bytes the allocator retains. Growth in the first is a
/// leak; growth only in the second (or in RSS alone) is allocator retention.
#[repr(C)]
struct MallInfo2 {
    arena: usize,
    ordblks: usize,
    smblks: usize,
    hblks: usize,
    hblkhd: usize,
    usmblks: usize,
    fsmblks: usize,
    uordblks: usize,
    fordblks: usize,
    keepcost: usize,
}
extern "C" {
    fn mallinfo2() -> MallInfo2;
    fn malloc_trim(pad: usize) -> i32;
}
fn heap_in_use_kib() -> (u64, u64) {
    // SAFETY: plain glibc call returning a struct by value.
    let m = unsafe { mallinfo2() };
    (
        ((m.uordblks + m.hblkhd) / 1024) as u64,
        (m.fordblks / 1024) as u64,
    )
}

fn parse_hex32(s: &str) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap();
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "measurement harness; run via docs/network-foundations/nf-h6-measure.sh"]
async fn nf_h6_role() {
    let Some(role) = env("NFH6_ROLE") else {
        eprintln!("NFH6_ROLE not set: nothing to do");
        return;
    };
    let dir = PathBuf::from(env("NFH6_DIR").expect("NFH6_DIR"));
    match role.as_str() {
        "server" => server(&dir).await,
        "client" => client(&dir).await,
        other => panic!("unknown role {other}"),
    }
}

// ------------------------------------------------------------------------------------------
// SERVER: publisher only (private session, allow-list = agents with seeds 10..50)
// ------------------------------------------------------------------------------------------

async fn server(dir: &Path) {
    let session = SessionId(uuid::Uuid::new_v4());
    let (_ak, alice) = keypair(1);
    let allowed: Vec<_> = (10u8..50).map(|s| keypair(s).1).collect();
    let mut limits = PreAdmissionLimits::default();
    if let Some(v) = env("NFH6_MAX_PER_SOURCE") {
        limits.max_per_source = v.parse().unwrap();
    }
    let cfg = format!(
        "handshake_deadline={:?} admission_deadline={:?} max_preadmission_sessions={} max_per_source={} \
         max_per_v6_48={} max_admitted_sessions={} max_pending_handshakes={} retry_threshold={} \
         preadmission_rx_budget={} stream_receive_window={} receive_window={}",
        limits.handshake_deadline,
        limits.admission_deadline,
        limits.max_preadmission_sessions,
        limits.max_per_source,
        limits.max_per_v6_48,
        limits.max_admitted_sessions,
        limits.max_pending_handshakes,
        limits.retry_threshold,
        limits.preadmission_rx_budget,
        limits.stream_receive_window,
        limits.receive_window
    );
    let mut p = bind_private_with("nfh6", session, &alice, allowed, limits);
    p.publication
        .send(Bytes::from_static(b"media-0"))
        .await
        .unwrap();
    let access = p.access.clone();
    let mut publication = p.publication;
    let sender = tokio::spawn(async move {
        let mut i = 1u64;
        let mut tick = tokio::time::interval(Duration::from_millis(50));
        loop {
            tick.tick().await;
            let _ = publication.send(Bytes::from(format!("media-{i}"))).await;
            i += 1;
        }
    });

    tokio::time::sleep(Duration::from_millis(1500)).await; // settle
    let baseline_rss = proc_kib("VmRSS:");
    let baseline_hwm = proc_kib("VmHWM:");
    std::fs::write(
        dir.join("server.txt"),
        format!(
            "{} {} {}\n{cfg}\nbaseline_rss_kib={baseline_rss} baseline_hwm_kib={baseline_hwm}\n",
            p.addr,
            p.identity.to_hex(),
            session.0
        ),
    )
    .unwrap();
    std::fs::write(dir.join("ready"), b"1").unwrap();

    let t0 = Instant::now();
    let mut csv = String::from(
        "ms,vmrss_kib,vmhwm_kib,registered,heap_in_use_kib,heap_free_kib,alive_tasks\n",
    );
    let (mut peak_rss, mut peak_reg) = (0u64, 0usize);
    while !dir.join("stop").exists() {
        let rss = proc_kib("VmRSS:");
        let reg = access.registered_count();
        peak_rss = peak_rss.max(rss);
        peak_reg = peak_reg.max(reg);
        let (in_use, free) = heap_in_use_kib();
        writeln!(
            csv,
            "{},{rss},{},{reg},{in_use},{free},{}",
            t0.elapsed().as_millis(),
            proc_kib("VmHWM:"),
            tokio::runtime::Handle::current()
                .metrics()
                .num_alive_tasks()
        )
        .unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let final_rss = proc_kib("VmRSS:");
    // Ask glibc to hand freed-but-retained pages back. If RSS drops toward the in-use heap, the
    // growth was allocator retention, not live objects.
    // SAFETY: plain glibc call.
    unsafe { malloc_trim(0) };
    let trimmed_rss = proc_kib("VmRSS:");
    std::fs::write(dir.join("rss.csv"), csv).unwrap();
    std::fs::write(
        dir.join("server-summary.txt"),
        format!(
            "baseline_rss_kib={baseline_rss}\nbaseline_hwm_kib={baseline_hwm}\n\
             peak_sampled_rss_kib={peak_rss}\nfinal_hwm_kib={}\nrecovered_rss_kib={final_rss}\n\
             peak_registered_viewers={peak_reg}\nfinal_registered_viewers={}\n\
             final_heap_in_use_kib={} final_heap_free_kib={} final_alive_tasks={}\n\
             rss_after_malloc_trim_kib={trimmed_rss}\n",
            proc_kib("VmHWM:"),
            access.registered_count(),
            heap_in_use_kib().0,
            heap_in_use_kib().1,
            tokio::runtime::Handle::current()
                .metrics()
                .num_alive_tasks()
        ),
    )
    .unwrap();
    sender.abort();
}

// ------------------------------------------------------------------------------------------
// CLIENT scenarios
// ------------------------------------------------------------------------------------------

struct Target {
    addr: String,
    pin: TransportIdentity,
    session: SessionId,
}

fn read_target(dir: &Path) -> Target {
    let s = std::fs::read_to_string(dir.join("server.txt")).unwrap();
    let mut it = s.lines().next().unwrap().split_whitespace();
    let addr = it.next().unwrap().to_string();
    let pin = TransportIdentity {
        fingerprint: parse_hex32(it.next().unwrap()),
    };
    let session = SessionId(it.next().unwrap().parse().unwrap());
    Target { addr, pin, session }
}

fn ms(d: Duration) -> u128 {
    d.as_millis()
}

async fn client(dir: &Path) {
    let t = read_target(dir);
    let scen = env("NFH6_SCEN").expect("NFH6_SCEN");
    let n: usize = env("NFH6_N").map(|v| v.parse().unwrap()).unwrap_or(0);
    let mode = env("NFH6_MODE").unwrap_or_else(|| "https".into());
    let scheme = if mode == "moqt" { "moqt" } else { "https" };
    let url = format!("{scheme}://{}", t.addr);
    let mut out = format!("scenario={scen} mode={mode} n={n}\n");

    match scen.as_str() {
        // N unauthenticated pinned connections: QUIC + TLS + (WebTransport CONNECT) complete, then
        // nothing is sent. Records refusal vs held, and the actual server-side close time.
        "hold" => {
            let ep = std::sync::Arc::new(ClientEndpoint::new_pinned(t.pin).unwrap());
            let started = Instant::now();
            let mut tasks = Vec::new();
            for i in 0..n {
                let (ep, url) = (ep.clone(), url.clone());
                tasks.push(tokio::spawn(async move {
                    let t0 = Instant::now();
                    match tokio::time::timeout(Duration::from_secs(4), ep.connect(&url.parse().unwrap()))
                        .await
                    {
                        Ok(Ok(pc)) => {
                            let connected = t0.elapsed();
                            let err = tokio::time::timeout(
                                Duration::from_secs(12),
                                pc.session().closed(),
                            )
                            .await;
                            let closed_at = started.elapsed();
                            let c = match err {
                                Ok(e) => format!("{:?}", close_of(&e)),
                                Err(_) => "NOT_CLOSED_IN_12s".into(),
                            };
                            format!(
                                "conn {i}: held connect_ms={} closed_at_ms_since_start={} close={c}",
                                ms(connected),
                                ms(closed_at)
                            )
                        }
                        Ok(Err(e)) => format!("conn {i}: refused after_ms={} err={e}", ms(t0.elapsed())),
                        Err(_) => format!("conn {i}: connect_timeout_4s"),
                    }
                }));
            }
            let mut held = 0;
            let mut refused = 0;
            let mut closes = Vec::new();
            for tk in tasks {
                let l = tk.await.unwrap();
                if l.contains(": held") {
                    held += 1;
                    if let Some(x) = l.split("closed_at_ms_since_start=").nth(1) {
                        if let Some(v) = x.split_whitespace().next() {
                            closes.push(v.parse::<u128>().unwrap_or(0));
                        }
                    }
                } else {
                    refused += 1;
                }
                writeln!(out, "{l}").unwrap();
            }
            closes.sort();
            writeln!(
                out,
                "SUMMARY held={held} refused_or_failed={refused} close_ms_min={:?} close_ms_max={:?}",
                closes.first(),
                closes.last()
            )
            .unwrap();
        }
        // One hostile viewer: completes MoQ SETUP, announces its control namespace, then writes ONE
        // control object of NFH6_SIZE bytes (admission proof is 153 bytes; limit is 64 KiB-ish).
        "oversize" => {
            let size: usize = env("NFH6_SIZE").unwrap().parse().unwrap();
            let mut raw = RawViewer::connect(&url, t.pin).await.unwrap();
            let big = Bytes::from(vec![0xA5u8; size]);
            let t0 = Instant::now();
            raw.announce_control();
            raw.send_control(big);
            let closed = raw.closed_within(Duration::from_secs(12)).await;
            writeln!(
                out,
                "SUMMARY size={size} closed={closed:?} close_ms={} (admission deadline default 5000)",
                ms(t0.elapsed())
            )
            .unwrap();
        }
        // N concurrent complete admission attempts (valid = allow-listed identity, denied = not).
        "valid" | "denied" => {
            let base = if scen == "valid" { 10u8 } else { 100u8 };
            let started = Instant::now();
            let mut tasks = Vec::new();
            for i in 0..n {
                let (addr, pin, session) = (t.addr.parse().unwrap(), t.pin, t.session);
                let (k, a) = keypair(base + i as u8);
                tasks.push(tokio::spawn(async move {
                    let t0 = Instant::now();
                    let r = try_join(addr, pin, session, Some(identity(k, a))).await;
                    match r {
                        Err(e) => {
                            format!("viewer {i}: join_err after_ms={} {e:#}", ms(t0.elapsed()))
                        }
                        Ok(mut sub) => {
                            let joined = ms(t0.elapsed());
                            match tokio::time::timeout(Duration::from_secs(15), sub.recv()).await {
                                Ok(Ok(Some(_))) => format!(
                                    "viewer {i}: ADMITTED join_ms={joined} first_media_ms={}",
                                    ms(t0.elapsed())
                                ),
                                Ok(Ok(None)) => format!(
                                    "viewer {i}: ended_no_media after_ms={}",
                                    ms(t0.elapsed())
                                ),
                                Ok(Err(e)) => format!(
                                    "viewer {i}: REFUSED recv_err after_ms={} {e:#}",
                                    ms(t0.elapsed())
                                ),
                                Err(_) => format!("viewer {i}: no_media_15s"),
                            }
                        }
                    }
                }));
            }
            let (mut ok, mut other) = (0, 0);
            for tk in tasks {
                let l = tk.await.unwrap();
                if l.contains("ADMITTED") {
                    ok += 1
                } else {
                    other += 1
                }
                writeln!(out, "{l}").unwrap();
            }
            writeln!(
                out,
                "SUMMARY n={n} admitted={ok} not_admitted={other} total_ms={}",
                ms(started.elapsed())
            )
            .unwrap();
        }
        other => panic!("unknown scenario {other}"),
    }
    std::fs::write(dir.join("client.txt"), &out).unwrap();
    println!("{out}");
}
