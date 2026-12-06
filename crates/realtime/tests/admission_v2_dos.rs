//! Bounded pre-admission control reads (REAL transport). Own binary: it measures process peak RSS.
//!
//! What is bounded: the publisher refuses a declared-oversize first control object on its HEADER
//! (never concatenating more than 153 bytes), closes the session, and the transport's pre-admission
//! receive window (256 KiB connection / 64 KiB stream) limits what the peer can push before then.
//! What is not: bytes `moq-transport` itself copies for an in-flight object before our reader
//! looks, up to the window plus the time to the close (milliseconds on loopback).

mod support;

use bytes::Bytes;
use holochain_moq_protocol::SessionId;
use holochain_moq_realtime::transport::{Publication, Subscription};
use std::time::{Duration, Instant};
use support::*;

fn vm_hwm_kib() -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    s.lines()
        .find(|l| l.starts_with("VmHWM:"))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|v| v.parse().ok())
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn oversize_and_flooding_unadmitted_control_objects_are_bounded() {
    let session = SessionId(uuid::Uuid::new_v4());
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let mut p = bind_private_with(
        "dos",
        session,
        &alice,
        vec![bob.clone()],
        limits(Duration::from_secs(2)),
    );
    p.publication
        .send(Bytes::from_static(b"media-x"))
        .await
        .unwrap();
    let (addr, pin) = (p.addr, p.identity);
    let url = format!("https://{addr}");

    // The attacker's own 64 MiB allocation exists BEFORE the baseline, so growth of the peak is
    // what the publisher buffered.
    let big = Bytes::from(vec![0xA5u8; 64 * 1024 * 1024]);
    let mut raw = RawViewer::connect(&url, pin).await.unwrap();
    let baseline = vm_hwm_kib();

    let started = Instant::now();
    raw.send_control(big);
    raw.announce_control();
    // An allow-listed viewer is admitted concurrently.
    let bob_join = tokio::spawn(try_join(addr, pin, session, Some(identity(bk, bob))));
    let closed = raw
        .closed_within(Duration::from_secs(4))
        .await
        .expect("not closed");
    assert_eq!(closed, (0x4144, "hm-admission/invalid-proof".to_string()));
    assert!(
        started.elapsed() < Duration::from_millis(2500),
        "{:?}",
        started.elapsed()
    );
    let mut bob_sub = bob_join
        .await
        .unwrap()
        .expect("bob admitted during the attack");
    assert!(bob_sub.recv().await.unwrap().is_some());

    // Many extra control objects from a second unadmitted peer.
    let mut flood = RawViewer::connect(&url, pin).await.unwrap();
    flood.announce_control();
    for i in 0..300u32 {
        flood.send_control(Bytes::from(vec![(i % 251) as u8; 40]));
    }
    let closed = flood
        .closed_within(Duration::from_secs(4))
        .await
        .expect("flood not closed");
    assert_eq!(closed.0, 0x4144, "{closed:?}");

    // The attacker's own moq writer retains one copy of the object it sends (measured separately:
    // ~66 MiB for a 64 MiB object, in this same process), so peak growth of ~64 MiB is the
    // ATTACKER. A publisher that buffered the object too would show ~128 MiB.
    let growth_mib = vm_hwm_kib().saturating_sub(baseline) / 1024;
    assert!(
        growth_mib < 64 + 24,
        "peak RSS grew {growth_mib} MiB (attacker copy ~64 MiB): the publisher buffered the object"
    );
    assert_eq!(p.access.registered_count(), 1, "only bob is registered");
}
