//! Namespace-readiness race characterisation (Sprint 3.6A). Real loopback QUIC, pinned stack.
//!
//! A viewer that subscribes IMMEDIATELY after `connect()` must receive media: the publisher must
//! have its namespace announced before (or must hold) a SUBSCRIBE that arrives first. Each test
//! loops many attempts and prints the per-attempt outcome counts; `tokio::select!` ordering inside
//! the publisher is randomised per poll, so the "seed" is the attempt index plus the transport
//! mode (printed on failure).

mod support;

use bytes::Bytes;
use holochain_moq_protocol::TransportIdentity;
use holochain_moq_realtime::{
    certs,
    quic_transport::PreAdmissionLimits,
    transport::{Publication, Subscription},
    AccessControl, AccessPolicy, MoqLivePublication, MoqPublishNode, MoqSubscribeNode,
    PublishTransport, SubscribeTransport,
};
use std::time::Duration;
use support::*;

const ATTEMPTS: usize = 250;
const PER_ATTEMPT: Duration = Duration::from_secs(3);

async fn viewer_first_object(url: &str, pin: TransportIdentity) -> Result<Bytes, String> {
    let mut node = MoqSubscribeNode::new_with_pinned_identity(url.parse().unwrap(), "alice", pin)
        .map_err(|e| format!("{e:#}"))?;
    node.connect()
        .await
        .map_err(|e| format!("connect: {e:#}"))?;
    let mut sub = node
        .subscribe("t")
        .await
        .map_err(|e| format!("subscribe: {e:#}"))?;
    match tokio::time::timeout(PER_ATTEMPT, sub.recv()).await {
        Err(_) => Err("TIMEOUT: no object (subscribe never answered)".into()),
        Ok(Err(e)) => Err(format!("recv error: {e:#}")),
        Ok(Ok(None)) => Err("track ended".into()),
        Ok(Ok(Some(b))) => Ok(b),
    }
}

/// Public live publication, viewer subscribes immediately after connect.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn public_live_viewer_subscribing_immediately_always_gets_media() {
    let dir = temp_dir("nsrace-live");
    let (cert, key, identity) = certs::generate_localhost_cert_with_identity(&dir).unwrap();
    let (_k, alice) = keypair(1);
    let access = AccessControl::new(
        holochain_moq_protocol::SessionId(uuid::Uuid::new_v4()),
        alice,
        AccessPolicy::Public,
    );
    let mut publication = MoqLivePublication::bind_configured(
        "127.0.0.1:0".parse().unwrap(),
        &cert,
        &key,
        "alice",
        "t",
        Default::default(),
        Some(access),
        PreAdmissionLimits {
            max_per_source: 1000,
            max_preadmission_sessions: 1000,
            ..Default::default()
        },
    )
    .unwrap();
    let url = format!("https://{}", publication.local_addr());
    let sender = tokio::spawn(async move {
        let mut i = 0u64;
        loop {
            let _ = publication.send(Bytes::from(format!("m{i}"))).await;
            i += 1;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    let mut failures = Vec::new();
    for attempt in 0..ATTEMPTS {
        if let Err(e) = viewer_first_object(&url, identity).await {
            failures.push((attempt, e));
        }
    }
    sender.abort();
    eprintln!(
        "public_live: attempts={ATTEMPTS} failures={} first={:?}",
        failures.len(),
        failures.first()
    );
    assert!(
        failures.is_empty(),
        "{} of {ATTEMPTS} failed: {:?}",
        failures.len(),
        &failures[..failures.len().min(5)]
    );
}

/// `MoqPublishNode`: the publisher announces only when the application calls `publish()` after
/// `connect()`; the viewer subscribes right after ITS connect, i.e. possibly before that.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn publish_node_viewer_subscribing_before_publish_always_gets_media() {
    let dir = temp_dir("nsrace-node");
    let (cert, key, identity) = certs::generate_localhost_cert_with_identity(&dir).unwrap();
    let mut failures = Vec::new();
    for attempt in 0..ATTEMPTS {
        let mut node =
            MoqPublishNode::bind("127.0.0.1:0".parse().unwrap(), &cert, &key, "alice").unwrap();
        let url = format!("https://{}", node.local_addr());
        // Odd attempts: the application is slow to call publish() (viewer's SUBSCRIBE arrives first).
        let slow_publish = attempt % 2 == 1;
        let publisher = tokio::spawn(async move {
            node.connect()
                .await
                .map_err(|e| format!("pub connect: {e:#}"))?;
            if slow_publish {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            let mut p = node
                .publish("t")
                .await
                .map_err(|e| format!("publish: {e:#}"))?;
            for i in 0..200u32 {
                if p.send(Bytes::from(format!("m{i}"))).await.is_err() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Ok::<_, String>(())
        });
        let got = viewer_first_object(&url, identity).await;
        publisher.abort();
        if let Err(e) = got {
            failures.push((attempt, slow_publish, e));
        }
    }
    eprintln!(
        "publish_node: attempts={ATTEMPTS} failures={} first={:?}",
        failures.len(),
        failures.first()
    );
    assert!(
        failures.is_empty(),
        "{} of {ATTEMPTS} failed: {:?}",
        failures.len(),
        &failures[..failures.len().min(5)]
    );
}

/// Fast regression for the reproduced race: every attempt has the viewer's SUBSCRIBE waiting
/// before the application calls `publish()`. Before the fix about half of these failed, so 60 in
/// a row passing by luck has probability about 2^-60.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn subscribe_waiting_before_publish_is_served_every_time() {
    let dir = temp_dir("nsrace-regress");
    let (cert, key, identity) = certs::generate_localhost_cert_with_identity(&dir).unwrap();
    for attempt in 0..60 {
        let mut node =
            MoqPublishNode::bind("127.0.0.1:0".parse().unwrap(), &cert, &key, "alice").unwrap();
        let url = format!("https://{}", node.local_addr());
        let publisher = tokio::spawn(async move {
            node.connect().await.unwrap();
            // Long enough for the viewer's SUBSCRIBE to be sitting in the connection.
            tokio::time::sleep(Duration::from_millis(150)).await;
            let mut p = node.publish("t").await.unwrap();
            for i in 0..200u32 {
                if p.send(Bytes::from(format!("m{i}"))).await.is_err() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });
        let got = viewer_first_object(&url, identity).await;
        publisher.abort();
        assert!(got.is_ok(), "attempt {attempt}: {got:?}");
    }
}
