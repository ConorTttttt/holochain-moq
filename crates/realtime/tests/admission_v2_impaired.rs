//! A viewer over a delayed, lossy path (REAL QUIC via the in-process impairment proxy) must still
//! connect, and be admitted, inside the production deadlines (3 s handshake / 5 s admission).
//! Downstream-only impairment: ~120 ms +-30 ms delay and deterministic 4% loss.

#[path = "support/impaired_path.rs"]
mod impaired_path;
mod support;

use bytes::Bytes;
use holochain_moq_protocol::SessionId;
use holochain_moq_realtime::{
    transport::{Publication, Subscription},
    AccessPolicy,
};
use impaired_path::{ImpairedUdpProxy, ImpairmentConfig};
use std::time::{Duration, Instant};
use support::*;

#[tokio::test(flavor = "multi_thread")]
async fn public_and_private_viewers_connect_within_the_deadlines_on_a_lossy_delayed_link() {
    let session = SessionId(uuid::Uuid::new_v4());
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let mut worst = Duration::ZERO;
    for (label, policy) in [
        ("public", AccessPolicy::Public),
        ("private", AccessPolicy::private([bob.clone()])),
    ] {
        // Production limits (3 s handshake, 5 s admission deadline).
        let mut p = bind_with_policy(label, session, &alice, policy, Default::default());
        p.publication
            .send(Bytes::from_static(b"media-x"))
            .await
            .unwrap();
        let proxy = ImpairedUdpProxy::start(
            p.addr,
            ImpairmentConfig {
                latency: Duration::from_millis(120),
                jitter: Duration::from_millis(30),
                loss_every: Some(25),
                ..Default::default()
            },
        )
        .await;
        for attempt in 0..6 {
            let started = Instant::now();
            let id = (label == "private").then(|| identity(bk.clone(), bob.clone()));
            let mut sub = try_join(proxy.addr, p.identity, session, id)
                .await
                .unwrap_or_else(|e| panic!("{label} attempt {attempt}: {e:#}"));
            let o = tokio::time::timeout(Duration::from_secs(5), sub.recv())
                .await
                .unwrap_or_else(|_| panic!("{label} attempt {attempt}: no media"))
                .unwrap()
                .unwrap();
            assert_eq!(&o[..], b"media-x");
            let took = started.elapsed();
            worst = worst.max(took);
            assert!(
                took < Duration::from_millis(4000),
                "{label} attempt {attempt}: {took:?}"
            );
        }
        assert!(
            proxy.stats().packets_dropped_loss > 0,
            "{label}: the loss was exercised"
        );
    }
    eprintln!("worst time to first media on the impaired link: {worst:?} (admission deadline 5 s)");
}
