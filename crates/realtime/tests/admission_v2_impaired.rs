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
    let _ = tracing_subscriber::fmt()
        .with_env_filter(std::env::var("IMPAIRED_LOG").unwrap_or_else(|_| "off".into()))
        .with_test_writer()
        .try_init();
    let session = SessionId(uuid::Uuid::new_v4());
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let mut worst = Duration::ZERO;
    let mut lost_total = 0u64;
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
        for attempt in 0..6 {
            // One proxy (one upstream UDP socket, a fresh loss counter) PER ATTEMPT. Sequential
            // viewers sharing a proxy share its upstream source address, so late packets of an
            // earlier connection reach the publisher from the same address as the next one and it
            // answers them with stateless resets that the proxy then forwards to the NEW viewer:
            // a harness artifact hypothesis: with a shared proxy this test failed ~1 run in 10 (the failing
            // log showed a stateless reset arriving for the new connection right after its SETUP).
            let proxy = ImpairedUdpProxy::start(
                p.addr,
                ImpairmentConfig {
                    latency: Duration::from_millis(120),
                    jitter: Duration::from_millis(30),
                    loss_every: Some(15),
                    ..Default::default()
                },
            )
            .await;
            let started = Instant::now();
            let id = (label == "private").then(|| identity(bk.clone(), bob.clone()));
            let joined = try_join(proxy.addr, p.identity, session, id).await;
            let joined_at = started.elapsed();
            let st = proxy.stats();
            let mut sub = joined.unwrap_or_else(|e| {
                panic!(
                    "{label} attempt {attempt}: join failed after {joined_at:?}: {e:#} \
                     (proxy: fwd_down={} dropped={} fwd_up={})",
                    st.packets_forwarded_downstream,
                    st.packets_dropped_loss,
                    st.packets_forwarded_upstream
                )
            });
            let o = tokio::time::timeout(Duration::from_secs(5), sub.recv())
                .await
                .unwrap_or_else(|_| {
                    let st = proxy.stats();
                    panic!(
                        "{label} attempt {attempt}: joined in {joined_at:?} but no media in 5 s \
                         (proxy: fwd_down={} dropped={} queue_overflow={})",
                        st.packets_forwarded_downstream,
                        st.packets_dropped_loss,
                        st.packets_dropped_queue_overflow
                    )
                })
                .unwrap()
                .unwrap();
            eprintln!("{label} attempt {attempt}: join {joined_at:?}");
            lost_total += proxy.stats().packets_dropped_loss;
            assert_eq!(&o[..], b"media-x");
            let took = started.elapsed();
            worst = worst.max(took);
            assert!(
                took < Duration::from_millis(4000),
                "{label} attempt {attempt}: {took:?}"
            );
        }
    }
    assert!(lost_total > 0, "the loss was exercised");
    eprintln!("worst time to first media on the impaired link: {worst:?} (admission deadline 5 s)");
}
