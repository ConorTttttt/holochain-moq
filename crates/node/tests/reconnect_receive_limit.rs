//! A publisher that exceeds the viewer's receive limits (real QUIC) ends the reconnecting
//! subscription TERMINALLY: the error downcasts to `ReceiveLimitExceeded`, it is not a transport
//! loss, and the reconnect layer does not redial in a loop. (Documented choice: terminal, not a
//! long backoff - a publisher that blows the ceiling will do so again on every session.)

use bytes::Bytes;
use holochain_moq_node::{
    ConnectionState, InMemoryPeerDirectory, RealtimeNode, ReconnectError, ReconnectingSubscriber,
    RetryPolicy,
};
use holochain_moq_protocol::{
    Endpoint, EndpointKind, Stream, StreamId, StreamKind, StreamLifecycle,
};
use holochain_moq_realtime::{
    certs, is_transport_lost, transport::Publication, MoqLivePublication, ReceiveLimitExceeded,
};
use std::{sync::Arc, time::Duration};

#[tokio::test(flavor = "multi_thread")]
async fn a_receive_limit_breach_is_terminal_and_never_loops() {
    let dir = std::env::temp_dir().join(format!(
        "moq-rl-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let (cert, key, identity) = certs::generate_localhost_cert_with_identity(&dir).unwrap();
    let mut publication =
        MoqLivePublication::bind("127.0.0.1:0".parse().unwrap(), &cert, &key, "alice", "t")
            .unwrap();
    // One object that DECLARES 17 MiB: over the 16 MiB default object ceiling.
    publication
        .send(Bytes::from(vec![0u8; 17 * 1024 * 1024]))
        .await
        .unwrap();
    let stats = publication.stats();
    let alice_dir = InMemoryPeerDirectory::new("alice");
    let bob = Arc::new(RealtimeNode::new(alice_dir.as_agent("bob")));
    let alice = RealtimeNode::new(alice_dir);
    alice
        .publish_endpoint(Endpoint {
            kind: EndpointKind::Direct,
            address: publication.local_addr().to_string(),
            transport_identity: identity,
        })
        .await
        .unwrap();
    let stream = Stream {
        stream_id: StreamId(uuid::Uuid::from_u128(1)),
        owner: "alice".to_string(),
        kind: StreamKind::Screen,
        namespace: "alice".into(),
        track: "t".into(),
        title: None,
        codec: None,
        lifecycle: StreamLifecycle::Active,
        created_at: 1,
        expires_at: None,
    };
    let mut sub = ReconnectingSubscriber::connect(
        bob,
        "alice".to_string(),
        stream,
        RetryPolicy {
            max_attempts: 5,
            initial_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
        },
    )
    .await
    .expect("initial session");
    let err = tokio::time::timeout(Duration::from_secs(10), sub.next())
        .await
        .expect("the breach must end the subscription promptly")
        .expect_err("a publisher beyond the ceiling is not a normal event");
    let ReconnectError::Subscription(inner) = err else {
        panic!("expected a terminal subscription error, got {err:?}");
    };
    assert!(
        inner.chain().any(|c| c.is::<ReceiveLimitExceeded>()),
        "distinct error reaches the caller: {inner:#}"
    );
    assert!(
        !is_transport_lost(&inner),
        "not retried as a transport loss"
    );
    assert_eq!(sub.state(), ConnectionState::Failed);
    assert_eq!(sub.reconnects(), 0);
    // No redial loop: the publisher's session ends and nothing connects again.
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(stats.session_count(), 0, "no new session after the breach");
    assert_eq!(
        stats.accepted_total(),
        1,
        "the publisher accepted exactly ONE session, ever"
    );
    assert_eq!(sub.reconnects(), 0);
}
