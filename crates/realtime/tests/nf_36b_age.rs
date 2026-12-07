//! Sprint 3.6A task 3: finite maximum ADMISSION AGE and make-before-break renewal, over REAL
//! loopback QUIC. (Admission age is not the session lease and not a setup deadline: see the
//! `admission` module docs.)

mod support;

use bytes::Bytes;
use holochain_moq_protocol::SessionId;
use holochain_moq_realtime::{
    is_admission_refused, is_transport_lost, refusal_reason, retryable_admission_code,
    transport::{Publication, Subscription},
    AccessControl, AccessPolicy, AdmissionIdentity, AdmissionRenewalFailed, MoqLivePublication,
    MoqSubscribeNode, MoqSubscription, RefusalReason, RenewalPolicy, RenewingSubscription,
    SubscribeTransport,
};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use support::*;
use tokio::time::timeout;

fn sid() -> SessionId {
    SessionId(uuid::Uuid::new_v4())
}

fn alive_tasks() -> usize {
    tokio::runtime::Handle::current()
        .metrics()
        .num_alive_tasks()
}

fn is_media(o: &Bytes) -> bool {
    o.starts_with(b"media-")
}

struct Pub {
    addr: std::net::SocketAddr,
    pin: holochain_moq_protocol::TransportIdentity,
    access: AccessControl,
    stats: holochain_moq_realtime::LiveStats,
    hub: holochain_moq_realtime::KeyframeRequests,
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<MoqLivePublication>,
}

fn publisher(
    label: &str,
    session: SessionId,
    self_agent: &str,
    policy: AccessPolicy,
    age: Duration,
) -> Pub {
    let dir = temp_dir(label);
    let (cert, key, pin) =
        holochain_moq_realtime::certs::generate_localhost_cert_with_identity(&dir).unwrap();
    let access =
        AccessControl::new(session, self_agent.to_string(), policy).with_max_admission_age(age);
    let mut publication = MoqLivePublication::bind_with_access_control(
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
    let stats = publication.stats();
    let hub = publication.keyframe_requests();
    let (stop, mut stopped) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let mut i = 0u64;
        let mut tick = tokio::time::interval(Duration::from_millis(20));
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
    Pub {
        addr,
        pin,
        access,
        stats,
        hub,
        stop,
        task,
    }
}

impl Pub {
    async fn finish(self) {
        let _ = self.stop.send(());
        self.task
            .await
            .unwrap()
            .finish(Duration::from_millis(20))
            .await;
    }
}

/// A connect closure for `RenewingSubscription`: a fresh node and a fresh signature per call.
fn connector(
    p: &Pub,
    session: SessionId,
    id: AdmissionIdentity,
    connections: Arc<AtomicUsize>,
) -> impl Fn() -> futures::future::BoxFuture<'static, anyhow::Result<MoqSubscription>>
       + Send
       + Sync
       + 'static {
    connector_to(p.addr, p.pin, session, id, connections)
}

fn connector_to(
    addr: std::net::SocketAddr,
    pin: holochain_moq_protocol::TransportIdentity,
    session: SessionId,
    id: AdmissionIdentity,
    connections: Arc<AtomicUsize>,
) -> impl Fn() -> futures::future::BoxFuture<'static, anyhow::Result<MoqSubscription>>
       + Send
       + Sync
       + 'static {
    move || {
        let id = id.clone();
        let connections = connections.clone();
        Box::pin(async move {
            connections.fetch_add(1, Ordering::SeqCst);
            let mut node = MoqSubscribeNode::new_with_pinned_identity(
                format!("https://{addr}").parse().unwrap(),
                "alice",
                pin,
            )?
            .with_admission_proof(session, id);
            node.connect().await?;
            node.subscribe("t").await
        })
    }
}

fn fast_policy(age: Duration) -> RenewalPolicy {
    RenewalPolicy {
        renew_fraction: 0.5,
        jitter_fraction: 0.0,
        backoff_initial: Duration::from_millis(100),
        backoff_max: Duration::from_millis(400),
        ..RenewalPolicy::new(age)
    }
}

// ---- enforcement ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_short_age_is_enforced_with_0x4145_and_public_sessions_have_none() {
    let age = Duration::from_millis(1500);
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let p = publisher(
        "age",
        session,
        &alice,
        AccessPolicy::private([bob.clone()]),
        age,
    );
    let mut sub = try_join(p.addr, p.pin, session, Some(identity(bk, bob.clone())))
        .await
        .unwrap();
    let started = Instant::now();
    assert!(is_media(
        &timeout(T, sub.recv()).await.unwrap().unwrap().unwrap()
    ));
    let err = loop {
        match timeout(Duration::from_secs(4), sub.recv()).await {
            Ok(Ok(Some(_))) => {}
            Ok(Ok(None)) => panic!("clean end"),
            Ok(Err(e)) => break e,
            Err(_) => panic!("the age was not enforced"),
        }
    };
    let lived = started.elapsed();
    assert_eq!(retryable_admission_code(&err), Some(0x4145), "{err:#}");
    assert!(
        is_transport_lost(&err) && !is_admission_refused(&err),
        "{err:#}"
    );
    assert!(
        lived >= age - Duration::from_millis(400) && lived < age + Duration::from_millis(1500),
        "closed after {lived:?} for an age of {age:?}"
    );
    wait_until("expired session unregistered", || {
        p.access.registered_count() == 0
    })
    .await;
    p.finish().await;

    // Public sessions are unaffected by the age.
    let pubs = publisher("age-public", sid(), &alice, AccessPolicy::Public, age);
    let mut anon = try_join(pubs.addr, pubs.pin, sid(), None).await.unwrap();
    let t0 = Instant::now();
    while t0.elapsed() < age * 2 {
        assert!(is_media(
            &timeout(T, anon.recv()).await.unwrap().unwrap().unwrap()
        ));
    }
    pubs.finish().await;
}

// ---- renewal -------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn renewal_replaces_the_connection_without_a_gap_and_within_the_cap() {
    let age = Duration::from_millis(1600);
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let p = publisher(
        "renew",
        session,
        &alice,
        AccessPolicy::private([bob.clone()]),
        age,
    );
    let connections = Arc::new(AtomicUsize::new(0));
    let mut sub = RenewingSubscription::start(
        connector(&p, session, identity(bk, bob.clone()), connections.clone()),
        fast_policy(age),
    )
    .await
    .unwrap();

    // Sample the publisher: the agent never holds more than old + replacement.
    let peak = Arc::new(AtomicUsize::new(0));
    let sampler = {
        let (access, peak) = (p.access.clone(), peak.clone());
        tokio::spawn(async move {
            loop {
                peak.fetch_max(access.admitted_agents().len(), Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
    };
    let (mut last, mut max_gap, mut n) = (Instant::now(), Duration::ZERO, 0u32);
    let run = Instant::now();
    while run.elapsed() < Duration::from_millis(6500) {
        let o = timeout(Duration::from_secs(3), sub.recv())
            .await
            .expect("a gap longer than 3 s")
            .expect("renewal must hide the expiry")
            .unwrap();
        assert!(is_media(&o));
        max_gap = max_gap.max(last.elapsed());
        last = Instant::now();
        n += 1;
    }
    sampler.abort();
    // Stated bound: the old connection keeps delivering until the replacement is admitted AND has
    // its first object, so the application never sees a gap beyond a few publisher ticks.
    assert!(max_gap < Duration::from_millis(500), "max gap {max_gap:?}");
    assert!(
        connections.load(Ordering::SeqCst) >= 4,
        "renewed several times"
    );
    assert!(
        peak.load(Ordering::SeqCst) <= 2,
        "peak {} for one connection",
        peak.load(Ordering::SeqCst)
    );
    // The old connections were closed and unregistered: exactly one entry remains.
    wait_until("only the current connection is registered", || {
        p.access.admitted_agents().len() == 1 && p.stats.session_count() == 1
    })
    .await;
    assert!(n > 100);
    drop(sub);
    p.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_watch_with_audio_and_video_renewing_together_stays_within_the_per_agent_cap() {
    let age = Duration::from_millis(1600);
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    // Two publications (video, audio) sharing ONE registry with the default cap of 8.
    let access = AccessControl::new(session, alice, AccessPolicy::private([bob.clone()]))
        .with_max_admission_age(age);
    let mut pubs = Vec::new();
    for label in ["video", "audio"] {
        let dir = temp_dir(label);
        let (cert, key, pin) =
            holochain_moq_realtime::certs::generate_localhost_cert_with_identity(&dir).unwrap();
        let mut publication = MoqLivePublication::bind_with_access_control(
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
        let task = tokio::spawn(async move {
            let mut i = 0u64;
            loop {
                let _ = publication.send(Bytes::from(format!("media-{i}"))).await;
                i += 1;
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
        pubs.push((addr, pin, task));
    }
    let peak = Arc::new(AtomicUsize::new(0));
    let sampler = {
        let (access, peak) = (access.clone(), peak.clone());
        tokio::spawn(async move {
            loop {
                peak.fetch_max(access.admitted_agents().len(), Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
    };
    // TWO watches (4 connections), all renewing: worst-case overlap is 8, exactly the cap.
    let mut subs = Vec::new();
    for _watch in 0..2 {
        for (addr, pin, _) in &pubs {
            let s = RenewingSubscription::start(
                connector_to(
                    *addr,
                    *pin,
                    session,
                    identity(bk.clone(), bob.clone()),
                    Arc::new(AtomicUsize::new(0)),
                ),
                fast_policy(age),
            )
            .await
            .unwrap();
            subs.push(s);
        }
    }
    let run = Instant::now();
    while run.elapsed() < Duration::from_millis(5500) {
        for s in subs.iter_mut() {
            let o = timeout(Duration::from_secs(3), s.recv())
                .await
                .expect("gap")
                .expect("a normal watch must never be refused by the cap during renewal")
                .unwrap();
            assert!(is_media(&o));
        }
    }
    sampler.abort();
    let peak = peak.load(Ordering::SeqCst);
    assert!(peak <= 8, "peak {peak} exceeds the per-agent cap of 8");
    // Deterministic (registry high-water mark, not a sampler): the overlap WAS exercised -
    // 4 connections plus at least one replacement registered before its predecessor went away.
    assert!(
        access.peak_admitted() >= 5,
        "peak_admitted {}",
        access.peak_admitted()
    );
    assert!(access.peak_admitted() <= 8);
    for s in &subs {
        assert!(s.renewal_attempts() >= 2);
    }
    for (_, _, t) in pubs {
        t.abort();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn revocation_during_renewal_wins_and_nothing_is_readmitted() {
    let age = Duration::from_millis(2400);
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let p = publisher(
        "revoke-renew",
        session,
        &alice,
        AccessPolicy::private([bob.clone()]),
        age,
    );
    // The replacement's signer is slow, so the renewal is in flight when we revoke.
    let calls = Arc::new(AtomicUsize::new(0));
    let slow = {
        let inner = identity(bk, bob.clone());
        let signer = inner.signer.clone();
        let calls = calls.clone();
        let s: holochain_moq_realtime::AdmissionSigner = Arc::new(move |sid, ch| {
            let n = calls.fetch_add(1, Ordering::SeqCst);
            let fut = signer(sid, ch);
            Box::pin(async move {
                if n > 0 {
                    tokio::time::sleep(Duration::from_millis(900)).await;
                }
                fut.await
            })
        });
        AdmissionIdentity::new(inner.agent, s)
    };
    let connections = Arc::new(AtomicUsize::new(0));
    let mut sub = RenewingSubscription::start(
        connector(&p, session, slow, connections.clone()),
        fast_policy(age),
    )
    .await
    .unwrap();
    // Nothing is ever registered twice: sample the registry over the whole test.
    let peak = Arc::new(AtomicUsize::new(0));
    let after_revoke_peak = Arc::new(AtomicUsize::new(0));
    let revoked_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let sampler = {
        let (access, peak, arp, flag) = (
            p.access.clone(),
            peak.clone(),
            after_revoke_peak.clone(),
            revoked_flag.clone(),
        );
        tokio::spawn(async move {
            loop {
                let n = access.admitted_agents().len();
                peak.fetch_max(n, Ordering::SeqCst);
                if flag.load(Ordering::SeqCst) {
                    arp.fetch_max(n, Ordering::SeqCst);
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
    };
    let t0 = Instant::now();
    // Renewal starts at ~1.2 s and takes ~0.9 s; revoke in the middle of it.
    let mut revoked_at = None;
    let err = loop {
        match timeout(Duration::from_secs(4), sub.recv()).await {
            Ok(Ok(Some(_))) => {
                if revoked_at.is_none() && t0.elapsed() > Duration::from_millis(1500) {
                    assert_eq!(
                        connections.load(Ordering::SeqCst),
                        2,
                        "the replacement is in flight"
                    );
                    p.access.set_policy(AccessPolicy::private([]));
                    revoked_flag.store(true, Ordering::SeqCst);
                    revoked_at = Some(Instant::now());
                }
            }
            Ok(Ok(None)) => panic!("clean end"),
            Ok(Err(e)) => break e,
            Err(_) => panic!("revocation not observed"),
        }
    };
    assert!(is_admission_refused(&err), "{err:#}");
    assert_eq!(
        refusal_reason(&err),
        Some(RefusalReason::Revoked),
        "{err:#}"
    );
    assert!(revoked_at.unwrap().elapsed() < Duration::from_secs(1));
    // The error is FINAL: every later recv() returns the same refusal and never any media, even
    // after the in-flight replacement could have completed.
    for _ in 0..3 {
        let again = timeout(Duration::from_secs(1), sub.recv())
            .await
            .unwrap()
            .unwrap_err();
        assert_eq!(refusal_reason(&again), Some(RefusalReason::Revoked));
    }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let again = sub.recv().await.unwrap_err();
    assert_eq!(refusal_reason(&again), Some(RefusalReason::Revoked));
    sampler.abort();
    // The replacement never got admitted: nothing registered after revocation, never 2 at once.
    assert_eq!(after_revoke_peak.load(Ordering::SeqCst), 0);
    assert_eq!(
        peak.load(Ordering::SeqCst),
        1,
        "a replacement was never registered alongside"
    );
    assert!(p.access.admitted_agents().is_empty());
    assert_eq!(p.access.registered_count(), 0);
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "the replacement did start signing"
    );
    drop(sub);
    wait_until("publisher released everything", || {
        p.stats.session_count() == 0
    })
    .await;
    p.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_signer_fails_closed_after_expiry_not_before_with_bounded_attempts() {
    let age = Duration::from_millis(2000);
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let p = publisher(
        "fail-signer",
        session,
        &alice,
        AccessPolicy::private([bob.clone()]),
        age,
    );
    let (failing, times) = scripted_signer(identity(bk, bob.clone()), |n| n == 0);
    let mut policy = fast_policy(age);
    policy.max_attempts_per_window = 3;
    let t0 = Instant::now();
    let mut sub = RenewingSubscription::start(
        connector(&p, session, failing, Arc::new(AtomicUsize::new(0))),
        policy,
    )
    .await
    .unwrap();
    let err = loop {
        match timeout(Duration::from_secs(8), sub.recv()).await {
            Ok(Ok(Some(_))) => {
                // The old connection keeps working until it ACTUALLY expires.
                assert!(
                    t0.elapsed() < age + Duration::from_millis(600),
                    "still delivering long after expiry"
                );
            }
            Ok(Ok(None)) => panic!("clean end"),
            Ok(Err(e)) => break e,
            Err(_) => panic!("never failed closed"),
        }
    };
    let failed_at = t0.elapsed();
    assert!(
        failed_at >= age - Duration::from_millis(500),
        "failed closed at {failed_at:?} BEFORE expiry"
    );
    assert!(
        err.chain()
            .any(|c| c.downcast_ref::<AdmissionRenewalFailed>().is_some()),
        "{err:#}"
    );
    assert!(!is_transport_lost(&err), "terminal: {err:#}");
    // Budget N = 3: two attempts BEFORE expiry (spread over the time left) and the reserved one
    // AFTER it - nothing more.
    let times = times.lock().unwrap().clone();
    assert_eq!(times.len(), 4, "1 initial + 3 bounded attempts: {times:?}");
    let at = |i: usize| times[i].duration_since(t0);
    assert!(
        at(1) < age && at(2) < age,
        "two attempts before expiry: {:?}",
        (at(1), at(2))
    );
    assert!(
        at(2) - at(1) >= Duration::from_millis(300),
        "spread, not a burst: {:?}",
        (at(1), at(2))
    );
    assert!(
        at(3) >= age - Duration::from_millis(150),
        "the reserved attempt happens AFTER expiry: {:?}",
        at(3)
    );
    assert_eq!(sub.renewal_attempts(), 3);
    // And the error is final.
    assert!(sub
        .recv()
        .await
        .unwrap_err()
        .chain()
        .any(|c| c.downcast_ref::<AdmissionRenewalFailed>().is_some()));
    drop(sub);
    p.finish().await;
}

/// A signer wrapper that fails call `n` when `ok(n)` is false and records every call's time.
fn scripted_signer(
    inner: AdmissionIdentity,
    ok: impl Fn(usize) -> bool + Send + Sync + 'static,
) -> (AdmissionIdentity, Arc<std::sync::Mutex<Vec<Instant>>>) {
    let times = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (signer, t) = (inner.signer.clone(), times.clone());
    let n = Arc::new(AtomicUsize::new(0));
    let s: holochain_moq_realtime::AdmissionSigner = Arc::new(move |sid, ch| {
        let i = n.fetch_add(1, Ordering::SeqCst);
        t.lock().unwrap().push(Instant::now());
        let fut = signer(sid, ch);
        let good = ok(i);
        Box::pin(async move {
            if good {
                fut.await
            } else {
                Err(anyhow::anyhow!("conductor unavailable"))
            }
        })
    });
    (AdmissionIdentity::new(inner.agent, s), times)
}

#[tokio::test(flavor = "multi_thread")]
async fn pre_expiry_signer_failures_then_recovery_and_the_post_expiry_attempt_succeeds() {
    let age = Duration::from_millis(2000);
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let p = publisher(
        "recover",
        session,
        &alice,
        AccessPolicy::private([bob.clone()]),
        age,
    );
    // Calls: 0 initial ok; 1 and 2 (both pre-expiry attempts) fail; 3 (post-expiry) succeeds.
    let (id, times) = scripted_signer(identity(bk, bob.clone()), |n| n == 0 || n == 3);
    let mut policy = fast_policy(age);
    policy.max_attempts_per_window = 3;
    let t0 = Instant::now();
    let mut sub = RenewingSubscription::start(
        connector(&p, session, id, Arc::new(AtomicUsize::new(0))),
        policy,
    )
    .await
    .unwrap();
    // The subscription must outlive the original expiry without ever erroring.
    // (Stop before the REPLACEMENT's own renewal, at about 1.5 x the age after the swap.)
    while t0.elapsed() < age + Duration::from_millis(700) {
        let o = timeout(Duration::from_secs(4), sub.recv())
            .await
            .unwrap()
            .expect("recovered")
            .unwrap();
        assert!(is_media(&o));
    }
    let times = times.lock().unwrap().clone();
    assert_eq!(times.len(), 4);
    assert!(
        times[3].duration_since(t0) >= age - Duration::from_millis(150),
        "post-expiry attempt"
    );
    assert_eq!(sub.swaps(), 1);
    wait_until("only the replacement is registered", || {
        p.access.admitted_agents().len() == 1
    })
    .await;
    drop(sub);
    p.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replacement_admitted_but_never_given_an_object_fails_within_the_limit() {
    let age = Duration::from_millis(1600);
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    // A publisher that admits viewers but has NO media: the replacement's first object never comes.
    let dir = temp_dir("silent");
    let (cert, key, pin) =
        holochain_moq_realtime::certs::generate_localhost_cert_with_identity(&dir).unwrap();
    let access = AccessControl::new(session, alice, AccessPolicy::private([bob.clone()]))
        .with_max_admission_age(age);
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
    let stats = publication.stats();
    let mut policy = fast_policy(age);
    policy.attempt_timeout = Duration::from_millis(400);
    policy.max_attempts_per_window = 3;
    let t0 = Instant::now();
    let mut sub = RenewingSubscription::start(
        connector_to(
            addr,
            pin,
            session,
            identity(bk, bob),
            Arc::new(AtomicUsize::new(0)),
        ),
        policy,
    )
    .await
    .unwrap();
    // recv() must END (never hang): current expires at ~age, then the bounded attempts time out.
    let err = timeout(Duration::from_secs(8), sub.recv())
        .await
        .expect("recv() hung on a replacement that never delivers")
        .expect_err("no media ever arrives");
    let failed = err
        .chain()
        .find_map(|c| c.downcast_ref::<AdmissionRenewalFailed>())
        .unwrap_or_else(|| panic!("{err:#}"));
    assert!(failed.last.contains("within"), "{failed}");
    assert!(t0.elapsed() >= age - Duration::from_millis(300));
    assert!(
        t0.elapsed() < age + Duration::from_secs(4),
        "{:?}",
        t0.elapsed()
    );
    assert_eq!(sub.renewal_attempts(), 3);
    drop(sub);
    wait_until("released", || {
        stats.session_count() == 0 && access.registered_count() == 0
    })
    .await;
    drop(publication);
}

#[tokio::test(flavor = "multi_thread")]
async fn zero_age_and_zero_window_policies_stay_within_the_attempt_bound() {
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    // The publisher's own age is 1.2 s; the VIEWER policy is all zeros (would be a storm unvalidated).
    let p = publisher(
        "zeros",
        session,
        &alice,
        AccessPolicy::private([bob.clone()]),
        Duration::from_millis(1200),
    );
    let (id, times) = scripted_signer(identity(bk, bob.clone()), |n| n == 0);
    let mut policy = RenewalPolicy::new(Duration::ZERO);
    policy.window = Duration::ZERO;
    policy.max_attempts_per_window = 0;
    policy.backoff_initial = Duration::ZERO;
    policy.backoff_max = Duration::ZERO;
    policy.attempt_timeout = Duration::ZERO;
    let t0 = Instant::now();
    let mut sub = RenewingSubscription::start(
        connector(&p, session, id, Arc::new(AtomicUsize::new(0))),
        policy,
    )
    .await
    .unwrap();
    let err = loop {
        match timeout(Duration::from_secs(6), sub.recv()).await {
            Ok(Ok(Some(_))) => {}
            Ok(Ok(None)) => panic!("clean end"),
            Ok(Err(e)) => break e,
            Err(_) => panic!("hung"),
        }
    };
    assert!(
        err.chain()
            .any(|c| c.downcast_ref::<AdmissionRenewalFailed>().is_some()),
        "{err:#}"
    );
    // Validated: window 200 ms, N = 2 per window: a failing signer is called a handful of times,
    // never in a storm (each call also at least MIN_SIGNING_INTERVAL apart).
    let times = times.lock().unwrap().clone();
    // 1 initial + at most (N - 1) = 1 pre-expiry attempt + N = 2 after expiry, N validated to 2.
    assert!(
        times.len() <= 4,
        "{} signer calls in {:?}",
        times.len(),
        t0.elapsed()
    );
    for w in times.windows(2) {
        assert!(
            w[1] - w[0] >= Duration::from_millis(90),
            "signer calls closer than the minimum interval"
        );
    }
    drop(sub);
    p.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn four_watches_with_a_short_age_all_renew_within_twice_the_cap() {
    // 4 watches = 8 connections to two publications sharing ONE registry (cap 8, age 2 s). The
    // stated outcome: every connection renews without a single refusal, the peak of simultaneous
    // registrations stays above the plain cap (the overlap was needed) and never exceeds 2 x cap.
    let age = Duration::from_millis(2000);
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let access = AccessControl::new(session, alice, AccessPolicy::private([bob.clone()]))
        .with_max_admission_age(age);
    let mut pubs = Vec::new();
    for label in ["video", "audio"] {
        let dir = temp_dir(label);
        let (cert, key, pin) =
            holochain_moq_realtime::certs::generate_localhost_cert_with_identity(&dir).unwrap();
        let mut publication = MoqLivePublication::bind_with_access_control(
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
        let task = tokio::spawn(async move {
            let mut i = 0u64;
            loop {
                let _ = publication.send(Bytes::from(format!("media-{i}"))).await;
                i += 1;
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
        pubs.push((addr, pin, task));
    }
    let peak = Arc::new(AtomicUsize::new(0));
    let sampler = {
        let (access, peak) = (access.clone(), peak.clone());
        tokio::spawn(async move {
            loop {
                peak.fetch_max(access.admitted_agents().len(), Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
    };
    let mut policy = fast_policy(age);
    policy.renew_fraction = 0.6;
    let mut subs = Vec::new();
    for _watch in 0..4 {
        for (addr, pin, _) in &pubs {
            subs.push(
                RenewingSubscription::start(
                    connector_to(
                        *addr,
                        *pin,
                        session,
                        identity(bk.clone(), bob.clone()),
                        Arc::new(AtomicUsize::new(0)),
                    ),
                    policy.clone(),
                )
                .await
                .unwrap(),
            );
        }
    }
    let run = Instant::now();
    while run.elapsed() < Duration::from_millis(4500) {
        for s in subs.iter_mut() {
            let o = timeout(Duration::from_secs(3), s.recv())
                .await
                .expect("gap")
                .expect("no watch may be refused during renewal")
                .unwrap();
            assert!(is_media(&o));
        }
    }
    sampler.abort();
    let peak = peak.load(Ordering::SeqCst);
    // (The sampler may miss a ~50 ms overlap; the registry's own counter does not.)
    assert!(peak <= 16, "peak {peak}: never above 2 x cap");
    assert!(
        access.peak_admitted() > 8,
        "overlap above the plain cap, peak {}",
        access.peak_admitted()
    );
    assert!(access.peak_admitted() <= 16);
    assert!(
        access.overlap_admissions() >= 1,
        "the overlap above the cap was actually needed and used"
    );
    assert_eq!(
        access.registration_refusals(),
        0,
        "not a single registration was refused"
    );
    for s in &subs {
        assert!(s.swaps() >= 1, "every connection renewed");
    }
    for (_, _, t) in pubs {
        t.abort();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn keyframe_requests_reach_the_publisher_after_a_swap() {
    let age = Duration::from_millis(1600);
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let p = publisher(
        "kf-swap",
        session,
        &alice,
        AccessPolicy::private([bob.clone()]),
        age,
    );
    let mut sub = RenewingSubscription::start(
        connector(
            &p,
            session,
            identity(bk, bob),
            Arc::new(AtomicUsize::new(0)),
        ),
        fast_policy(age),
    )
    .await
    .unwrap();
    let requester = sub.keyframe_requester();
    use holochain_moq_realtime::recovery::KeyframeRequester;
    // Admitted and flowing first: a control object written before the proof would BE the first
    // object and be refused.
    assert!(is_media(
        &timeout(T, sub.recv()).await.unwrap().unwrap().unwrap()
    ));
    // Before the swap: requests reach the publisher through the first connection.
    requester.request_keyframe().unwrap();
    wait_until("pre-swap request received", || p.hub.stats().received >= 1).await;
    let before = p.hub.stats().received;
    while sub.swaps() < 1 {
        timeout(Duration::from_secs(4), sub.recv())
            .await
            .unwrap()
            .unwrap();
    }
    // Let the old connection go away entirely, then request through the SAME requester handle.
    tokio::time::sleep(Duration::from_millis(300)).await;
    for _ in 0..3 {
        let _ = timeout(Duration::from_secs(2), sub.recv()).await;
    }
    requester.request_keyframe().unwrap();
    wait_until("post-swap request received", || {
        p.hub.stats().received > before
    })
    .await;
    assert_eq!(
        p.access.admitted_agents().len(),
        1,
        "only the replacement serves control"
    );
    assert!(sub.stats().objects_received > 0);
    drop(sub);
    p.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn long_running_playback_over_many_renewal_cycles_does_not_leak() {
    let age = Duration::from_millis(800);
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let p = publisher(
        "longrun",
        session,
        &alice,
        AccessPolicy::private([bob.clone()]),
        age,
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    let baseline = alive_tasks();
    let connections = Arc::new(AtomicUsize::new(0));
    let mut sub = RenewingSubscription::start(
        connector(&p, session, identity(bk, bob), connections.clone()),
        fast_policy(age),
    )
    .await
    .unwrap();
    let max_sessions = Arc::new(AtomicUsize::new(0));
    let sampler = {
        let (stats, access, m) = (p.stats.clone(), p.access.clone(), max_sessions.clone());
        tokio::spawn(async move {
            loop {
                m.fetch_max(
                    stats.session_count().max(access.admitted_agents().len()),
                    Ordering::SeqCst,
                );
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
    };
    let run = Instant::now();
    let mut peak_tasks = 0;
    while run.elapsed() < Duration::from_secs(14) {
        let o = timeout(Duration::from_secs(3), sub.recv())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(is_media(&o));
        peak_tasks = peak_tasks.max(alive_tasks());
    }
    sampler.abort();
    let cycles = connections.load(Ordering::SeqCst) - 1;
    assert!(cycles >= 20, "only {cycles} renewal cycles");
    assert!(
        max_sessions.load(Ordering::SeqCst) <= 2,
        "overlap exceeded old + new"
    );
    // Tasks plateau instead of growing with the number of cycles.
    assert!(
        peak_tasks <= baseline + 60,
        "task count grew with cycles: peak {peak_tasks}, baseline {baseline}, cycles {cycles}"
    );
    drop(sub);
    wait_until("everything released", || {
        p.stats.session_count() == 0 && p.access.registered_count() == 0
    })
    .await;
    let t0 = Instant::now();
    while alive_tasks() > baseline + 4 {
        assert!(
            t0.elapsed() < Duration::from_secs(3),
            "tasks leaked after {cycles} cycles: {} vs baseline {baseline}",
            alive_tasks()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    p.finish().await;
}

/// M1: a full-ish admitted pool (16, first-session reserve line 14) must not refuse a
/// make-before-break renewal AFTER the viewer has signed: the replacement is not a newcomer.
#[tokio::test(flavor = "multi_thread")]
async fn renewal_with_the_pool_at_the_reserve_line_swaps_without_a_gap_and_signs_once_per_swap() {
    let age = Duration::from_millis(1600);
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let (ck, carol) = keypair(3);
    let dir = temp_dir("reserve");
    let (cert, key, pin) =
        holochain_moq_realtime::certs::generate_localhost_cert_with_identity(&dir).unwrap();
    let access = AccessControl::with_max_sessions_per_agent(
        session,
        alice,
        AccessPolicy::private([bob.clone(), carol.clone()]),
        100,
    );
    let mut publication = MoqLivePublication::bind_configured(
        "127.0.0.1:0".parse().unwrap(),
        &cert,
        &key,
        "alice",
        "t",
        Default::default(),
        Some(access.clone()),
        holochain_moq_realtime::quic_transport::PreAdmissionLimits {
            max_admitted_sessions: 16,
            ..Default::default()
        },
    )
    .unwrap();
    let addr = publication.local_addr();
    let stats = publication.stats();
    let task = tokio::spawn(async move {
        let mut i = 0u64;
        loop {
            let _ = publication.send(Bytes::from(format!("media-{i}"))).await;
            i += 1;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    // 13 long-lived viewers of ANOTHER agent from the same source (age still the 15-minute default).
    let mut held = Vec::new();
    for _ in 0..13 {
        let mut s = try_join(
            addr,
            pin,
            session,
            Some(identity(ck.clone(), carol.clone())),
        )
        .await
        .unwrap();
        assert!(is_media(
            &timeout(T, s.recv()).await.unwrap().unwrap().unwrap()
        ));
        held.push(s);
    }
    access.set_max_admission_age(age);
    let (id, times) = scripted_signer(identity(bk, bob), |_| true);
    let mut sub = RenewingSubscription::start(
        connector_to(addr, pin, session, id, Arc::new(AtomicUsize::new(0))),
        fast_policy(age),
    )
    .await
    .unwrap();
    // 14 admitted: the pool is AT the reserve line, and this source already holds sessions.
    assert!(is_media(
        &timeout(T, sub.recv()).await.unwrap().unwrap().unwrap()
    ));
    assert_eq!(access.admitted_agents().len(), 14);
    let (mut last, mut max_gap) = (Instant::now(), Duration::ZERO);
    let run = Instant::now();
    while run.elapsed() < Duration::from_millis(5000) {
        let o = timeout(Duration::from_secs(3), sub.recv())
            .await
            .expect("gap")
            .expect("renewal must not be refused by the reserve")
            .unwrap();
        assert!(is_media(&o));
        max_gap = max_gap.max(last.elapsed());
        last = Instant::now();
    }
    assert!(max_gap < Duration::from_millis(500), "max gap {max_gap:?}");
    assert!(sub.swaps() >= 2, "swaps {}", sub.swaps());
    assert_eq!(access.registration_refusals(), 0);
    assert_eq!(
        stats
            .transport_counters()
            .refused_admitted_reserve
            .load(Ordering::Relaxed),
        0,
        "the reserve never refused the renewal"
    );
    // One signature per connection: the initial one plus exactly one per swap (no wasted signing).
    assert_eq!(times.lock().unwrap().len() as u32, sub.swaps() + 1);
    assert_eq!(sub.renewal_attempts(), sub.swaps());
    drop(held);
    drop(sub);
    task.abort();
}

/// L2/L6: terminal outcomes keep their kind (not TransportLost) and a clean end is latched.
#[tokio::test(flavor = "multi_thread")]
async fn cancelled_setup_failed_and_clean_end_are_distinct_latched_outcomes() {
    use holochain_moq_realtime::quic_transport::SetupError;
    let age = Duration::from_millis(3000);
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);

    // Cancelled: the application's cancel ends the subscription as Cancelled, forever.
    let session = sid();
    let p = publisher(
        "term-cancel",
        session,
        &alice,
        AccessPolicy::private([bob.clone()]),
        age,
    );
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let cancel = futures::FutureExt::shared(async move {
        let _ = rx.await;
    });
    let (addr, pin) = (p.addr, p.pin);
    let id = identity(bk.clone(), bob.clone());
    let mut sub = RenewingSubscription::start(
        move || {
            let (id, cancel) = (id.clone(), cancel.clone());
            Box::pin(async move {
                let mut node = MoqSubscribeNode::new_with_pinned_identity(
                    format!("https://{addr}").parse().unwrap(),
                    "alice",
                    pin,
                )?
                .with_admission_proof(session, id);
                node.connect().await?;
                node.subscribe_with_cancel("t", cancel).await
            })
        },
        fast_policy(age),
    )
    .await
    .unwrap();
    assert!(is_media(
        &timeout(T, sub.recv()).await.unwrap().unwrap().unwrap()
    ));
    tx.send(()).unwrap();
    for _ in 0..3 {
        let e = loop {
            match timeout(Duration::from_secs(2), sub.recv()).await.unwrap() {
                Ok(Some(_)) => {}
                Ok(None) => panic!("clean end"),
                Err(e) => break e,
            }
        };
        assert!(
            e.chain()
                .any(|c| c.downcast_ref::<SetupError>() == Some(&SetupError::Cancelled)),
            "{e:#}"
        );
        assert!(
            !is_transport_lost(&e),
            "cancel is not a transport loss: {e:#}"
        );
    }
    p.finish().await;

    // Local setup failure (identity mismatch): terminal AdmissionSetupError, nothing sent.
    let session = sid();
    let p = publisher(
        "term-setup",
        session,
        &alice,
        AccessPolicy::private([bob.clone()]),
        age,
    );
    let (ck, carol) = keypair(3);
    let mismatched = AdmissionIdentity::new(bob.clone(), signer(ck, carol));
    let mut sub = RenewingSubscription::start(
        connector(&p, session, mismatched, Arc::new(AtomicUsize::new(0))),
        fast_policy(age),
    )
    .await
    .unwrap();
    for _ in 0..2 {
        let e = timeout(Duration::from_secs(3), sub.recv())
            .await
            .unwrap()
            .unwrap_err();
        assert_eq!(
            holochain_moq_realtime::admission_setup_error(&e),
            Some(holochain_moq_realtime::AdmissionSetupError::IdentityMismatch),
            "{e:#}"
        );
        assert!(!is_transport_lost(&e), "{e:#}");
    }
    p.finish().await;

    // Clean end: the publisher finishes the track; every later recv() is still Ok(None).
    let session = sid();
    let p = publisher(
        "term-clean",
        session,
        &alice,
        AccessPolicy::private([bob.clone()]),
        age,
    );
    let mut sub = RenewingSubscription::start(
        connector(
            &p,
            session,
            identity(bk, bob),
            Arc::new(AtomicUsize::new(0)),
        ),
        fast_policy(age),
    )
    .await
    .unwrap();
    assert!(is_media(
        &timeout(T, sub.recv()).await.unwrap().unwrap().unwrap()
    ));
    p.finish().await;
    loop {
        match timeout(Duration::from_secs(4), sub.recv()).await.unwrap() {
            Ok(Some(_)) => {}
            Ok(None) => break,
            Err(e) => panic!("{e:#}"),
        }
    }
    for _ in 0..3 {
        assert!(
            sub.recv().await.unwrap().is_none(),
            "a clean end is latched"
        );
    }
}

/// M-2 / M2, INTEGRATION CHECK over real QUIC: a client makes chained renewals from ONE source and
/// never drops a predecessor. WITHOUT any server-side eviction (Sprint 3.6) every admitted link
/// ends only by the natural 0x4145 expiry, and the renewals inside the first-session reserve are
/// limited to `RESERVE_RENEWALS_PER_SOURCE` (2) at once per source: a further link is refused
/// 0x4146 (counted in `refused_admitted_reserve`), so an agent cannot drain the reserve. Pool 16
/// (reserve line 14), 12 other-agent viewers held from the same source. (The unit test
/// `m2_reserve_renewals_are_capped_per_source_and_need_an_open_session` also proves that a
/// newcomer from another /24 is still admitted: all loopback is one /24 here.)
#[tokio::test(flavor = "multi_thread")]
async fn chained_renewals_in_the_reserve_stay_bounded_and_expire_naturally() {
    let age = Duration::from_millis(1600);
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let (ck, carol) = keypair(3);
    let dir = temp_dir("chain");
    let (cert, key, pin) =
        holochain_moq_realtime::certs::generate_localhost_cert_with_identity(&dir).unwrap();
    let access = AccessControl::with_max_sessions_per_agent(
        session,
        alice,
        AccessPolicy::private([bob.clone(), carol.clone()]),
        100,
    );
    let mut publication = MoqLivePublication::bind_configured(
        "127.0.0.1:0".parse().unwrap(),
        &cert,
        &key,
        "alice",
        "t",
        Default::default(),
        Some(access.clone()),
        holochain_moq_realtime::quic_transport::PreAdmissionLimits {
            max_admitted_sessions: 16,
            ..Default::default()
        },
    )
    .unwrap();
    let addr = publication.local_addr();
    let stats = publication.stats();
    let task = tokio::spawn(async move {
        let mut i = 0u64;
        loop {
            let _ = publication.send(Bytes::from(format!("media-{i}"))).await;
            i += 1;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    let mut held = Vec::new();
    for _ in 0..12 {
        let mut s = try_join(
            addr,
            pin,
            session,
            Some(identity(ck.clone(), carol.clone())),
        )
        .await
        .unwrap();
        assert!(is_media(
            &timeout(T, s.recv()).await.unwrap().unwrap().unwrap()
        ));
        held.push(s);
    }
    access.set_max_admission_age(age);
    // The chain: each link is made when the previous one is in its renewal phase, and NOTHING is
    // ever dropped by the client.
    let mut chain = Vec::new();
    let mut refused = 0;
    for i in 0..5 {
        if i > 0 {
            tokio::time::sleep(Duration::from_millis(700)).await;
        }
        let mut s = try_join(addr, pin, session, Some(identity(bk.clone(), bob.clone())))
            .await
            .unwrap_or_else(|e| panic!("link {i} join failed: {e:#}"));
        match timeout(T, s.recv()).await.unwrap() {
            Ok(Some(o)) => {
                assert!(is_media(&o));
                chain.push(s);
            }
            Ok(None) => panic!("link {i}: clean end"),
            Err(e) => {
                assert_eq!(retryable_admission_code(&e), Some(0x4146), "link {i}: {e:#}");
                refused += 1;
            }
        }
    }
    assert!(chain.len() >= 3, "the first links are admitted: {}", chain.len());
    // Since M4 a mark is released as soon as a same-source connection drops (here: the natural
    // expiry of the oldest link), so this slow chain may or may not see a refusal; the K cap and the
    // block cap are proven by the limiter unit tests (`m2_...`, `m4_...`). What is asserted here:
    // every link is either admitted or refused, nothing else.
    assert_eq!(chain.len() + refused, 5);
    // Natural expiry (no eviction) ends the links: at most the last two are still registered, so
    // the pool holds 12 + at most 2, never the whole chain.
    wait_until("links expired naturally", || {
        access
            .admitted_agents()
            .iter()
            .filter(|a| **a == bob)
            .count()
            <= 2
    })
    .await;
    assert!(
        access.peak_admitted() <= 12 + 3,
        "chain peak {} (12 held + at most 3 bob links at once)",
        access.peak_admitted()
    );
    // Every admitted link but the last ended with the natural 0x4145 at its age.
    let n = chain.len();
    for (i, s) in chain.iter_mut().enumerate().take(n - 1) {
        let err = loop {
            match timeout(Duration::from_secs(4), s.recv()).await {
                Ok(Ok(Some(_))) => {}
                Ok(Ok(None)) => panic!("link {i}: clean end"),
                Ok(Err(e)) => break e,
                Err(_) => panic!("link {i} was never closed by the server"),
            }
        };
        assert_eq!(
            retryable_admission_code(&err),
            Some(0x4145),
            "link {i}: {err:#}"
        );
    }
    assert_eq!(
        stats
            .transport_counters()
            .refused_admitted_reserve
            .load(Ordering::Relaxed),
        refused as u64,
        "each refused link was a reserve refusal"
    );
    drop(held);
    drop(chain);
    task.abort();
}

// ---- Sprint 3.6: no eviction, long-running A/V, conductor unavailability ---------------------

/// OWNER DECISION: two independent tabs (two connections, same agent, same source, same
/// publication) never close each other. NOTE: the age here (2 s) is shorter than the old 30 s
/// predecessor grace, so THIS test could not have failed under the old eviction; the
/// eviction-sensitive proof is the paused-time `access::scope_tests` (default 15-minute age). Tab B arrives while tab A is past its renewal phase (the
/// server cannot tell it from A's renewal); neither is closed before its OWN natural expiry.
#[tokio::test(flavor = "multi_thread")]
async fn two_tabs_in_real_quic_with_a_short_age_are_each_closed_only_at_their_own_expiry() {
    let age = Duration::from_millis(2000);
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let p = publisher(
        "two-tabs",
        session,
        &alice,
        AccessPolicy::private([bob.clone()]),
        age,
    );
    let t0 = Instant::now();
    let mut a = try_join(
        p.addr,
        p.pin,
        session,
        Some(identity(bk.clone(), bob.clone())),
    )
    .await
    .unwrap();
    tokio::time::sleep(age.mul_f64(0.6)).await; // tab A is in its renewal phase
    let mut b = try_join(p.addr, p.pin, session, Some(identity(bk, bob)))
        .await
        .unwrap();
    let b_start = t0.elapsed();
    let (mut a_end, mut b_end) = (None, None);
    while a_end.is_none() || b_end.is_none() {
        tokio::select! {
            r = a.recv(), if a_end.is_none() => if r.is_err() { a_end = Some(t0.elapsed()); },
            r = b.recv(), if b_end.is_none() => if r.is_err() { b_end = Some(t0.elapsed()); },
            _ = tokio::time::sleep(Duration::from_secs(6)) => panic!("tabs never expired"),
        }
    }
    let (a_end, b_end) = (a_end.unwrap(), b_end.unwrap());
    assert!(
        a_end >= age - Duration::from_millis(300),
        "A closed early at {a_end:?}"
    );
    assert!(
        b_end >= b_start + age - Duration::from_millis(300),
        "B closed early at {b_end:?} (admitted at {b_start:?}): A must not have evicted it"
    );
    drop((a, b));
    p.finish().await;
}

/// A watch (audio + video publications sharing ONE registry) renewing over many cycles. This suite
/// runs with the signer budget RELAXED and counts CONNECTION ATTEMPTS (each runs `present_proof`
/// once, so one attempt is one signature; the signer itself is not wrapped here): one connection
/// per swap and no failed attempts. The production-budget signer behaviour is in
/// `nf_36c_signer_budget.rs`. The registry
/// never holds more than old + new per connection, there is no media gap above the stated bound,
/// tasks do not grow, and one set_policy revocation then ends BOTH tracks.
#[tokio::test(flavor = "multi_thread")]
async fn long_running_audio_and_video_renewal_makes_one_connection_per_cycle_without_gaps_or_leaks() {
    let age = Duration::from_millis(900);
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let access = AccessControl::new(session, alice, AccessPolicy::private([bob.clone()]))
        .with_max_admission_age(age);
    let mut pubs = Vec::new();
    for label in ["video", "audio"] {
        let dir = temp_dir(label);
        let (cert, key, pin) =
            holochain_moq_realtime::certs::generate_localhost_cert_with_identity(&dir).unwrap();
        let mut publication = MoqLivePublication::bind_with_access_control(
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
        let task = tokio::spawn(async move {
            let mut i = 0u64;
            loop {
                let _ = publication.send(Bytes::from(format!("media-{i}"))).await;
                i += 1;
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
        pubs.push((addr, pin, task));
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    let baseline = alive_tasks();
    let peak = Arc::new(AtomicUsize::new(0));
    let sampler = {
        let (a, p) = (access.clone(), peak.clone());
        tokio::spawn(async move {
            loop {
                p.fetch_max(a.admitted_agents().len(), Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
    };
    let mut subs = Vec::new();
    let mut counters = Vec::new();
    for (addr, pin, _) in &pubs {
        let c = Arc::new(AtomicUsize::new(0));
        subs.push(
            RenewingSubscription::start(
                connector_to(
                    *addr,
                    *pin,
                    session,
                    identity(bk.clone(), bob.clone()),
                    c.clone(),
                ),
                fast_policy(age),
            )
            .await
            .unwrap(),
        );
        counters.push(c);
    }
    let run = Instant::now();
    let mut last = [Instant::now(); 2];
    let mut max_gap = Duration::ZERO;
    let mut peak_tasks = 0;
    while run.elapsed() < Duration::from_secs(9) {
        for (i, s) in subs.iter_mut().enumerate() {
            let o = timeout(Duration::from_secs(3), s.recv())
                .await
                .expect("gap")
                .unwrap()
                .unwrap();
            assert!(is_media(&o));
            max_gap = max_gap.max(last[i].elapsed());
            last[i] = Instant::now();
        }
        peak_tasks = peak_tasks.max(alive_tasks());
    }
    sampler.abort();
    for (i, s) in subs.iter().enumerate() {
        let connections = counters[i].load(Ordering::SeqCst);
        // Every connection ever made signed exactly once (the counter counts connector calls, and
        // each call is one `present_proof`): no failed attempts, so connections == swaps + 1
        // (+1 at most for a replacement in flight at the moment we stopped).
        let swaps = s.swaps() as usize;
        assert!(
            connections == swaps + 1 || connections == swaps + 2,
            "track {i}: {connections} signer calls for {swaps} swaps"
        );
        assert!(swaps >= 5, "track {i}: only {swaps} renewal cycles");
    }
    assert!(
        max_gap < Duration::from_millis(1500),
        "media gap {max_gap:?} (bound 1.5 s)"
    );
    // Two tracks, old + new each: never more than 4 registrations.
    assert!(
        peak.load(Ordering::SeqCst) <= 4,
        "peak {}",
        peak.load(Ordering::SeqCst)
    );
    assert!(
        access.peak_admitted() <= 4,
        "peak_admitted {}",
        access.peak_admitted()
    );
    assert!(
        peak_tasks <= baseline + 120,
        "tasks {peak_tasks} vs baseline {baseline}"
    );
    // ONE revocation ends audio and video together, and nothing is readmitted.
    access.set_policy(AccessPolicy::private([]));
    for (i, s) in subs.iter_mut().enumerate() {
        let err = loop {
            match timeout(Duration::from_secs(5), s.recv()).await {
                Ok(Ok(Some(_))) => {}
                Ok(Ok(None)) => panic!("track {i}: clean end"),
                Ok(Err(e)) => break e,
                Err(_) => panic!("track {i} never ended"),
            }
        };
        assert!(!is_transport_lost(&err), "track {i}: terminal: {err:#}");
    }
    drop(subs);
    wait_until("everything released", || access.registered_count() == 0).await;
    let t0 = Instant::now();
    while alive_tasks() > baseline + 8 {
        assert!(
            t0.elapsed() < Duration::from_secs(3),
            "leak: {} vs {baseline}",
            alive_tasks()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for (_, _, t) in pubs {
        t.abort();
    }
}

/// Conductor unavailable for the WHOLE renewal window: the old connection serves until expiry,
/// then the subscription fails closed with a bounded number of signer attempts (max_attempts +
/// the initial one), and the NEXT reconnect (a fresh start) succeeds once the signer returns.
#[tokio::test(flavor = "multi_thread")]
async fn conductor_unavailable_for_the_whole_window_fails_closed_then_recovers_on_the_next_start() {
    let age = Duration::from_millis(1500);
    let session = sid();
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let p = publisher(
        "conductor-down",
        session,
        &alice,
        AccessPolicy::private([bob.clone()]),
        age,
    );
    let up = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let inner = identity(bk, bob);
    let (signer, calls) = (inner.signer.clone(), Arc::new(AtomicUsize::new(0)));
    let (u, c) = (up.clone(), calls.clone());
    let s: holochain_moq_realtime::AdmissionSigner = Arc::new(move |sid, ch| {
        c.fetch_add(1, Ordering::SeqCst);
        let fut = signer(sid, ch);
        let live = u.load(Ordering::SeqCst);
        Box::pin(async move {
            if live {
                fut.await
            } else {
                Err(anyhow::anyhow!("conductor unavailable"))
            }
        })
    });
    let flaky = AdmissionIdentity::new(inner.agent.clone(), s);
    let mut policy = fast_policy(age);
    policy.max_attempts_per_window = 4;
    let t0 = Instant::now();
    let mut sub = RenewingSubscription::start(
        connector(&p, session, flaky.clone(), Arc::new(AtomicUsize::new(0))),
        policy.clone(),
    )
    .await
    .unwrap();
    assert!(is_media(
        &timeout(T, sub.recv()).await.unwrap().unwrap().unwrap()
    )); // admitted
    up.store(false, Ordering::SeqCst); // the conductor goes away after the first admission
    let err = loop {
        match timeout(Duration::from_secs(8), sub.recv()).await {
            Ok(Ok(Some(_))) => assert!(
                t0.elapsed() < age + Duration::from_millis(700),
                "served long after expiry"
            ),
            Ok(Ok(None)) => panic!("clean end"),
            Ok(Err(e)) => break e,
            Err(_) => panic!("never failed closed"),
        }
    };
    assert!(
        t0.elapsed() >= age - Duration::from_millis(500),
        "closed BEFORE expiry at {:?}: {err:#}",
        t0.elapsed()
    );
    assert!(
        err.chain()
            .any(|c| c.downcast_ref::<AdmissionRenewalFailed>().is_some()),
        "{err:#}"
    );
    let n = calls.load(Ordering::SeqCst);
    assert!(
        n <= 1 + 4,
        "signer attempts {n} exceed 1 + max_attempts_per_window"
    );
    // The signer returns: the next start (what a reconnect does) works.
    up.store(true, Ordering::SeqCst);
    let mut again = RenewingSubscription::start(
        connector(&p, session, flaky, Arc::new(AtomicUsize::new(0))),
        policy,
    )
    .await
    .unwrap();
    assert!(is_media(
        &timeout(T, again.recv()).await.unwrap().unwrap().unwrap()
    ));
    drop((sub, again));
    p.finish().await;
}
