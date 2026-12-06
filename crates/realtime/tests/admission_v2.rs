//! Admission v2: adversarial and lifecycle tests over REAL local QUIC/TLS/MoQT (loopback, the
//! pinned stack, synthetic payloads, no Holochain, no third-party endpoints).
//!
//! Every test here runs a real publisher (`MoqLivePublication`) and real connections. Pure
//! logic (framing, binding, registry) is unit-tested inside `src/admission.rs`/`src/access.rs`
//! and is labelled as such there; nothing in this file is a unit test.

mod support;

use bytes::Bytes;
use holochain_moq_protocol::SessionId;
use holochain_moq_realtime::{
    admission_setup_error, is_admission_refused, is_transport_lost,
    quic_transport::{ClientEndpoint, PreAdmissionLimits},
    refusal_reason, retryable_admission_code,
    transport::{Publication, Subscription},
    AccessPolicy, AdmissionIdentity, AdmissionSetupError, MoqLivePublication, MoqSubscribeNode,
    RefusalReason, SubscribeTransport,
};
use std::{
    sync::{atomic::Ordering, Arc},
    time::{Duration, Instant},
};
use support::*;
use tokio::time::timeout;

fn sid() -> SessionId {
    SessionId(uuid::Uuid::new_v4())
}

fn lim(deadline_ms: u64) -> PreAdmissionLimits {
    PreAdmissionLimits {
        admission_deadline: Duration::from_millis(deadline_ms),
        ..PreAdmissionLimits::default()
    }
}

/// Send a numbered object every `every` until stopped; returns the publication back.
fn spawn_sender(
    mut publication: MoqLivePublication,
    every: Duration,
) -> (
    tokio::sync::oneshot::Sender<()>,
    tokio::task::JoinHandle<MoqLivePublication>,
) {
    let (stop, mut stopped) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let mut i = 0u64;
        let mut tick = tokio::time::interval(every);
        loop {
            tokio::select! {
                _ = &mut stopped => break,
                _ = tick.tick() => {
                    let _ = publication.send(Bytes::from(format!("media-{i}"))).await;
                    i += 1;
                }
            }
        }
        publication
    });
    (stop, task)
}

fn is_media(o: &Bytes) -> bool {
    o.starts_with(b"media-")
}

// ------------------------------------------------------------------------------------------
// Binding attacks (real transport)
// ------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn forwarded_proof_rejected() {
    // P: the real publisher; bob is allowed. X: a middle endpoint with its OWN certificate.
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bob_key, bob) = keypair(2);
    let mut p = bind_private_with("fwd-p", session, &alice, vec![bob.clone()], lim(2000));
    p.publication
        .send(Bytes::from_static(b"media-secret"))
        .await
        .unwrap();
    let hub = p.publication.keyframe_requests();

    let x_dir = temp_dir("fwd-x");
    let (cert, key, x_id) =
        holochain_moq_realtime::certs::generate_localhost_cert_with_identity(&x_dir).unwrap();
    let mut x = holochain_moq_realtime::quic_transport::ServerEndpoint::bind(
        "127.0.0.1:0".parse().unwrap(),
        &cert,
        &key,
        PreAdmissionLimits::default(),
    )
    .unwrap();
    assert_ne!(
        x_id, p.identity,
        "the forwarder must hold a different certificate"
    );

    // V (bob) dials X, believing it is the publisher: it pins X's certificate.
    let x_addr = x.local_addr();
    let viewer =
        tokio::spawn(
            async move { try_join(x_addr, x_id, session, Some(identity(bob_key, bob))).await },
        );

    // X accepts, completes MoQ setup, and reads V's proof object off V's control track.
    let acc = timeout(T, x.accept()).await.unwrap().unwrap();
    let (xs, _xp, xsub) =
        moq_transport::session::Session::accept(acc.session.clone(), None, acc.transport.moq())
            .await
            .unwrap();
    let xrun = tokio::spawn(async move {
        let _ = xs.run().await;
    });
    let mut xsub = xsub.unwrap();
    let proof = timeout(T, read_first_control_object(&mut xsub))
        .await
        .unwrap()
        .expect("V's proof object");
    assert_eq!(proof.len(), 153);
    let decoded = holochain_moq_realtime::decode_proof_v2(&proof).unwrap();
    assert_eq!(
        decoded.verifier_fp, x_id,
        "V's proof names the verifier V pinned (X)"
    );

    // X relays V's proof, byte for byte, to the real publisher P.
    let mut raw = RawViewer::connect(&format!("https://{}", p.addr), p.identity)
        .await
        .unwrap();
    raw.send_control(proof);
    raw.announce_control();
    let closed = raw
        .closed_within(T)
        .await
        .expect("P must refuse the forwarded proof");
    assert_eq!(closed, (0x4144, "hm-admission/wrong-verifier".to_string()));
    // No namespace, no media, no registry entry, no recovery activity for X's connection.
    assert!(
        !raw.namespace_announced_within(Duration::from_millis(300))
            .await
    );
    assert_eq!(p.access.registered_count(), 0);
    let stats = hub.stats();
    assert_eq!((stats.received, stats.control_sessions), (0, 0));
    viewer.abort();
    xrun.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_exporter_rejected_and_matching_exporter_admitted() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bob_key, bob) = keypair(2);
    let mut p = bind_private_with("wexp", session, &alice, vec![bob.clone()], lim(3000));
    p.publication
        .send(Bytes::from_static(b"media-x"))
        .await
        .unwrap();
    let url = format!("https://{}", p.addr);

    // A second connection to the same publisher supplies a REAL but wrong exporter.
    let other = ClientEndpoint::new_pinned(p.identity)
        .unwrap()
        .connect(&url.parse().unwrap())
        .await
        .unwrap();
    let mut a = RawViewer::connect(&url, p.identity).await.unwrap();
    let wrong = build_proof(
        &bob,
        &bob_key.verifying_key(),
        &bob_key,
        session,
        &p.identity,
        other.binding().exporter(),
    );
    a.send_control(wrong);
    a.announce_control();
    assert_eq!(
        a.closed_within(T).await,
        Some((0x4144, "hm-admission/invalid-proof".to_string()))
    );

    // Positive control: the SAME construction with this connection's own exporter is admitted.
    let mut b = RawViewer::connect(&url, p.identity).await.unwrap();
    let right = build_proof(
        &bob,
        &bob_key.verifying_key(),
        &bob_key,
        session,
        &p.identity,
        b.pinned.binding().exporter(),
    );
    b.send_control(right);
    b.announce_control();
    wait_until("bob admitted", || {
        p.access.admitted_agents() == vec![bob.clone()]
    })
    .await;
    drop(other);
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_verifier_fp_rejected() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bob_key, bob) = keypair(2);
    let p = bind_private_with("wfp", session, &alice, vec![bob.clone()], lim(3000));
    let mut a = RawViewer::connect(&format!("https://{}", p.addr), p.identity)
        .await
        .unwrap();
    let other_fp = holochain_moq_protocol::TransportIdentity {
        fingerprint: [9; 32],
    };
    let proof = build_proof(
        &bob,
        &bob_key.verifying_key(),
        &bob_key,
        session,
        &other_fp,
        a.pinned.binding().exporter(),
    );
    a.send_control(proof);
    a.announce_control();
    assert_eq!(
        a.closed_within(T).await,
        Some((0x4144, "hm-admission/wrong-verifier".to_string()))
    );
    assert_eq!(p.access.registered_count(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn v1_proof_refused_with_token() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bob_key, bob) = keypair(2);
    let p = bind_private_with("v1", session, &alice, vec![bob.clone()], lim(3000));
    let mut a = RawViewer::connect(&format!("https://{}", p.addr), p.identity)
        .await
        .unwrap();
    // A validly signed-looking v1 proof (test-only encoder): still refused by version.
    use ed25519_dalek::Signer;
    let sig = bob_key.sign(b"v1").to_bytes();
    a.send_control(encode_v1_proof(&bob, &sig));
    a.announce_control();
    assert_eq!(
        a.closed_within(T).await,
        Some((0x4144, "hm-admission/v1-unsupported".to_string()))
    );
    assert_eq!(p.access.registered_count(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_version_refused() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bob_key, bob) = keypair(2);
    let p = bind_private_with("unkver", session, &alice, vec![bob.clone()], lim(3000));
    for (n, version) in [0u8, 3, 9, 255].into_iter().enumerate() {
        let mut a = RawViewer::connect(&format!("https://{}", p.addr), p.identity)
            .await
            .unwrap();
        let good = build_proof(
            &bob,
            &bob_key.verifying_key(),
            &bob_key,
            session,
            &p.identity,
            a.pinned.binding().exporter(),
        );
        let mut obj = good.to_vec();
        obj[0] = version;
        a.send_control(Bytes::from(obj));
        a.announce_control();
        assert_eq!(
            a.closed_within(T).await,
            Some((0x4144, "hm-admission/version-unsupported".to_string())),
            "version {version} (case {n})"
        );
    }
}

// ------------------------------------------------------------------------------------------
// Viewer-side steps (nothing is sent on a local setup failure)
// ------------------------------------------------------------------------------------------

/// A viewer against an observing fake publisher; returns (viewer error, first control object the
/// publisher saw, if any).
async fn viewer_vs_observer(
    ident: Option<AdmissionIdentity>,
    unpinned: bool,
) -> (anyhow::Error, Option<Bytes>) {
    let mut obs = Observer::spawn(Duration::from_millis(1500), None);
    let url: url::Url = format!("https://{}", obs.addr).parse().unwrap();
    let mut node = if unpinned {
        MoqSubscribeNode::new(url, "alice", true).unwrap()
    } else {
        MoqSubscribeNode::new_with_pinned_identity(url, "alice", obs.identity).unwrap()
    };
    if let Some(i) = ident {
        node = node.with_admission_proof(sid(), i);
    }
    node.connect().await.unwrap();
    let err = refusal_of(node.subscribe("t").await).await;
    let seen = timeout(Duration::from_secs(5), obs.first_object.take().unwrap())
        .await
        .expect("observer never reported")
        .expect("observer dropped");
    (err, seen)
}

#[tokio::test(flavor = "multi_thread")]
async fn unpinned_cannot_present() {
    // Runtime half (the type-level half is the `compile_fail` doctest on `present_proof` and the
    // fact that `present_proof` takes a `PinnedConnection`): a node dialled WITHOUT a pin never
    // produces a proof, and nothing reaches the publisher.
    let (key, agent) = keypair(2);
    let (counting, calls) = counting_identity(key, agent);
    let (err, seen) = viewer_vs_observer(Some(counting), true).await;
    assert_eq!(
        admission_setup_error(&err),
        Some(AdmissionSetupError::Unpinned),
        "{err:#}"
    );
    assert!(
        !is_transport_lost(&err) && !is_admission_refused(&err),
        "{err:#}"
    );
    assert!(seen.is_none(), "an unpinned viewer must send nothing");
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "and must not even call the signer"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn identity_mismatch_terminal_no_send() {
    // The identity claims bob, but the signer signs as carol (a valid carol signature).
    let (_bk, bob) = keypair(2);
    let (ck, carol) = keypair(3);
    let ident = AdmissionIdentity::new(bob, signer(ck, carol));
    let (err, seen) = viewer_vs_observer(Some(ident), false).await;
    assert_eq!(
        admission_setup_error(&err),
        Some(AdmissionSetupError::IdentityMismatch),
        "{err:#}"
    );
    assert!(
        !is_transport_lost(&err) && !is_admission_refused(&err),
        "{err:#}"
    );
    assert!(seen.is_none(), "nothing may be sent on IdentityMismatch");
}

#[tokio::test(flavor = "multi_thread")]
async fn self_verify_failure_terminal_no_send() {
    // Right agent, garbage signature.
    let (_bk, bob) = keypair(2);
    let bad: holochain_moq_realtime::AdmissionSigner = {
        let bob = bob.clone();
        Arc::new(move |_, _| {
            let bob = bob.clone();
            Box::pin(async move { Ok((bob, [7u8; 64])) })
        })
    };
    let (err, seen) = viewer_vs_observer(Some(AdmissionIdentity::new(bob, bad)), false).await;
    assert_eq!(
        admission_setup_error(&err),
        Some(AdmissionSetupError::SelfVerifyFailed),
        "{err:#}"
    );
    assert!(
        !is_transport_lost(&err) && !is_admission_refused(&err),
        "{err:#}"
    );
    assert!(seen.is_none(), "nothing may be sent on SelfVerifyFailed");
}

#[tokio::test(flavor = "multi_thread")]
async fn v2_viewer_vs_v1_publisher_shows_upgrade_hint() {
    // A stand-in for a pre-v2 publisher: reads the first control object and refuses with the old
    // bare reason (no `hm-admission/` token).
    let mut obs = Observer::spawn(Duration::from_secs(5), Some((0x4144, "admission refused")));
    let (key, agent) = keypair(2);
    let url: url::Url = format!("https://{}", obs.addr).parse().unwrap();
    let mut node = MoqSubscribeNode::new_with_pinned_identity(url, "alice", obs.identity)
        .unwrap()
        .with_admission_proof(sid(), identity(key, agent));
    node.connect().await.unwrap();
    let err = refusal_of(node.subscribe("t").await).await;
    assert!(is_admission_refused(&err), "{err:#}");
    assert_eq!(refusal_reason(&err), Some(RefusalReason::Unspecified));
    let text = format!("{err:#}");
    assert!(text.contains("older version"), "{text}");
    assert!(text.contains("Ask them to upgrade"), "{text}");
    // The viewer did present a (153-byte) v2 proof.
    let seen = obs
        .first_object
        .take()
        .unwrap()
        .await
        .unwrap()
        .expect("the proof reached the publisher");
    assert_eq!(seen.len(), 153);
    assert_eq!(&seen[..2], &[2, 3]);
}

// ------------------------------------------------------------------------------------------
// Nothing is reachable before admission
// ------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn keyframe_before_proof_refused() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (_bk, bob) = keypair(2);
    let mut p = bind_private_with("kfbp", session, &alice, vec![bob], lim(3000));
    p.publication
        .send(Bytes::from_static(b"media-cached"))
        .await
        .unwrap();
    let hub = p.publication.keyframe_requests();

    // A viewer with NO identity whose first control object is a keyframe request.
    let url: url::Url = format!("https://{}", p.addr).parse().unwrap();
    let mut node = MoqSubscribeNode::new_with_pinned_identity(url, "alice", p.identity).unwrap();
    node.connect().await.unwrap();
    let sub = node.subscribe("t").await.unwrap();
    use holochain_moq_realtime::recovery::KeyframeRequester;
    sub.keyframe_requester().request_keyframe().unwrap();
    let err = refusal_of(Ok(sub)).await;
    assert!(is_admission_refused(&err), "{err:#}");
    assert_eq!(refusal_reason(&err), Some(RefusalReason::InvalidProof));
    let s = hub.stats();
    assert_eq!(
        (s.received, s.control_sessions),
        (0, 0),
        "no recovery before admission"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn no_media_namespace_cache_or_recovery_before_admission_and_deadline_0x4146() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (_bk, bob) = keypair(2);
    let mut p = bind_private_with("preadm", session, &alice, vec![bob], lim(1500));
    p.publication
        .send(Bytes::from_static(b"media-cached"))
        .await
        .unwrap();
    let hub = p.publication.keyframe_requests();

    // Withheld proof: MoQ session set up, control namespace announced, no proof object.
    let started = Instant::now();
    let mut raw = RawViewer::connect(&format!("https://{}", p.addr), p.identity)
        .await
        .unwrap();
    raw.announce_control();
    // No content namespace (so no media, and no cached group) for the whole pre-deadline window.
    assert!(
        !raw.namespace_announced_within(Duration::from_millis(900))
            .await
    );
    let s = hub.stats();
    assert_eq!((s.received, s.control_sessions), (0, 0));
    assert_eq!(p.access.registered_count(), 0);
    // Deadline: closed 0x4146 within deadline + slack.
    let closed = raw
        .closed_within(Duration::from_secs(4))
        .await
        .expect("not closed");
    assert_eq!(closed, (0x4146, "hm-admission/deadline".to_string()));
    assert!(
        started.elapsed() < Duration::from_millis(3500),
        "{:?}",
        started.elapsed()
    );
    let s = hub.stats();
    assert_eq!((s.received, s.control_sessions), (0, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn deadline_covers_setup_for_private_and_public_sessions() {
    let (_ak, alice) = keypair(1);
    let (_bk, bob) = keypair(2);
    for (label, policy) in [
        ("private", AccessPolicy::private([bob.clone()])),
        ("public", AccessPolicy::Public),
    ] {
        let p = bind_with_policy(&format!("dl-{label}"), sid(), &alice, policy, lim(700));
        // Stalled after QUIC/WebTransport: the dialler never sends CLIENT_SETUP.
        let started = Instant::now();
        let stalled = ClientEndpoint::new_pinned(p.identity)
            .unwrap()
            .connect(&format!("https://{}", p.addr).parse().unwrap())
            .await
            .unwrap();
        let err = timeout(Duration::from_secs(4), stalled.session().closed())
            .await
            .unwrap_or_else(|_| panic!("{label}: stalled connection not closed"));
        assert_eq!(
            close_of(&err),
            Some((0x4146, "hm-admission/deadline".to_string())),
            "{label}"
        );
        assert!(
            started.elapsed() < Duration::from_millis(3000),
            "{label}: {:?}",
            started.elapsed()
        );
        assert_eq!(p.access.registered_count(), 0, "{label}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn second_proof_ignored_and_media_flows_after_admission() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bob_key, bob) = keypair(2);
    let mut p = bind_private_with("second", session, &alice, vec![bob.clone()], lim(3000));
    p.publication
        .send(Bytes::from_static(b"media-hello"))
        .await
        .unwrap();
    let hub = p.publication.keyframe_requests();
    let mut raw = RawViewer::connect(&format!("https://{}", p.addr), p.identity)
        .await
        .unwrap();
    let proof = holochain_moq_realtime::present_proof(
        &raw.pinned,
        Some(&p.identity),
        session,
        &identity(bob_key.clone(), bob.clone()),
    )
    .await
    .unwrap();
    raw.send_control(proof.clone().into_bytes());
    raw.announce_control();
    wait_until("bob admitted", || {
        p.access.admitted_agents() == vec![bob.clone()]
    })
    .await;
    // A second proof (even a byte-identical valid one) and a malformed kind-3 object are never
    // evaluated: no refusal, no second registration, nothing reaches the keyframe hub.
    raw.send_control(proof.clone().into_bytes());
    raw.send_control(Bytes::from_static(&[2, 3, 1, 1, 0, 0]));
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(raw
        .closed_within(Duration::from_millis(100))
        .await
        .is_none());
    assert_eq!(p.access.registered_count(), 1);
    let s = hub.stats();
    assert_eq!(s.received, 0);
    // Media still flows to the admitted viewer.
    let obj = raw
        .first_media_object("alice", "t", Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(&obj[..], b"media-hello");
}

// ------------------------------------------------------------------------------------------
// Public sessions are untouched
// ------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn public_session_zero_overhead() {
    let (_ak, alice) = keypair(1);
    for (label, with_registry) in [("registry-public", true), ("no-registry", false)] {
        let (mut publication, addr, id, registry) = if with_registry {
            let s = bind_with_policy(label, sid(), &alice, AccessPolicy::Public, lim(5000));
            (s.publication, s.addr, s.identity, Some(s.access))
        } else {
            let dir = temp_dir(label);
            let (cert, key, id) =
                holochain_moq_realtime::certs::generate_localhost_cert_with_identity(&dir).unwrap();
            let p =
                MoqLivePublication::bind("127.0.0.1:0".parse().unwrap(), &cert, &key, "alice", "t")
                    .unwrap();
            let addr = p.local_addr();
            (p, addr, id, None)
        };
        publication
            .send(Bytes::from_static(b"media-now"))
            .await
            .unwrap();
        let hub = publication.keyframe_requests();
        // A viewer that never announces a control namespace and never sends a proof: if the
        // publisher waited on the control track before `publish_namespace`, this would stall.
        let started = Instant::now();
        let mut raw = RawViewer::connect(&format!("https://{addr}"), id)
            .await
            .unwrap();
        let obj = raw
            .first_media_object("alice", "t", Duration::from_secs(3))
            .await
            .unwrap_or_else(|e| panic!("{label}: {e:#}"));
        assert_eq!(&obj[..], b"media-now");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{label}: {:?}",
            started.elapsed()
        );
        let s = hub.stats();
        assert_eq!((s.received, s.control_sessions), (0, 0), "{label}");
        if let Some(r) = registry {
            assert_eq!(
                r.registered_count(),
                1,
                "{label}: a public viewer is registered"
            );
            assert!(
                r.admitted_agents().is_empty(),
                "{label}: nobody was 'admitted'"
            );
        }
    }
}

// ------------------------------------------------------------------------------------------
// Revocation and policy transitions on ACTIVE sessions
// ------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn revoke_active_viewer_no_media_after_1s_and_reconnect_refused() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let (ck, carol) = keypair(3);
    let p = bind_private_with(
        "revoke",
        session,
        &alice,
        vec![bob.clone(), carol.clone()],
        lim(3000),
    );
    let (addr, pin, access) = (p.addr, p.identity, p.access.clone());
    let (stop, sender) = spawn_sender(p.publication, Duration::from_millis(20));

    let mut bob_sub = try_join(addr, pin, session, Some(identity(bk.clone(), bob.clone())))
        .await
        .unwrap();
    let mut carol_sub = try_join(addr, pin, session, Some(identity(ck, carol.clone())))
        .await
        .unwrap();
    for sub in [&mut bob_sub, &mut carol_sub] {
        let o = timeout(T, sub.recv()).await.unwrap().unwrap().unwrap();
        assert!(is_media(&o));
    }
    assert_eq!(access.admitted_agents().len(), 2);

    // Revoke bob while he is connected and receiving.
    let t0 = Instant::now();
    access.set_policy(AccessPolicy::private([carol.clone()]));
    assert_eq!(
        access.admitted_agents(),
        vec![carol.clone()],
        "closed before set_policy returned"
    );
    // Bob's stream ends in a definitive refusal within 1 s; anything still in flight drains first.
    let err = loop {
        match timeout(Duration::from_secs(1), bob_sub.recv()).await {
            Ok(Ok(Some(_))) => assert!(t0.elapsed() < Duration::from_secs(1), "media after 1 s"),
            Ok(Ok(None)) => panic!("clean end for a revoked viewer"),
            Ok(Err(e)) => break e,
            Err(_) => panic!("no revocation observed within 1 s of set_policy"),
        }
    };
    assert!(is_admission_refused(&err), "{err:#}");
    assert_eq!(refusal_reason(&err), Some(RefusalReason::Revoked));
    assert!(err.to_string().contains("removed"), "{err:#}");
    assert!(!is_transport_lost(&err));
    // The allowed viewer is unaffected.
    for _ in 0..5 {
        let o = timeout(T, carol_sub.recv())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(is_media(&o));
    }
    // Reconnect is refused.
    let again = refusal_of(try_join(addr, pin, session, Some(identity(bk, bob))).await).await;
    assert_eq!(
        refusal_reason(&again),
        Some(RefusalReason::NotAllowed),
        "{again:#}"
    );

    let _ = stop.send(());
    sender
        .await
        .unwrap()
        .finish(Duration::from_millis(50))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn public_to_private_closes_public_viewers_0x4147_and_reconnect_runs_v2() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let p = bind_with_policy("p2p", session, &alice, AccessPolicy::Public, lim(1500));
    let (addr, pin, access) = (p.addr, p.identity, p.access.clone());
    let (stop, sender) = spawn_sender(p.publication, Duration::from_millis(20));

    // One anonymous public viewer and one that carries an identity (so a reconnect can run v2).
    let mut anon = try_join(addr, pin, session, None).await.unwrap();
    let (counting, calls) = counting_identity(bk.clone(), bob.clone());
    let mut with_id = try_join(addr, pin, session, Some(counting.clone()))
        .await
        .unwrap();
    for sub in [&mut anon, &mut with_id] {
        assert!(is_media(
            &timeout(T, sub.recv()).await.unwrap().unwrap().unwrap()
        ));
    }
    assert_eq!(access.registered_count(), 2);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    access.set_policy(AccessPolicy::private([bob.clone()]));
    assert_eq!(
        access.registered_count(),
        0,
        "every public viewer was closed"
    );
    for (name, sub) in [("anon", &mut anon), ("with_id", &mut with_id)] {
        let err = loop {
            match timeout(Duration::from_secs(2), sub.recv()).await {
                Ok(Ok(Some(_))) => {}
                Ok(Ok(None)) => panic!("{name}: clean end"),
                Ok(Err(e)) => break e,
                Err(_) => panic!("{name}: not closed"),
            }
        };
        assert_eq!(
            retryable_admission_code(&err),
            Some(0x4147),
            "{name}: {err:#}"
        );
        assert!(
            is_transport_lost(&err),
            "{name}: must be retryable by the reconnect layer"
        );
        assert!(!is_admission_refused(&err), "{name}");
    }

    // The reconnect of the viewer with an identity runs v2 and is admitted.
    let mut again = try_join(addr, pin, session, Some(counting)).await.unwrap();
    assert!(is_media(
        &timeout(T, again.recv()).await.unwrap().unwrap().unwrap()
    ));
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "one signature per connection attempt"
    );
    assert_eq!(access.admitted_agents(), vec![bob]);
    // The anonymous viewer cannot prove anything: the publisher closes it at its deadline
    // (retryable `0x4146`; see the report: v2 has no explicit "no identity" signal).
    let err = refusal_of(try_join(addr, pin, session, None).await).await;
    assert_eq!(retryable_admission_code(&err), Some(0x4146), "{err:#}");

    let _ = stop.send(());
    sender
        .await
        .unwrap()
        .finish(Duration::from_millis(50))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn private_to_public_keeps_admitted() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let p = bind_private_with("p2pub", session, &alice, vec![bob.clone()], lim(1500));
    let (addr, pin, access) = (p.addr, p.identity, p.access.clone());
    let (stop, sender) = spawn_sender(p.publication, Duration::from_millis(20));
    let mut sub = try_join(addr, pin, session, Some(identity(bk, bob.clone())))
        .await
        .unwrap();
    assert!(is_media(
        &timeout(T, sub.recv()).await.unwrap().unwrap().unwrap()
    ));

    access.set_policy(AccessPolicy::Public);
    tokio::time::sleep(Duration::from_millis(400)).await;
    for _ in 0..5 {
        let o = timeout(T, sub.recv()).await.unwrap().unwrap().unwrap();
        assert!(is_media(&o), "the admitted viewer keeps receiving");
    }
    assert_eq!(access.admitted_agents(), vec![bob]);
    // And a viewer with no identity is now simply served.
    let mut anon = try_join(addr, pin, session, None).await.unwrap();
    assert!(is_media(
        &timeout(T, anon.recv()).await.unwrap().unwrap().unwrap()
    ));

    let _ = stop.send(());
    sender
        .await
        .unwrap()
        .finish(Duration::from_millis(50))
        .await;
}

/// REAL-TRANSPORT race: many connection attempts race a revocation; afterwards nobody who is no
/// longer allowed is admitted. (The 1000-interleaving thread stress of the registry itself is the
/// UNIT test `access::tests::register_vs_set_policy_race_*`.)
#[tokio::test(flavor = "multi_thread")]
async fn register_vs_set_policy_race_over_real_connections() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let p = bind_private_with("race", session, &alice, vec![bob.clone()], lim(2000));
    let (addr, pin, access) = (p.addr, p.identity, p.access.clone());
    let (stop, sender) = spawn_sender(p.publication, Duration::from_millis(20));
    for round in 0..15u32 {
        access.set_policy(AccessPolicy::private([bob.clone()]));
        let id = identity(bk.clone(), bob.clone());
        let join = tokio::spawn(async move { try_join(addr, pin, session, Some(id)).await });
        // Revoke at a varying moment during the join.
        tokio::time::sleep(Duration::from_millis(u64::from(round % 5) * 10)).await;
        access.set_policy(AccessPolicy::private([]));
        let joined = timeout(T, join).await.unwrap().unwrap();
        // However it interleaved: policy is "nobody", so nothing may remain admitted...
        wait_until("no survivor", || access.admitted_agents().is_empty()).await;
        assert!(access.all_registered_satisfy_policy(), "round {round}");
        // ...and the viewer (if it got a subscription at all) is ended.
        if let Ok(mut sub) = joined {
            let end = timeout(Duration::from_secs(3), async {
                loop {
                    match sub.recv().await {
                        Ok(Some(_)) => {}
                        other => return other.is_err(),
                    }
                }
            })
            .await
            .expect("revoked viewer still receiving");
            assert!(end, "round {round}: ended cleanly instead of being closed");
        }
    }
    let _ = stop.send(());
    sender
        .await
        .unwrap()
        .finish(Duration::from_millis(50))
        .await;
}

// ------------------------------------------------------------------------------------------
// Close codes in both transport modes
// ------------------------------------------------------------------------------------------

async fn classification_for(scheme: &str) {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let (ck, carol) = keypair(3);
    let url = |addr| format!("{scheme}://{addr}");

    // 0x4144 not-allowed (terminal) and 0x4144 revoked.
    let p = bind_private_with(
        &format!("cc-{scheme}"),
        session,
        &alice,
        vec![bob.clone()],
        lim(1000),
    );
    let (addr, pin, access) = (p.addr, p.identity, p.access.clone());
    let (stop, sender) = spawn_sender(p.publication, Duration::from_millis(20));
    let err =
        refusal_of(try_join_url(&url(addr), pin, session, Some(identity(ck, carol))).await).await;
    assert_eq!(
        refusal_reason(&err),
        Some(RefusalReason::NotAllowed),
        "{scheme}: {err:#}"
    );
    assert!(!is_transport_lost(&err), "{scheme}");
    assert!(
        err.to_string().contains("allowed list"),
        "{scheme}: {err:#}"
    );

    let mut sub = try_join_url(&url(addr), pin, session, Some(identity(bk, bob)))
        .await
        .unwrap_or_else(|e| panic!("{scheme}: bob: {e:#}"));
    assert!(is_media(
        &timeout(T, sub.recv()).await.unwrap().unwrap().unwrap()
    ));
    access.set_policy(AccessPolicy::private([]));
    let err = loop {
        match timeout(Duration::from_secs(3), sub.recv()).await {
            Ok(Ok(Some(_))) => {}
            Ok(Ok(None)) => panic!("{scheme}: clean end"),
            Ok(Err(e)) => break e,
            Err(_) => panic!("{scheme}: revoked viewer not closed"),
        }
    };
    assert_eq!(
        refusal_reason(&err),
        Some(RefusalReason::Revoked),
        "{scheme}: {err:#}"
    );

    // 0x4146 deadline (retryable): no proof.
    let err = refusal_of(try_join_url(&url(addr), pin, session, None).await).await;
    assert_eq!(
        retryable_admission_code(&err),
        Some(0x4146),
        "{scheme}: {err:#}"
    );
    assert!(is_transport_lost(&err), "{scheme}");

    // 0x4147 policy-changed (retryable): a public viewer when the session turns private.
    access.set_policy(AccessPolicy::Public);
    let mut anon = try_join_url(&url(addr), pin, session, None).await.unwrap();
    assert!(is_media(
        &timeout(T, anon.recv()).await.unwrap().unwrap().unwrap()
    ));
    access.set_policy(AccessPolicy::private([]));
    let err = loop {
        match timeout(Duration::from_secs(3), anon.recv()).await {
            Ok(Ok(Some(_))) => {}
            Ok(Ok(None)) => panic!("{scheme}: clean end"),
            Ok(Err(e)) => break e,
            Err(_) => panic!("{scheme}: public viewer not closed"),
        }
    };
    assert_eq!(
        retryable_admission_code(&err),
        Some(0x4147),
        "{scheme}: {err:#}"
    );
    assert!(is_transport_lost(&err), "{scheme}");

    let _ = stop.send(());
    sender
        .await
        .unwrap()
        .finish(Duration::from_millis(50))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn close_code_classified_both_modes_webtransport() {
    classification_for("https").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn close_code_classified_both_modes_raw_quic() {
    classification_for("moqt").await;
}

// ------------------------------------------------------------------------------------------
// Bounded pre-admission resources
// ------------------------------------------------------------------------------------------

/// Flood the pre-admission pool with stalled clients (QUIC + CONNECT done, no CLIENT_SETUP) while
/// an admitted viewer keeps receiving; an allow-listed viewer is admitted once slots free up.
async fn flood(label: &str, limits: PreAdmissionLimits, expect_ok_at_most: usize) {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let (ck, carol) = keypair(3);
    let deadline = limits.admission_deadline;
    let p = bind_private_with(
        label,
        session,
        &alice,
        vec![bob.clone(), carol.clone()],
        limits,
    );
    let (addr, pin) = (p.addr, p.identity);
    let (stop, sender) = spawn_sender(p.publication, Duration::from_millis(20));
    let mut bob_sub = try_join(addr, pin, session, Some(identity(bk, bob)))
        .await
        .unwrap();
    assert!(is_media(
        &timeout(T, bob_sub.recv()).await.unwrap().unwrap().unwrap()
    ));

    // The flood.
    let client = ClientEndpoint::new_pinned(pin).unwrap();
    let url: url::Url = format!("https://{addr}").parse().unwrap();
    let mut held = Vec::new();
    let mut refused = 0;
    for _ in 0..12 {
        match timeout(Duration::from_secs(3), client.connect(&url)).await {
            Ok(Ok(pc)) => held.push(pc),
            _ => refused += 1,
        }
    }
    assert!(
        held.len() <= expect_ok_at_most,
        "{label}: {} stalled admitted",
        held.len()
    );
    assert!(
        refused >= 12 - expect_ok_at_most,
        "{label}: only {refused} refused"
    );

    // The admitted viewer is isolated from the flood: it keeps receiving the whole time.
    for _ in 0..5 {
        assert!(is_media(
            &timeout(Duration::from_secs(1), bob_sub.recv())
                .await
                .unwrap()
                .unwrap()
                .unwrap()
        ));
    }
    // Stalled clients are closed at the deadline with the retryable overload/deadline code.
    for pc in &held {
        let err = timeout(deadline + Duration::from_secs(3), pc.session().closed())
            .await
            .unwrap_or_else(|_| panic!("{label}: stalled client not closed"));
        assert_eq!(
            close_of(&err),
            Some((0x4146, "hm-admission/deadline".to_string())),
            "{label}"
        );
    }
    // An allow-listed viewer is admitted within a bounded budget once the slots are free.
    let start = Instant::now();
    let mut carol_sub = loop {
        match timeout(
            Duration::from_secs(5),
            try_join(
                addr,
                pin,
                session,
                Some(identity(ck.clone(), carol.clone())),
            ),
        )
        .await
        {
            Ok(Ok(s)) => break s,
            _ if start.elapsed() < deadline + Duration::from_secs(3) => {
                tokio::time::sleep(Duration::from_millis(100)).await
            }
            Ok(Err(e)) => panic!("{label}: carol never admitted: {e:#}"),
            Err(_) => panic!("{label}: carol never admitted (timed out)"),
        }
    };
    assert!(is_media(
        &timeout(T, carol_sub.recv())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
    ));
    let _ = stop.send(());
    sender
        .await
        .unwrap()
        .finish(Duration::from_millis(50))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn per_source_cap_and_isolated_preadmission_pool() {
    // Per-source cap: 3 per source (all loopback), pool large.
    flood(
        "flood-src",
        PreAdmissionLimits {
            admission_deadline: Duration::from_millis(1500),
            max_per_source: 3,
            ..PreAdmissionLimits::default()
        },
        3,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn aggregate_preadmission_pool_cap() {
    // Aggregate pool of 4 (per-source cap high enough not to be what limits it).
    flood(
        "flood-pool",
        PreAdmissionLimits {
            admission_deadline: Duration::from_millis(1500),
            max_preadmission_sessions: 4,
            max_per_source: 64,
            ..PreAdmissionLimits::default()
        },
        4,
    )
    .await;
}

// ------------------------------------------------------------------------------------------
// Zero Holochain calls after admission
// ------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn zero_holochain_calls_after_admission() {
    // NOTE: the invariant tested is: one signature per connection ATTEMPT, none for any media
    // object or keyframe recovery. Maximum-admission-age renewal (`crate::renewal`) is a documented
    // EXPLICIT EXCEPTION that signs once per renewal while media flows (see the `admission`
    // module docs); it is pending owner acceptance and does not relax this test.
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let p = bind_private_with("zero", session, &alice, vec![bob.clone()], lim(3000));
    let (addr, pin) = (p.addr, p.identity);
    let hub = p.publication.keyframe_requests();
    let (stop, sender) = spawn_sender(p.publication, Duration::from_millis(20));
    let (counting, calls) = counting_identity(bk, bob);

    let mut sub = try_join(addr, pin, session, Some(counting.clone()))
        .await
        .unwrap();
    // Media proves admission happened (signing runs in the session task, after `subscribe`).
    assert!(is_media(
        &timeout(T, sub.recv()).await.unwrap().unwrap().unwrap()
    ));
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "exactly one signature for the connection"
    );
    // Media and several keyframe-recovery requests: none of it signs again.
    use holochain_moq_realtime::recovery::KeyframeRequester;
    let requester = sub.keyframe_requester();
    for _ in 0..4 {
        requester.request_keyframe().unwrap();
        for _ in 0..5 {
            assert!(is_media(
                &timeout(T, sub.recv()).await.unwrap().unwrap().unwrap()
            ));
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
    wait_until(
        "recovery reached the hub (post-admission control track works)",
        || hub.stats().received >= 1,
    )
    .await;
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "no signing during media/recovery"
    );
    // A reconnect is a new connection attempt: exactly one more.
    let mut again = try_join(addr, pin, session, Some(counting)).await.unwrap();
    assert!(is_media(
        &timeout(T, again.recv()).await.unwrap().unwrap().unwrap()
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    let _ = stop.send(());
    sender
        .await
        .unwrap()
        .finish(Duration::from_millis(50))
        .await;
}

// ------------------------------------------------------------------------------------------
// Non-cooperative viewer: cancellation reaches the per-session tasks
// ------------------------------------------------------------------------------------------

async fn noncooperative(scheme: &str) {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let p = bind_private_with(
        &format!("noncoop-{scheme}"),
        session,
        &alice,
        vec![bob.clone()],
        lim(3000),
    );
    let (addr, pin, access) = (p.addr, p.identity, p.access.clone());
    let (stop, sender) = spawn_sender(p.publication, Duration::from_millis(10));
    let mut raw = RawViewer::connect(&format!("{scheme}://{addr}"), pin)
        .await
        .unwrap();
    let proof = holochain_moq_realtime::present_proof(
        &raw.pinned,
        Some(&pin),
        session,
        &identity(bk, bob.clone()),
    )
    .await
    .unwrap();
    raw.send_control(proof.into_bytes());
    raw.announce_control();
    wait_until("bob admitted", || {
        access.admitted_agents() == vec![bob.clone()]
    })
    .await;
    let mut arrivals = raw.stream_media("alice", "t").await.unwrap();
    assert!(timeout(T, arrivals.recv()).await.unwrap().is_some());

    // The viewer never reacts to the close: it keeps reading whatever still reaches it.
    let t0 = Instant::now();
    access.set_policy(AccessPolicy::private([]));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let mut late = 0;
    while let Ok(at) = arrivals.try_recv() {
        if at > t0 + Duration::from_secs(1) {
            late += 1;
        }
    }
    assert_eq!(
        late, 0,
        "{scheme}: media reached a revoked viewer more than 1 s after revocation"
    );
    let _ = stop.send(());
    sender
        .await
        .unwrap()
        .finish(Duration::from_millis(50))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn revoke_noncooperative_viewer_webtransport() {
    noncooperative("https").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn revoke_noncooperative_viewer_raw_quic() {
    noncooperative("moqt").await;
}

// ------------------------------------------------------------------------------------------
// The admission deadline INCLUDES the viewer's signing time
// ------------------------------------------------------------------------------------------

fn delayed(id: AdmissionIdentity, by: Duration) -> AdmissionIdentity {
    let inner = id.signer.clone();
    let s: holochain_moq_realtime::AdmissionSigner = Arc::new(move |sid, ch| {
        let fut = inner(sid, ch);
        Box::pin(async move {
            tokio::time::sleep(by).await;
            fut.await
        })
    });
    AdmissionIdentity::new(id.agent, s)
}

/// The publisher's deadline (here 3 s; 5 s in production) runs from the incoming connection, so a
/// signer (a conductor zome call in production) that takes longer than the deadline minus the
/// connection setup loses the race and is closed with the RETRYABLE `0x4146`; one inside it wins.
#[tokio::test(flavor = "multi_thread")]
async fn admission_deadline_includes_signing_latency() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let mut p = bind_private_with("slowsign", session, &alice, vec![bob.clone()], lim(3000));
    p.publication
        .send(Bytes::from_static(b"media-x"))
        .await
        .unwrap();
    let (addr, pin) = (p.addr, p.identity);
    let mut ok = try_join(
        addr,
        pin,
        session,
        Some(delayed(
            identity(bk.clone(), bob.clone()),
            Duration::from_millis(1500),
        )),
    )
    .await
    .unwrap();
    assert!(is_media(
        &timeout(T, ok.recv()).await.unwrap().unwrap().unwrap()
    ));

    let started = Instant::now();
    let err = refusal_of(
        try_join(
            addr,
            pin,
            session,
            Some(delayed(identity(bk, bob), Duration::from_millis(4500))),
        )
        .await,
    )
    .await;
    assert_eq!(retryable_admission_code(&err), Some(0x4146), "{err:#}");
    assert!(is_transport_lost(&err));
    assert!(
        started.elapsed() < Duration::from_millis(4400),
        "closed at the deadline, not after signing"
    );
}

/// The node crate classifies a connect failure as an identity mismatch by the text marker
/// "transport identity mismatch" anywhere in the error chain (`NodeError::
/// is_transport_identity_mismatch`). Pin it against the REAL viewer path (wrong pin, real QUIC).
#[tokio::test(flavor = "multi_thread")]
async fn wrong_pin_error_chain_carries_the_identity_mismatch_marker() {
    let (_ak, alice) = keypair(1);
    let p = bind_with_policy("wrongpin", sid(), &alice, AccessPolicy::Public, lim(2000));
    let mut wrong = p.identity;
    wrong.fingerprint[0] ^= 0xFF;
    let err = try_join(p.addr, wrong, sid(), None)
        .await
        .err()
        .expect("a wrong pin must not connect");
    assert!(
        err.chain()
            .any(|c| c.to_string().contains("transport identity mismatch")),
        "{err:#}"
    );
    assert!(!is_admission_refused(&err), "{err:#}");
}

// ------------------------------------------------------------------------------------------
// Cancelled / expired connections are never admitted afterwards
// ------------------------------------------------------------------------------------------

/// A viewer that is cancelled (dropped) while its signer is still working never shows up as
/// admitted, its pool slot is released promptly, and a later attempt is unaffected.
#[tokio::test(flavor = "multi_thread")]
async fn cancelled_viewer_with_slow_signer_is_never_admitted_afterwards() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let p = bind_private_with("cancel", session, &alice, vec![bob.clone()], lim(4000));
    let (addr, pin, access) = (p.addr, p.identity, p.access.clone());
    let stats = p.publication.stats();

    // The signer takes 1.5 s; the viewer is torn down after 300 ms.
    let slow = delayed(
        identity(bk.clone(), bob.clone()),
        Duration::from_millis(1500),
    );
    let url: url::Url = format!("https://{addr}").parse().unwrap();
    let mut node = MoqSubscribeNode::new_with_pinned_identity(url, "alice", pin)
        .unwrap()
        .with_admission_proof(session, slow);
    node.connect().await.unwrap();
    let sub = node.subscribe("t").await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    drop(sub);
    drop(node);
    wait_until("publisher session released", || stats.session_count() == 0).await;
    // Well past the point the signer would have finished: still nobody admitted or registered.
    tokio::time::sleep(Duration::from_millis(1800)).await;
    assert!(access.admitted_agents().is_empty());
    assert_eq!(access.registered_count(), 0);

    // A fresh, fast attempt is admitted normally (nothing stale interferes).
    let mut p = p;
    p.publication
        .send(Bytes::from_static(b"media-x"))
        .await
        .unwrap();
    let mut ok = try_join(addr, pin, session, Some(identity(bk, bob.clone())))
        .await
        .unwrap();
    assert!(is_media(
        &timeout(T, ok.recv()).await.unwrap().unwrap().unwrap()
    ));
    assert_eq!(access.admitted_agents(), vec![bob]);
}

// ------------------------------------------------------------------------------------------
// Per-agent cap, shared registry across publications
// ------------------------------------------------------------------------------------------

/// One allowed agent cannot take every admitted slot: past the per-agent cap its connections are
/// refused retryably (`0x4146`), while another allowed agent is still admitted.
#[tokio::test(flavor = "multi_thread")]
async fn one_agent_cannot_take_all_admitted_sessions() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let (ck, carol) = keypair(3);
    let dir = temp_dir("agentcap");
    let (cert, key, pin) =
        holochain_moq_realtime::certs::generate_localhost_cert_with_identity(&dir).unwrap();
    let access = holochain_moq_realtime::AccessControl::with_max_sessions_per_agent(
        session,
        alice,
        AccessPolicy::private([bob.clone(), carol.clone()]),
        2,
    );
    let mut publication = MoqLivePublication::bind_configured(
        "127.0.0.1:0".parse().unwrap(),
        &cert,
        &key,
        "alice",
        "t",
        Default::default(),
        Some(access.clone()),
        lim(2000),
    )
    .unwrap();
    publication
        .send(Bytes::from_static(b"media-x"))
        .await
        .unwrap();
    let addr = publication.local_addr();

    let mut held = Vec::new();
    for _ in 0..2 {
        let mut s = try_join(addr, pin, session, Some(identity(bk.clone(), bob.clone())))
            .await
            .unwrap();
        assert!(is_media(
            &timeout(T, s.recv()).await.unwrap().unwrap().unwrap()
        ));
        held.push(s);
    }
    // The third bob connection is refused retryably, and receives nothing.
    let err =
        refusal_of(try_join(addr, pin, session, Some(identity(bk.clone(), bob.clone()))).await)
            .await;
    assert_eq!(retryable_admission_code(&err), Some(0x4146), "{err:#}");
    assert!(!is_admission_refused(&err));
    assert_eq!(
        access
            .admitted_agents()
            .iter()
            .filter(|a| **a == bob)
            .count(),
        2
    );
    // Another allowed agent still gets in.
    let mut c = try_join(addr, pin, session, Some(identity(ck, carol.clone())))
        .await
        .unwrap();
    assert!(is_media(
        &timeout(T, c.recv()).await.unwrap().unwrap().unwrap()
    ));
    // And a slot frees when one of bob's sessions ends.
    drop(held.pop());
    wait_until("bob below the cap", || {
        access
            .admitted_agents()
            .iter()
            .filter(|a| **a == bob)
            .count()
            == 1
    })
    .await;
    let mut again = try_join(addr, pin, session, Some(identity(bk, bob)))
        .await
        .unwrap();
    assert!(is_media(
        &timeout(T, again.recv()).await.unwrap().unwrap().unwrap()
    ));
}

/// Audio and video publications of one session share ONE `AccessControl`: a single revocation
/// closes the viewer on both.
#[tokio::test(flavor = "multi_thread")]
async fn two_publications_sharing_one_registry_are_both_revoked_by_one_set_policy() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let access = holochain_moq_realtime::AccessControl::new(
        session,
        alice,
        AccessPolicy::private([bob.clone()]),
    );
    let mut pubs = Vec::new();
    for label in ["video", "audio"] {
        let dir = temp_dir(label);
        let (cert, key, pin) =
            holochain_moq_realtime::certs::generate_localhost_cert_with_identity(&dir).unwrap();
        let publication = MoqLivePublication::bind_with_access_control(
            "127.0.0.1:0".parse().unwrap(),
            &cert,
            &key,
            "alice",
            "t",
            Default::default(),
            access.clone(),
        )
        .unwrap();
        let addr = publication.local_addr();
        let (stop, task) = spawn_sender(publication, Duration::from_millis(20));
        pubs.push((addr, pin, stop, task));
    }
    let mut subs = Vec::new();
    for (addr, pin, _, _) in &pubs {
        let mut s = try_join(
            *addr,
            *pin,
            session,
            Some(identity(bk.clone(), bob.clone())),
        )
        .await
        .unwrap();
        assert!(is_media(
            &timeout(T, s.recv()).await.unwrap().unwrap().unwrap()
        ));
        subs.push(s);
    }
    assert_eq!(
        access.admitted_agents().len(),
        2,
        "one registry entry per publication"
    );
    access.set_policy(AccessPolicy::private([]));
    assert!(access.admitted_agents().is_empty());
    for (i, sub) in subs.iter_mut().enumerate() {
        let err = loop {
            match timeout(Duration::from_secs(2), sub.recv()).await {
                Ok(Ok(Some(_))) => {}
                Ok(Ok(None)) => panic!("publication {i}: clean end"),
                Ok(Err(e)) => break e,
                Err(_) => panic!("publication {i}: not revoked"),
            }
        };
        assert_eq!(
            refusal_reason(&err),
            Some(RefusalReason::Revoked),
            "publication {i}: {err:#}"
        );
    }
    for (_, _, stop, task) in pubs {
        let _ = stop.send(());
        task.await.unwrap().finish(Duration::from_millis(20)).await;
    }
}
