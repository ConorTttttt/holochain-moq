//! A viewer that asks for a namespace the publisher does not offer is told so at once (real QUIC,
//! real MoQT). `moq-transport` parks a SUBSCRIBE for an unknown namespace, so without the check of
//! the publisher's announcement the viewer would wait 30 s for an answer that never comes.

mod support;

use bytes::Bytes;
use holochain_moq_protocol::{SessionId, TransportIdentity};
use holochain_moq_realtime::{
    certs, is_namespace_not_offered, is_transport_lost,
    transport::{Publication, Subscription},
    AdmissionIdentity, MoqLivePublication, MoqSubscribeNode, SubscribeTransport,
};
use std::{net::SocketAddr, time::Duration};
use support::*;
use tokio::time::timeout;

const PROMPT: Duration = Duration::from_secs(5);

async fn first_result(
    addr: SocketAddr,
    pin: TransportIdentity,
    namespace: &str,
    proof: Option<(SessionId, AdmissionIdentity)>,
) -> anyhow::Result<Option<Bytes>> {
    let url = format!("https://{addr}").parse().unwrap();
    let mut node = MoqSubscribeNode::new_with_pinned_identity(url, namespace, pin).unwrap();
    if let Some((id, identity)) = proof {
        node = node.with_admission_proof(id, identity);
    }
    node.connect().await.unwrap();
    let mut sub = node.subscribe("t").await.unwrap();
    timeout(PROMPT, sub.recv())
        .await
        .expect("the viewer was left waiting")
}

fn assert_not_offered(result: anyhow::Result<Option<Bytes>>) {
    let err = result.expect_err("nothing may be delivered from another namespace");
    assert!(is_namespace_not_offered(&err), "{err:#}");
    assert!(!is_transport_lost(&err), "the connection was fine: {err:#}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_public_viewer_of_another_namespace_is_told_at_once() {
    let dir = temp_dir("ns-public");
    let (cert, key, pin) = certs::generate_localhost_cert_with_identity(&dir).unwrap();
    let mut publication = MoqLivePublication::bind(
        "127.0.0.1:0".parse().unwrap(),
        &cert,
        &key,
        "screenshare/b",
        "t",
    )
    .unwrap();
    publication.send(Bytes::from_static(b"b")).await.unwrap();
    let addr = publication.local_addr();

    assert_not_offered(first_result(addr, pin, "screenshare/a", None).await);
    // The name of an older publisher is just as different.
    assert_not_offered(first_result(addr, pin, "screenshare", None).await);
    let own = first_result(addr, pin, "screenshare/b", None).await;
    assert_eq!(own.unwrap(), Some(Bytes::from_static(b"b")));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_admitted_private_viewer_of_another_namespace_is_told_at_once() {
    let (_, alice) = keypair(1);
    let (bob_key, bob) = keypair(2);
    let id = SessionId(uuid::Uuid::new_v4());
    // The support server publishes in namespace "alice".
    let mut server = bind_private_with("ns-private", id, &alice, vec![bob.clone()], limits(T));
    server
        .publication
        .send(Bytes::from_static(b"b"))
        .await
        .unwrap();
    let proof = || Some((id, identity(bob_key.clone(), bob.clone())));

    assert_not_offered(first_result(server.addr, server.identity, "alice/a", proof()).await);
    let own = first_result(server.addr, server.identity, "alice", proof()).await;
    assert_eq!(own.unwrap(), Some(Bytes::from_static(b"b")));
}
