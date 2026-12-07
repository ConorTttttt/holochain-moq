//! Owner decision 1: ENFORCEABLE bounds on signer calls. This binary runs with the PRODUCTION
//! signer budget (8 signatures per 60 s, 60 per hour, per (publisher certificate, session)): it
//! never calls `support::keypair` (which lifts the budget for the other suites).
//!
//! The viewer side is the REAL path (`MoqSubscribeNode::connect/subscribe/recv`, real QUIC, real
//! `present_proof`) against a hostile publisher that ends every session right after the proof. The
//! reconnect layer's handling of the typed wait is covered by the node crate's
//! `on_session_lost` unit test; a run through `ReconnectingSubscriber::next` itself would need an
//! ed25519 key in `crates/node` tests (see the report).

mod support;

use holochain_moq_protocol::SessionId;
use holochain_moq_realtime::{
    is_admission_refused, is_transport_lost, signer_budget_wait, MoqSubscribeNode,
    SubscribeTransport, Subscription,
};
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};
use support::*;

#[tokio::test(flavor = "multi_thread")]
async fn a_hostile_publisher_cannot_make_the_signer_run_more_than_the_budget_whatever_the_close() {
    holochain_moq_realtime::admission::reset_signer_budget_for_tests();
    let (bk, bob) = keypair_strict(2);
    for (name, end) in [
        (
            "0x4144 refused",
            HostileEnd::Close(0x4144, "hm-admission/invalid-proof"),
        ),
        (
            "0x4145 expired",
            HostileEnd::Close(0x4145, "hm-admission/expired"),
        ),
        (
            "0x4146 overload",
            HostileEnd::Close(0x4146, "hm-admission/overload"),
        ),
        (
            "0x4147 policy",
            HostileEnd::Close(0x4147, "hm-admission/policy-changed"),
        ),
        ("code 0", HostileEnd::Close(0, "")),
        ("dropped connection", HostileEnd::Drop),
    ] {
        let hostile = HostilePublisher::spawn(end);
        let session = SessionId(uuid::Uuid::new_v4());
        let (id, calls) = counting_identity(bk.clone(), bob.clone());
        let started = Instant::now();
        let (mut signed, mut throttled) = (0usize, 0usize);
        for attempt in 0..30 {
            let mut node = MoqSubscribeNode::new_with_pinned_identity(
                format!("https://{}", hostile.addr).parse().unwrap(),
                "alice",
                hostile.identity,
            )
            .unwrap()
            .with_admission_proof(session, id.clone());
            node.connect().await.unwrap();
            let mut sub = node.subscribe("t").await.unwrap();
            let err = tokio::time::timeout(Duration::from_secs(8), sub.recv())
                .await
                .unwrap_or_else(|_| panic!("{name}: attempt {attempt} hung"))
                .expect_err("a hostile publisher never serves media");
            match signer_budget_wait(&err) {
                Some(wait) => {
                    throttled += 1;
                    assert!(
                        wait > Duration::ZERO && wait <= Duration::from_secs(61),
                        "{name}: {wait:?}"
                    );
                    assert!(
                        is_transport_lost(&err),
                        "{name}: retryable, not terminal: {err:#}"
                    );
                    assert!(!is_admission_refused(&err), "{name}: {err:#}");
                }
                None => signed += 1,
            }
        }
        let n = calls.load(Ordering::SeqCst);
        assert_eq!(
            n,
            8,
            "{name}: the signer ran exactly the budget (8) in 30 attempts / {:?}",
            started.elapsed()
        );
        assert_eq!(signed, 8, "{name}");
        assert_eq!(
            throttled, 22,
            "{name}: every later attempt got the typed wait without signing"
        );
        assert_eq!(
            hostile.proofs_seen.load(Ordering::SeqCst),
            8,
            "{name}: only the 8 signed proofs ever reached the publisher"
        );
        assert!(
            started.elapsed() < Duration::from_secs(40),
            "{name}: no busy waiting or stalls"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cancellation_wins_over_a_budget_wait_and_a_second_publisher_has_its_own_budget() {
    holochain_moq_realtime::admission::reset_signer_budget_for_tests();
    let (bk, bob) = keypair_strict(3);
    let hostile = HostilePublisher::spawn(HostileEnd::Close(0, ""));
    let session = SessionId(uuid::Uuid::new_v4());
    let (id, calls) = counting_identity(bk.clone(), bob.clone());
    for _ in 0..8 {
        let mut node = MoqSubscribeNode::new_with_pinned_identity(
            format!("https://{}", hostile.addr).parse().unwrap(),
            "alice",
            hostile.identity,
        )
        .unwrap()
        .with_admission_proof(session, id.clone());
        node.connect().await.unwrap();
        let mut sub = node.subscribe("t").await.unwrap();
        let _ = tokio::time::timeout(Duration::from_secs(8), sub.recv()).await;
    }
    assert_eq!(calls.load(Ordering::SeqCst), 8);
    // Exhausted: a cancel is honoured at once (the typed wait is immediate anyway, never a sleep).
    let mut node = MoqSubscribeNode::new_with_pinned_identity(
        format!("https://{}", hostile.addr).parse().unwrap(),
        "alice",
        hostile.identity,
    )
    .unwrap()
    .with_admission_proof(session, id.clone());
    node.connect().await.unwrap();
    let t0 = Instant::now();
    let mut sub = node
        .subscribe_with_cancel("t", async {
            tokio::time::sleep(Duration::from_millis(5)).await
        })
        .await
        .unwrap();
    let err = tokio::time::timeout(Duration::from_secs(3), sub.recv())
        .await
        .unwrap()
        .unwrap_err();
    assert!(t0.elapsed() < Duration::from_secs(2));
    assert_eq!(
        calls.load(Ordering::SeqCst),
        8,
        "no signature while exhausted: {err:#}"
    );
    // Another publisher (another certificate) for the same session is a different key.
    let other = HostilePublisher::spawn(HostileEnd::Close(0, ""));
    let mut node = MoqSubscribeNode::new_with_pinned_identity(
        format!("https://{}", other.addr).parse().unwrap(),
        "alice",
        other.identity,
    )
    .unwrap()
    .with_admission_proof(session, id);
    node.connect().await.unwrap();
    let mut sub = node.subscribe("t").await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(8), sub.recv()).await;
    assert_eq!(
        calls.load(Ordering::SeqCst),
        9,
        "a different publisher has its own budget"
    );
}
