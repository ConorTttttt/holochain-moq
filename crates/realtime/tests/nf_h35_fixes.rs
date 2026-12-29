//! Sprint 3.5B transport fixes, through the real pinned stack on loopback: admitted per-source
//! caps, cancellable admission (slow signer), and the request-id budget.

mod support;

use bytes::Bytes;
use holochain_moq_protocol::SessionId;
use holochain_moq_realtime::{
    certs,
    quic_transport::{PreAdmissionLimits, SetupError},
    transport::{Publication, Subscription},
    AccessControl, AccessPolicy, AdmissionIdentity, AdmissionSigner, MoqLivePublication,
    MoqSubscribeNode, SubscribeTransport,
};
use moq_transport::{
    coding::TrackNamespace,
    serve::{self, TrackReaderMode},
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::Duration;
use support::*;

fn sid() -> SessionId {
    SessionId(uuid::Uuid::new_v4())
}

/// Public publication bound dual-stack: 127.0.0.1 (seen as IPv4) and [::1] are two sources.
fn bind_public_any(
    label: &str,
    limits: PreAdmissionLimits,
) -> (
    MoqLivePublication,
    u16,
    holochain_moq_protocol::TransportIdentity,
) {
    let dir = temp_dir(label);
    let (cert, key, identity) = certs::generate_localhost_cert_with_identity(&dir).unwrap();
    let (_k, alice) = keypair(1);
    let access = AccessControl::new(sid(), alice, AccessPolicy::Public);
    let publication = MoqLivePublication::bind_configured(
        "[::]:0".parse().unwrap(),
        &cert,
        &key,
        "alice",
        "t",
        Default::default(),
        Some(access),
        limits,
    )
    .unwrap();
    let port = publication.local_addr().port();
    (publication, port, identity)
}

async fn first_object(
    port: u16,
    host: &str,
    pin: holochain_moq_protocol::TransportIdentity,
) -> anyhow::Result<(
    MoqSubscribeNode,
    Bytes,
    holochain_moq_realtime::MoqSubscription,
)> {
    let mut node = MoqSubscribeNode::new_with_pinned_identity(
        format!("https://{host}:{port}").parse()?,
        "alice",
        pin,
    )?;
    node.connect().await?;
    let mut sub = node.subscribe("t").await?;
    let obj = tokio::time::timeout(Duration::from_secs(5), sub.recv())
        .await
        .map_err(|_| anyhow::anyhow!("timed out"))??
        .ok_or_else(|| anyhow::anyhow!("ended"))?;
    Ok((node, obj, sub))
}

#[tokio::test(flavor = "multi_thread")]
async fn one_source_cannot_fill_the_admitted_pool_but_a_second_source_joins() {
    let limits = PreAdmissionLimits {
        max_admitted_per_source: 3,
        ..Default::default()
    };
    let (mut publication, port, pin) = bind_public_any("admcap", limits);
    let sender = tokio::spawn(async move {
        let mut i = 0u64;
        loop {
            let _ = publication.send(Bytes::from(format!("m{i}"))).await;
            i += 1;
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    });
    let mut held = Vec::new();
    for _ in 0..3 {
        held.push(
            first_object(port, "127.0.0.1", pin)
                .await
                .expect("within the cap"),
        );
    }
    // The fourth public session from the same source is refused at admission (0x4146 overload).
    let extra = first_object(port, "127.0.0.1", pin).await;
    assert!(
        extra.is_err(),
        "a 4th admitted session from one source must be refused"
    );
    // Another source is unaffected.
    let other = first_object(port, "[::1]", pin).await;
    assert!(
        other.is_ok(),
        "a second source must still be admitted: {:?}",
        other.err()
    );
    // Releasing one of the first source's sessions frees a slot for it again.
    drop(held.remove(0));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(first_object(port, "127.0.0.1", pin).await.is_ok());
    sender.abort();
}

fn delayed(inner: AdmissionIdentity, by: Duration, calls: Arc<AtomicUsize>) -> AdmissionIdentity {
    let signer = inner.signer.clone();
    let slow: AdmissionSigner = Arc::new(move |sid, ch| {
        let signer = signer.clone();
        let calls = calls.clone();
        Box::pin(async move {
            calls.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(by).await;
            signer(sid, ch).await
        })
    });
    AdmissionIdentity::new(inner.agent, slow)
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_during_a_slow_signer_is_never_admitted_afterwards() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let p = bind_private_with(
        "h1cancel",
        session,
        &alice,
        vec![bob.clone()],
        PreAdmissionLimits::default(),
    );
    let stats = p.publication.stats();
    let calls = Arc::new(AtomicUsize::new(0));
    let slow = delayed(
        identity(bk, bob),
        Duration::from_millis(1500),
        calls.clone(),
    );
    let mut node = MoqSubscribeNode::new_with_pinned_identity(
        format!("https://{}", p.addr).parse().unwrap(),
        "alice",
        p.identity,
    )
    .unwrap()
    .with_admission_proof(session, slow);
    node.connect().await.unwrap();
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
    // `subscribe` returns Ok long before admission: that is NOT "admitted".
    let mut sub = node
        .subscribe_with_cancel("t", async move {
            let _ = cancel_rx.await;
        })
        .await
        .expect("subscribe returns Ok before admission is decided");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(calls.load(Ordering::SeqCst), 1, "the signer is running");
    cancel_tx.send(()).unwrap();
    let err = tokio::time::timeout(Duration::from_secs(3), sub.recv())
        .await
        .expect("cancel must end the subscription promptly")
        .expect_err("a cancelled admission ends in an error");
    assert!(
        err.chain()
            .any(|c| c.downcast_ref::<SetupError>() == Some(&SetupError::Cancelled)),
        "{err:#}"
    );
    // Nobody is admitted - not now, and not once the abandoned signer would have finished.
    assert_eq!(p.access.registered_count(), 0);
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(
        p.access.registered_count(),
        0,
        "a cancelled signer is never admitted later"
    );
    assert_eq!(stats.session_count(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn ten_subscribe_cycles_fit_in_one_admitted_session() {
    let (mut publication, port, pin) = bind_public_any("reqid", PreAdmissionLimits::default());
    let sender = tokio::spawn(async move {
        let mut i = 0u64;
        loop {
            let _ = publication.send(Bytes::from(format!("m{i}"))).await;
            i += 1;
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    });
    let mut viewer = RawViewer::connect(&format!("https://127.0.0.1:{port}"), pin)
        .await
        .unwrap();
    let mut announced = tokio::time::timeout(T, viewer.subscriber.published_namespace())
        .await
        .unwrap()
        .expect("namespace announced");
    announced.ok().unwrap();
    for cycle in 0..10 {
        let (writer, reader) =
            serve::Track::new(TrackNamespace::from_utf8_path("alice"), "t").produce();
        let mut sub = viewer.subscriber.clone();
        let task = tokio::spawn(async move {
            let r = sub.subscribe(writer).await;
            eprintln!("subscribe task ended: {r:?}");
            r
        });
        let mode = tokio::time::timeout(Duration::from_secs(5), reader.mode())
            .await
            .unwrap_or_else(|_| panic!("cycle {cycle}: no track mode"));
        let mode = match mode {
            Ok(m) => m,
            Err(e) => {
                let why = tokio::time::timeout(Duration::from_secs(1), task).await;
                panic!("cycle {cycle}: track mode error {e:?}; subscribe ended: {why:?}");
            }
        };
        let TrackReaderMode::Subgroups(mut groups) = mode else {
            panic!("not subgroups");
        };
        let mut g = tokio::time::timeout(Duration::from_secs(5), groups.next())
            .await
            .unwrap_or_else(|_| panic!("cycle {cycle}: no group"))
            .unwrap()
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), g.read_next())
            .await
            .unwrap_or_else(|_| panic!("cycle {cycle}: no object"))
            .unwrap()
            .unwrap();
        task.abort(); // unsubscribe
                      // Let the viewer-side bookkeeping release the track before subscribing to it again.
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    drop(announced);
    sender.abort();
}
