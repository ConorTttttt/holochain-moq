//! A publisher that offers another namespace than the stream's (real QUIC): the reconnecting
//! subscriber looks the endpoint up once more, then fails terminally. It never loops and never
//! delivers an object of the other namespace.

use bytes::Bytes;
use holochain_moq_node::{
    ConnectionState, Event, InMemoryPeerDirectory, RealtimeNode, ReconnectError,
    ReconnectingSubscriber, RetryPolicy,
};
use holochain_moq_protocol::{
    Endpoint, EndpointKind, Stream, StreamId, StreamKind, StreamLifecycle,
};
use holochain_moq_realtime::{
    certs, is_namespace_not_offered, transport::Publication, MoqLivePublication,
};
use std::{sync::Arc, time::Duration};

#[tokio::test(flavor = "multi_thread")]
async fn another_namespace_is_retried_once_and_then_terminal() {
    let dir = std::env::temp_dir().join(format!(
        "moq-rns-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let (cert, key, identity) = certs::generate_localhost_cert_with_identity(&dir).unwrap();
    let mut publication = MoqLivePublication::bind(
        "127.0.0.1:0".parse().unwrap(),
        &cert,
        &key,
        "screenshare/b",
        "t",
    )
    .unwrap();
    publication.send(Bytes::from_static(b"b")).await.unwrap();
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
        namespace: "screenshare/a".into(),
        track: "t".into(),
        title: None,
        codec: None,
        lifecycle: StreamLifecycle::Active,
        created_at: 1,
        expires_at: None,
    };
    let mut sub =
        ReconnectingSubscriber::connect(bob, "alice".to_string(), stream, RetryPolicy::default())
            .await
            .expect("the transport itself works");

    let limit = Duration::from_secs(10);
    let first = tokio::time::timeout(limit, sub.next()).await.unwrap();
    assert!(matches!(first, Ok(Event::Reconnected { .. })), "{first:?}");
    let second = tokio::time::timeout(limit, sub.next()).await.unwrap();
    let Err(ReconnectError::Subscription(inner)) = second else {
        panic!("expected a terminal subscription error, got {second:?}");
    };
    assert!(is_namespace_not_offered(&inner), "{inner:#}");
    assert_eq!(sub.state(), ConnectionState::Failed);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(stats.accepted_total(), 2, "one retry, no redial loop");
}
