//! R2: what a hostile PINNED publisher can make a viewer buffer, MEASURED on loopback.
//!
//! The viewer runs in a child process (re-exec of this test binary) so its RSS is its own; the
//! hostile publisher is the parent (real `ServerEndpoint` + moq-transport serve API, no admission).
//! Child prints `R2 MEASURED ...` lines (run with --nocapture to see them). Deterministic
//! assertions are on delivered bytes and on how the subscription ended, never on RSS.

use bytes::Bytes;
use holochain_moq_protocol::TransportIdentity;
use holochain_moq_realtime::{
    certs,
    quic_transport::{accept_publisher, PreAdmissionLimits, ServerEndpoint},
    transport_identity_from_hex, MoqSubscribeNode, ReceiveLimits, SubscribeTransport, Subscription,
};
use moq_transport::{
    coding::TrackNamespace,
    serve::{self, Subgroup},
};
use std::time::Duration;

#[repr(C)]
struct MallInfo2 {
    f: [usize; 10],
}
extern "C" {
    fn mallinfo2() -> MallInfo2;
}
fn heap_in_use_kib() -> usize {
    // SAFETY: plain glibc call returning a struct by value (uordblks = f[7], hblkhd = f[4]).
    let m = unsafe { mallinfo2() };
    (m.f[7] + m.f[4]) / 1024
}
fn status_kib(field: &str) -> usize {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find(|l| l.starts_with(field))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|v| v.parse().ok())
        .unwrap()
}

/// Child: the viewer. Only runs when re-executed by the parent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn viewer_child() {
    let Ok(addr) = std::env::var("NF_R2_ADDR") else {
        return;
    };
    let pin: TransportIdentity =
        transport_identity_from_hex(&std::env::var("NF_R2_PIN").unwrap()).unwrap();
    let limits = match std::env::var("NF_R2_LIMITS").unwrap().as_str() {
        "unlimited" => ReceiveLimits::unlimited(),
        "objects5k" => ReceiveLimits {
            max_group_objects: 5_000,
            ..Default::default()
        },
        "bytes1m" => ReceiveLimits {
            max_group_bytes: 1024 * 1024,
            ..Default::default()
        },
        // Per-group limits left at their defaults: only the per-SUBSCRIPTION budget can stop a
        // flood spread over many subgroups behind a stalled one.
        "sub8m" => ReceiveLimits {
            max_subscription_bytes: 8 * 1024 * 1024,
            ..Default::default()
        },
        // Same per-group limits, no per-subscription budget (shows the bypass without it).
        "nosub" => ReceiveLimits {
            max_subscription_objects: usize::MAX,
            max_subscription_bytes: usize::MAX,
            ..Default::default()
        },
        _ => ReceiveLimits::default(),
    };
    let mut node = MoqSubscribeNode::new_with_pinned_identity(
        format!("https://{addr}").parse().unwrap(),
        "ns",
        pin,
    )
    .unwrap()
    .with_receive_limits(limits);
    node.connect().await.unwrap();
    let mut sub = node.subscribe("t").await.unwrap();
    let (rss0, heap0) = (status_kib("VmRSS:"), heap_in_use_kib());
    let (mut objects, mut bytes) = (0u64, 0u64);
    let mut hwm = rss0;
    let ended = loop {
        match tokio::time::timeout(Duration::from_secs(4), sub.recv()).await {
            Ok(Ok(Some(b))) => {
                objects += 1;
                bytes += b.len() as u64;
                hwm = hwm.max(status_kib("VmRSS:"));
            }
            Ok(Ok(None)) => break "track-ended".to_string(),
            Ok(Err(e)) => break format!("error({:.200})", format!("{e:#}").replace(" ", "_")),
            Err(_) => break "idle-timeout".to_string(),
        }
    };
    println!(
        "R2 CHILD limits={} objects={objects} delivered_bytes={bytes} rss_kib {rss0}->{} (peak {hwm}) heap_in_use_kib {heap0}->{} ended={ended}",
        std::env::var("NF_R2_LIMITS").unwrap(),
        status_kib("VmRSS:"),
        heap_in_use_kib()
    );
    // Let the viewer's own close (sent from a background task after a short grace) reach the
    // publisher before this process exits; otherwise the publisher would see an abrupt death.
    tokio::time::sleep(Duration::from_millis(400)).await;
}

enum Hostile {
    /// One object that DECLARES 48 MiB and streams it in 64 KiB chunks.
    BigObject,
    /// 150 000 small objects in one subgroup that never ends.
    ManyObjects,
    /// Subgroup 0 is opened, gets ONE object and then stalls (never finished); subgroups 1..=60
    /// are each flooded with 1 000 small objects (within every per-group limit) and finished.
    StalledThenFlood,
}

/// (child result line, close the PUBLISHER observed on the connection: `code=N reason=...`)
async fn run_case(label: &str, limits: &str, hostile: Hostile) -> (String, String) {
    let dir = std::env::temp_dir().join(format!("nfr2-{label}-{limits}-{}", std::process::id()));
    let (cert, key, id) = certs::generate_localhost_cert_with_identity(&dir).unwrap();
    let mut server = ServerEndpoint::bind(
        "127.0.0.1:0".parse().unwrap(),
        &cert,
        &key,
        PreAdmissionLimits::default(),
    )
    .unwrap();
    let addr = server.local_addr();
    let exe = std::env::current_exe().unwrap();
    let child = tokio::task::spawn_blocking({
        let (limits, pin) = (limits.to_string(), id.to_hex());
        move || {
            std::process::Command::new(exe)
                .args(["--exact", "viewer_child", "--nocapture", "--test-threads=1"])
                .env("NF_R2_ADDR", addr.to_string())
                .env("NF_R2_PIN", pin)
                .env("NF_R2_LIMITS", limits)
                .output()
                .unwrap()
        }
    });
    let acc = server.accept().await.unwrap();
    let (session, mut publisher) = accept_publisher(
        acc.session.clone(),
        acc.transport,
        &acc.closer,
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    // Admit it: an UNADMITTED connection is closed once it has received more than the
    // pre-admission budget, and a viewer's ACKs for a large download count toward that budget.
    let _admitted = acc.permit.admit().ok().unwrap();
    let observed = acc.session.clone();
    let (_tracks_writer, mut requests, tracks_reader) = serve::Tracks {
        namespace: TrackNamespace::from_utf8_path("ns"),
    }
    .produce();
    let run = tokio::spawn(async move {
        // moq-transport registers the namespace on the first poll. Do that
        // before session.run() can dispatch the child's immediate SUBSCRIBE.
        tokio::select! {
            biased;
            _ = publisher.publish_namespace(tracks_reader) => {},
            _ = session.run() => {},
        }
    });
    // Wait for the actual subscription before opening the single live subgroup.
    // A fixed sleep can miss a slow viewer on a busy runner.
    let track = tokio::time::timeout(Duration::from_secs(5), requests.next())
        .await
        .expect("timed out waiting for the viewer subscription")
        .expect("publisher closed before the viewer subscribed");
    assert_eq!(track.name, moq_transport::coding::TrackName::from("t"));
    let mut subgroups = track.subgroups().unwrap();
    let mut sg = subgroups
        .create(Subgroup {
            group_id: 0,
            subgroup_id: 0,
            priority: 0,
        })
        .unwrap();
    match hostile {
        Hostile::BigObject => {
            let total = 48 * 1024 * 1024;
            let mut obj = sg.create(total, None).unwrap();
            let chunk = Bytes::from(vec![7u8; 64 * 1024]);
            for _ in 0..(total / chunk.len()) {
                if obj.write(chunk.clone()).is_err() {
                    break;
                }
                tokio::time::sleep(Duration::from_micros(200)).await;
            }
        }
        Hostile::StalledThenFlood => {
            // 60 subgroups, ALL kept open: each carries one 1 MiB object of which 512 KiB is sent
            // and the rest never is (every subgroup stalls mid-object), 30 MiB in total.
            let chunk = Bytes::from(vec![5u8; 64 * 1024]);
            let mut open = Vec::new();
            let mut groups = vec![sg];
            for gid in 1..60u64 {
                let Ok(g) = subgroups.create(Subgroup {
                    group_id: gid,
                    subgroup_id: 0,
                    priority: 0,
                }) else {
                    break;
                };
                groups.push(g);
            }
            for g in groups.iter_mut() {
                let Ok(mut obj) = g.create(1024 * 1024, None) else {
                    continue;
                };
                for _ in 0..8 {
                    if obj.write(chunk.clone()).is_err() {
                        break;
                    }
                }
                open.push(obj);
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
            drop(open);
            drop(groups);
        }
        Hostile::ManyObjects => {
            let payload = Bytes::from(vec![9u8; 128]);
            for i in 0..150_000u32 {
                if sg.write(payload.clone()).is_err() {
                    break;
                }
                if i % 500 == 0 {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            }
        }
    }
    let out = child.await.unwrap();
    // What the PUBLISHER saw: the viewer's close (code and fixed reason) or nothing.
    let closed = match tokio::time::timeout(Duration::from_secs(2), observed.closed()).await {
        Ok(web_transport::Error::Session(
            web_transport::quinn::SessionError::WebTransportError(
                web_transport::quinn::WebTransportError::Closed(code, reason),
            ),
        )) => format!("code={code} reason={reason}"),
        Ok(other) => format!("other({other})"),
        Err(_) => "not-closed".to_string(),
    };
    run.abort();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let line = stdout
        .lines()
        .find(|l| l.contains("R2 CHILD"))
        .unwrap_or_else(|| {
            panic!(
                "child printed no result: {stdout}\n{}",
                String::from_utf8_lossy(&out.stderr)
            )
        })
        .split("R2 CHILD")
        .nth(1)
        .unwrap()
        .to_string();
    println!("R2 MEASURED case={label} {line} publisher_saw_close=[{closed}]");
    (line, closed)
}

fn heap_delta_kib(line: &str) -> i64 {
    let (a, b) = line
        .split("heap_in_use_kib ")
        .nth(1)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .split_once("->")
        .unwrap();
    b.parse::<i64>().unwrap() - a.parse::<i64>().unwrap()
}

const BREACH_TEXT: &str = "ended=error(publisher_exceeded_the_viewer_receive_limit";
const BREACH_CLOSE: &str = "code=0 reason=hm-viewer/receive-limit";

fn field(line: &str, name: &str) -> u64 {
    line.split_whitespace()
        .find_map(|w| w.strip_prefix(&format!("{name}=")))
        .unwrap()
        .parse()
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hostile_big_object_is_cut_by_the_default_ceiling_but_unlimited_buffers_it() {
    let (capped, closed) = run_case("big", "default", Hostile::BigObject).await;
    // Declared 48 MiB > the 16 MiB default object ceiling: nothing is delivered, the breach is
    // reported to the application as a distinct error, and the publisher saw the viewer's close.
    assert_eq!(field(&capped, "delivered_bytes"), 0, "{capped}");
    assert!(capped.contains(BREACH_TEXT), "{capped}");
    assert_eq!(closed, BREACH_CLOSE);
    let (open, _) = run_case("big", "unlimited", Hostile::BigObject).await;
    assert!(
        field(&open, "delivered_bytes") >= 40 * 1024 * 1024,
        "{open}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hostile_endless_subgroup_is_cut_by_the_object_and_byte_ceilings() {
    // Object-count ceiling (the one that bounds memory for tiny objects).
    let (capped, closed) = run_case("many", "objects5k", Hostile::ManyObjects).await;
    assert!(field(&capped, "objects") <= 5_000, "{capped}");
    assert!(capped.contains(BREACH_TEXT), "{capped}");
    assert_eq!(closed, BREACH_CLOSE);
    // Byte ceiling: 1 MiB over 128-byte objects stops at about 8 192 objects.
    let (bytes, closed) = run_case("many", "bytes1m", Hostile::ManyObjects).await;
    assert!(field(&bytes, "delivered_bytes") <= 1024 * 1024, "{bytes}");
    assert!(bytes.contains(BREACH_TEXT), "{bytes}");
    assert_eq!(closed, BREACH_CLOSE);
    // Unlimited: the viewer buffers everything the publisher sends.
    let (open, _) = run_case("many", "unlimited", Hostile::ManyObjects).await;
    assert!(field(&open, "objects") > 25_000, "{open}");
}

/// M3, MEASURED against a moq-transport publisher (the only publisher implementation in this repo):
/// 60 subgroups are all kept open and each stalls mid-object (30 MiB promised in total). The
/// viewer's heap barely moves, with or without the per-subscription budget, because
/// moq-transport streams only the newest subgroup and drops the unread older ones. So the "stalled
/// subgroup hides a flood on the next ones" bypass is NOT reproducible with this publisher; the
/// per-subscription budget (`ReceiveLimits::max_subscription_*`) is defence in depth against a
/// WIRE-LEVEL hostile publisher that opens many subgroup streams itself, and is exercised
/// deterministically in-process by `subscribe::budget_tests`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn moq_transport_publisher_cannot_pin_memory_with_many_stalled_subgroups() {
    let (open, _) = run_case("stalled", "nosub", Hostile::StalledThenFlood).await;
    let (capped, _) = run_case("stalled", "sub8m", Hostile::StalledThenFlood).await;
    let (open_heap, capped_heap) = (heap_delta_kib(&open), heap_delta_kib(&capped));
    println!(
        "R2 stalled-subgroups heap delta KiB: no budget {open_heap}, budget(8 MiB) {capped_heap}"
    );
    assert!(
        open_heap < 8 * 1024,
        "no-budget heap grew {open_heap} KiB: {open}"
    );
    assert!(
        capped_heap < 8 * 1024,
        "capped heap grew {capped_heap} KiB: {capped}"
    );
}
