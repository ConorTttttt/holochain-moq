//! Stage 14F: the real security boundary, at the layer that actually enforces it -
//! no `screenshare`, no Holochain conductor, real QUIC/TLS/MoQT throughout. This is
//! the "hostile client bypasses the normal path" proof: every viewer here talks
//! straight to `MoqLivePublication` via `MoqSubscribeNode`, exactly as a bypassing
//! client would, using only the publisher's discovered (address, identity) - nothing
//! here goes through `screenshare`'s `watch()`/`find_joinable_session` at all.

//! The security boundary at the layer that actually enforces it (ported to Admission v2): no
//! `screenshare`, no Holochain conductor, real QUIC/TLS/MoQT throughout. This is the "hostile
//! client bypasses the normal path" proof: every viewer here talks straight to
//! `MoqLivePublication` via `MoqSubscribeNode` (or, where a hostile proof must reach the publisher,
//! a raw viewer), using only the publisher's discovered (address, identity) - nothing here goes
//! through `screenshare`'s `watch()`/`find_joinable_session` at all.
//!
//! Every scenario of the v1 version of this file is kept; the ones whose v1 mechanics no longer
//! exist (a viewer signing for a different session, a forged signature) are expressed against v2
//! semantics. See the per-test notes where the expected outcome is v2-specific (a viewer that
//! never presents a proof now meets the publisher's admission deadline: `0x4146`, retryable).

mod support;

use ed25519_dalek::Signer;
use holochain_moq_protocol::{signing_payload, AgentPubKeyB64, Challenge, SessionId};
use holochain_moq_realtime::{
    certs,
    quic_transport::PreAdmissionLimits,
    refusal_reason, retryable_admission_code,
    transport::{Publication, Subscription},
    AccessPolicy, AdmissionIdentity, MoqLivePublication, RefusalReason,
};
use std::{sync::Arc, time::Duration};
use support::{identity as signer, keypair, refusal_of, try_join, wait_until, T};
use tokio::time::timeout;

/// Server wrapper with a SHORT admission deadline (1.5 s): a viewer that never presents a proof is
/// closed at that deadline, and these tests would otherwise each wait the production 5 s.
type Server = support::Server;

fn bind_private(
    label: &str,
    session_id: SessionId,
    self_agent: &AgentPubKeyB64,
    allowed: Vec<AgentPubKeyB64>,
) -> Server {
    support::bind_private_with(
        label,
        session_id,
        self_agent,
        allowed,
        PreAdmissionLimits {
            admission_deadline: Duration::from_millis(1500),
            ..PreAdmissionLimits::default()
        },
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn a_private_session_serves_an_allowed_agent_and_refuses_everyone_else() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter("holochain_moq_realtime=debug,moq_transport=debug")
        .with_test_writer()
        .try_init();
    let session_id = SessionId(uuid::Uuid::new_v4());
    let (_alice_key, alice_agent) = keypair(1); // the publisher itself
    let (bob_key, bob_agent) = keypair(2); // allowed
    let (carol_key, carol_agent) = keypair(3); // NOT allowed

    let mut server = bind_private("private", session_id, &alice_agent, vec![bob_agent.clone()]);
    server
        .publication
        .send(bytes::Bytes::from_static(b"secret"))
        .await
        .unwrap();
    let stats = server.publication.stats();

    // 1-2-3: Bob presents a valid proof and receives real media.
    let mut bob = timeout(
        T,
        try_join(
            server.addr,
            server.identity,
            session_id,
            Some(signer(bob_key, bob_agent)),
        ),
    )
    .await
    .expect("bob's join hung")
    .expect("bob, who is allowed, must be admitted");
    assert_eq!(bob.recv().await.unwrap().unwrap(), b"secret".as_slice());

    // 4-5: Carol - discovered the same publisher, but is not allowed - is refused, and
    // never receives anything, however long she waits.
    let carol = timeout(
        T,
        try_join(
            server.addr,
            server.identity,
            session_id,
            Some(signer(carol_key, carol_agent)),
        ),
    )
    .await
    .expect("carol's join hung");
    match carol {
        Err(_) => {} // refused before a MoqSubscription even existed
        Ok(mut sub) => {
            // Even if a transient MoQ subscription was established, no media crosses:
            let got = timeout(Duration::from_secs(2), sub.recv()).await;
            assert!(
                got.is_err() || matches!(got, Ok(Err(_))),
                "carol received something: {got:?}"
            );
        }
    }

    // A hostile client presenting NO proof at all - exactly what bypassing
    // `screenshare`'s watch()/find_joinable_session entirely looks like - fares no
    // better than Carol.
    let hostile = timeout(T, try_join(server.addr, server.identity, session_id, None))
        .await
        .expect("hostile join hung");
    match hostile {
        Err(_) => {}
        Ok(mut sub) => {
            let got = timeout(Duration::from_secs(2), sub.recv()).await;
            assert!(
                got.is_err() || matches!(got, Ok(Err(_))),
                "hostile client received something: {got:?}"
            );
        }
    }

    // 5 (restated): the publisher's own admission path was reached for the
    // unauthorized attempts (never `publish_namespace`) - `send` still only reaches
    // the one legitimate session. The refused sessions' server-side teardown can
    // trail their clients' failed `try_join` slightly, so this is polled.
    wait_until("only bob's session to remain admitted", || {
        stats.session_count() == 1
    })
    .await;

    // 6: a fresh, valid Bob proof against the very same publisher succeeds again.
    let (bob_key2, bob_agent2) = keypair(2);
    let mut bob2 = timeout(
        T,
        try_join(
            server.addr,
            server.identity,
            session_id,
            Some(signer(bob_key2, bob_agent2)),
        ),
    )
    .await
    .expect("bob's second join hung")
    .expect("bob is admitted again");
    assert_eq!(bob2.recv().await.unwrap().unwrap(), b"secret".as_slice());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replayed_or_cross_session_proof_is_rejected() {
    let session_a = SessionId(uuid::Uuid::new_v4());
    let session_b = SessionId(uuid::Uuid::new_v4());
    let (alice_key, alice_agent) = keypair(10);
    let (bob_key, bob_agent) = keypair(11);
    let _ = alice_key;

    // Bob is allowed on BOTH sessions, but a proof he signs FOR session_b must not
    // authenticate a connection to the publisher of session_a.
    let server_a = bind_private(
        "cross-session",
        session_a,
        &alice_agent,
        vec![bob_agent.clone()],
    );

    // Sign for session_b, present it to server_a's publisher (which expects session_a).
    let wrong_session_signer = signer(bob_key, bob_agent);
    let joined = timeout(
        T,
        try_join(
            server_a.addr,
            server_a.identity,
            session_b,
            Some(wrong_session_signer),
        ),
    )
    .await
    .expect("join hung");
    match joined {
        Err(_) => {}
        Ok(mut sub) => {
            let got = timeout(Duration::from_secs(2), sub.recv()).await;
            assert!(
                got.is_err() || matches!(got, Ok(Err(_))),
                "cross-session proof was accepted: {got:?}"
            );
        }
    }
    let stats_a = server_a.publication.stats();
    wait_until("the cross-session attempt to be refused", || {
        stats_a.session_count() == 0
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_public_session_is_unaffected_and_needs_no_proof() {
    let session_id = SessionId(uuid::Uuid::new_v4());
    let dir = std::env::temp_dir().join(format!("moq-admission-public-{}", std::process::id()));
    let (cert, key, identity) = certs::generate_localhost_cert_with_identity(&dir).unwrap();
    let mut publication =
        MoqLivePublication::bind("127.0.0.1:0".parse().unwrap(), &cert, &key, "alice", "t")
            .unwrap();
    let addr = publication.local_addr();
    publication
        .send(bytes::Bytes::from_static(b"hello"))
        .await
        .unwrap();

    // No admission proof needed - byte-for-byte the pre-Stage-14F path.
    let mut sub = timeout(T, try_join(addr, identity, session_id, None))
        .await
        .expect("join hung")
        .expect("a public session needs no proof");
    assert_eq!(sub.recv().await.unwrap().unwrap(), b"hello".as_slice());
}

// ---- Stage 15.2: a definitive refusal is distinguishable from a lost transport ----
//
// Before this stage a refused viewer saw only `connection error: closed` - identical to a
// crashed publisher - so the reconnect layer treated a permanent refusal as transient
// and retried it. The publisher now closes a refused session with a dedicated
// application code (only AFTER `admit` has failed, i.e. still strictly before
// `publish_namespace`, so the 14F invariant is untouched) and the viewer surfaces it as
// `AdmissionRefused`, which is deliberately NOT `TransportLost`.

use holochain_moq_realtime::{is_admission_refused, is_transport_lost};

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_viewer_learns_it_was_refused_not_that_the_transport_was_lost() {
    let session_id = SessionId(uuid::Uuid::new_v4());
    let (_alice_key, alice_agent) = keypair(1);
    let (_bob_key, bob_agent) = keypair(2);
    let (carol_key, carol_agent) = keypair(3); // signs correctly, but NOT allowed
    let server = bind_private("refusal-1", session_id, &alice_agent, vec![bob_agent]);

    let carol = timeout(
        T,
        try_join(
            server.addr,
            server.identity,
            session_id,
            Some(signer(carol_key, carol_agent)),
        ),
    )
    .await
    .expect("carol's join hung");
    let err = refusal_of(carol).await;
    assert!(is_admission_refused(&err), "not marked refused: {err:#}");
    assert!(
        !is_transport_lost(&err),
        "a refusal must not look like a transient transport loss: {err:#}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_viewer_with_no_proof_or_a_bad_proof_is_refused_definitively_too() {
    let session_id = SessionId(uuid::Uuid::new_v4());
    let (_alice_key, alice_agent) = keypair(1);
    let (bob_key, bob_agent) = keypair(2);
    let server = bind_private(
        "refusal-2",
        session_id,
        &alice_agent,
        vec![bob_agent.clone()],
    );

    // No proof at all (a hostile client bypassing every application layer). v2: nothing marks
    // this viewer as refused except the publisher's admission deadline, which closes with the
    // RETRYABLE code `0x4146 hm-admission/deadline` (v1 closed it `0x4144` after its own timeout).
    // The invariant that matters is unchanged: it is closed and receives zero media.
    let none = timeout(T, try_join(server.addr, server.identity, session_id, None))
        .await
        .expect("hung");
    let err = refusal_of(none).await;
    assert_eq!(
        retryable_admission_code(&err),
        Some(0x4146),
        "no-proof: {err:#}"
    );
    assert!(!is_admission_refused(&err), "no-proof: {err:#}");

    // Bob's genuine key, but the proof is bound to a DIFFERENT session id (replay).
    let other_session = SessionId(uuid::Uuid::new_v4());
    let replay = timeout(
        T,
        try_join(
            server.addr,
            server.identity,
            other_session,
            Some(signer(bob_key, bob_agent)),
        ),
    )
    .await
    .expect("hung");
    let err = refusal_of(replay).await;
    assert!(is_admission_refused(&err), "cross-session replay: {err:#}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_admitted_viewer_whose_publisher_dies_sees_transport_lost_not_a_refusal() {
    let session_id = SessionId(uuid::Uuid::new_v4());
    let (_alice_key, alice_agent) = keypair(1);
    let (bob_key, bob_agent) = keypair(2);
    let mut server = bind_private(
        "refusal-3",
        session_id,
        &alice_agent,
        vec![bob_agent.clone()],
    );
    server
        .publication
        .send(bytes::Bytes::from_static(b"secret"))
        .await
        .unwrap();
    let mut bob = timeout(
        T,
        try_join(
            server.addr,
            server.identity,
            session_id,
            Some(signer(bob_key, bob_agent)),
        ),
    )
    .await
    .unwrap()
    .expect("bob is admitted");
    assert_eq!(bob.recv().await.unwrap().unwrap(), b"secret".as_slice());

    server.publication.abort().await;
    let err = timeout(T, bob.recv())
        .await
        .expect("recv hung")
        .expect_err("the publisher aborted");
    assert!(is_transport_lost(&err), "{err:#}");
    assert!(
        !is_admission_refused(&err),
        "an ordinary loss must never be reported as a refusal: {err:#}"
    );
}

#[tokio::test]
async fn empty_allowlist_denies_all_non_publisher_viewers_with_zero_media_objects() {
    let (pub_key, pub_agent) = keypair(10);
    let (viewer_key, viewer_agent) = keypair(11);
    let session_id = SessionId(uuid::Uuid::new_v4());

    // Empty allowlist: private session where ONLY the publisher itself is allowed.
    let mut srv = bind_private("empty-allowlist", session_id, &pub_agent, vec![]);
    let addr = srv.addr;
    let identity = srv.identity;

    let send_task = tokio::spawn(async move {
        for i in 0..40u64 {
            let _ = srv
                .publication
                .send(bytes::Bytes::from(format!("secret-{i}")))
                .await;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        srv
    });

    // External viewer with a valid Ed25519 proof for its own identity is refused with 0 objects.
    let joined = try_join(
        addr,
        identity,
        session_id,
        Some(signer(viewer_key, viewer_agent)),
    )
    .await;
    let err = refusal_of(joined).await;
    assert!(
        is_admission_refused(&err),
        "empty allowlist must refuse non-publisher definitively: {err:#}"
    );

    // Publisher itself is still admitted.
    let mut self_sub = try_join(addr, identity, session_id, Some(signer(pub_key, pub_agent)))
        .await
        .expect("publisher itself must still be admitted on empty allowlist");
    let first = timeout(T, self_sub.recv())
        .await
        .expect("timed out")
        .expect("recv failed")
        .expect("expected object");
    assert!(first.starts_with(b"secret-"));
    drop(self_sub);

    let srv = send_task.await.unwrap();
    srv.publication.finish(Duration::from_millis(50)).await;
}

#[tokio::test]
async fn forged_identity_and_revoked_allowlist_on_reconnect_deliver_zero_objects() {
    let (_pub_key, pub_agent) = keypair(20);
    let (bob_key, bob_agent) = keypair(21);
    let (mallory_key, _mallory_agent) = keypair(22);
    let session_id = SessionId(uuid::Uuid::new_v4());

    let server = bind_private("revoke", session_id, &pub_agent, vec![bob_agent.clone()]);
    let (addr, identity, access) = (server.addr, server.identity, server.access.clone());
    let mut publication = server.publication;

    let send_task = tokio::spawn(async move {
        for i in 0..80u64 {
            let _ = publication
                .send(bytes::Bytes::from(format!("frame-{i}")))
                .await;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        publication
    });

    // 1. Forged identity: Mallory signs with her own key while claiming Bob's allowed agent ID.
    //    (a) The library viewer refuses to even send such a proof (self-verification): terminal,
    //        local, nothing sent.
    let forged_signer: holochain_moq_realtime::AdmissionSigner = {
        let mallory_key = mallory_key.clone();
        let claimed_bob = bob_agent.clone();
        let bob_vk = bob_key.verifying_key();
        Arc::new(move |sid: SessionId, challenge: Challenge| {
            let (mk, claimed) = (mallory_key.clone(), claimed_bob.clone());
            Box::pin(async move {
                let payload = signing_payload(sid, &challenge, &bob_vk);
                let sig = mk.sign(&payload).to_bytes();
                Ok((claimed, sig))
            })
        })
    };
    let local_err = refusal_of(
        try_join(
            addr,
            identity,
            session_id,
            Some(AdmissionIdentity::new(bob_agent.clone(), forged_signer)),
        )
        .await,
    )
    .await;
    assert_eq!(
        holochain_moq_realtime::admission_setup_error(&local_err),
        Some(holochain_moq_realtime::AdmissionSetupError::SelfVerifyFailed),
        "{local_err:#}"
    );
    //    (b) A RAW hostile viewer that bypasses the library and sends the forged proof anyway is
    //        refused definitively by the publisher.
    let mut raw = support::RawViewer::connect(&format!("https://{addr}"), identity)
        .await
        .unwrap();
    let forged = support::build_proof(
        &bob_agent,
        &bob_key.verifying_key(),
        &mallory_key,
        session_id,
        &identity,
        raw.pinned.binding().exporter(),
    );
    raw.send_control(forged);
    raw.announce_control();
    let closed = raw
        .closed_within(T)
        .await
        .expect("forged proof not refused");
    assert_eq!(
        closed,
        (0x4144, "hm-admission/invalid-proof".to_string()),
        "forged identity claim must be refused definitively"
    );
    drop(raw);

    // 2. Bob connects while allowed -> receives media.
    let mut bob_sub = try_join(
        addr,
        identity,
        session_id,
        Some(signer(bob_key.clone(), bob_agent.clone())),
    )
    .await
    .expect("bob must be admitted while on allowlist");
    let obj = timeout(T, bob_sub.recv())
        .await
        .expect("timed out")
        .expect("recv failed")
        .expect("expected object");
    assert!(obj.starts_with(b"frame-"));
    drop(bob_sub);

    // 3. Revoke Bob from allowlist -> reconnect attempt with fresh valid proof is refused with 0 objects.
    access.set_policy(AccessPolicy::private([]));
    let revoked_err =
        refusal_of(try_join(addr, identity, session_id, Some(signer(bob_key, bob_agent))).await)
            .await;
    assert!(
        is_admission_refused(&revoked_err),
        "revoked viewer must be refused on reconnect: {revoked_err:#}"
    );
    assert_eq!(
        refusal_reason(&revoked_err),
        Some(RefusalReason::NotAllowed)
    );

    let publication = send_task.await.unwrap();
    publication.finish(Duration::from_millis(50)).await;
}

#[tokio::test]
async fn multi_subscriber_isolation_allowed_viewer_unaffected_by_rejected_attackers() {
    let (_pub_key, pub_agent) = keypair(30);
    let (alice_key, alice_agent) = keypair(31);
    let (eve_key, eve_agent) = keypair(32);
    let session_id = SessionId(uuid::Uuid::new_v4());

    let mut srv = bind_private(
        "isolation",
        session_id,
        &pub_agent,
        vec![alice_agent.clone()],
    );
    let addr = srv.addr;
    let identity = srv.identity;

    let send_task = tokio::spawn(async move {
        for i in 0..80u64 {
            let _ = srv
                .publication
                .send(bytes::Bytes::from(format!("media-{i}")))
                .await;
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        srv
    });

    // Allowed subscriber Alice starts receiving.
    let mut alice_sub = try_join(
        addr,
        identity,
        session_id,
        Some(signer(alice_key, alice_agent)),
    )
    .await
    .expect("alice must be admitted");
    let first = timeout(T, alice_sub.recv())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(first.starts_with(b"media-"));

    // Concurrent unauthorised attackers (wrong agent + no proof) are rejected with 0 objects.
    let (eve_res, anon_res) = tokio::join!(
        refusal_of(try_join(addr, identity, session_id, Some(signer(eve_key, eve_agent))).await),
        refusal_of(try_join(addr, identity, session_id, None).await),
    );
    assert!(is_admission_refused(&eve_res));
    // The anonymous viewer never presents a proof: closed at the deadline (retryable, 0x4146).
    assert_eq!(retryable_admission_code(&anon_res), Some(0x4146));

    // Alice continues receiving uninterrupted media objects.
    let mut received = 0usize;
    while received < 5 {
        if let Some(obj) = timeout(T, alice_sub.recv()).await.unwrap().unwrap() {
            assert!(obj.starts_with(b"media-"));
            received += 1;
        } else {
            break;
        }
    }
    assert!(
        received >= 5,
        "allowed subscriber must continue uninterrupted"
    );
    drop(alice_sub);

    let srv = send_task.await.unwrap();
    srv.publication.finish(Duration::from_millis(50)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn slow_admitted_subscriber_cannot_bypass_revocation_on_reconnect() {
    let (_pub_key, pub_agent) = keypair(40);
    let (bob_key, bob_agent) = keypair(41);
    let session_id = SessionId(uuid::Uuid::new_v4());

    let server = bind_private(
        "slow-revoke",
        session_id,
        &pub_agent,
        vec![bob_agent.clone()],
    );
    let (addr, identity, access) = (server.addr, server.identity, server.access.clone());
    let mut publication = server.publication;

    let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
    let send_task = tokio::spawn(async move {
        let mut i = 0u64;
        let mut ticker = tokio::time::interval(Duration::from_millis(5));
        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                _ = ticker.tick() => {
                    let _ = publication
                        .send(bytes::Bytes::from(format!("private-frame-{i}")))
                        .await;
                    i += 1;
                }
            }
        }
        publication
    });

    // Bob connects while allowed and reads slowly enough to trigger stale-age eviction.
    let mut bob_sub = try_join(
        addr,
        identity,
        session_id,
        Some(signer(bob_key.clone(), bob_agent.clone())),
    )
    .await
    .expect("bob must be admitted initially");
    let first = timeout(T, bob_sub.recv()).await.unwrap().unwrap().unwrap();
    assert!(first.starts_with(b"private-frame-"));
    tokio::time::sleep(Duration::from_millis(750)).await;
    let second = timeout(T, bob_sub.recv()).await.unwrap().unwrap().unwrap();
    assert!(second.starts_with(b"private-frame-"));
    assert!(
        bob_sub.overflow_dropped() > 0,
        "slow admitted subscriber should have shed stale backlog"
    );

    // Revoke Bob from allowlist and drop his old session.
    access.set_policy(AccessPolicy::private([]));
    drop(bob_sub);

    // Any reconnect attempt by Bob must be refused with AdmissionRefused and 0 objects.
    let revoked_err =
        refusal_of(try_join(addr, identity, session_id, Some(signer(bob_key, bob_agent))).await)
            .await;
    assert!(
        is_admission_refused(&revoked_err),
        "revoked slow viewer must be refused on reconnect: {revoked_err:#}"
    );

    let _ = stop_tx.send(());
    let publication = send_task.await.unwrap();
    publication.finish(Duration::from_millis(50)).await;
}
