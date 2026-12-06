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
    assert!(peak >= 5, "renewal overlap was exercised (peak {peak})");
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
    let mut sub = RenewingSubscription::start(
        connector(&p, session, slow, Arc::new(AtomicUsize::new(0))),
        fast_policy(age),
    )
    .await
    .unwrap();
    let t0 = Instant::now();
    // Renewal starts at ~1.2 s and takes ~0.9 s; revoke in the middle of it.
    let mut revoked_at = None;
    let err = loop {
        match timeout(Duration::from_secs(4), sub.recv()).await {
            Ok(Ok(Some(_))) => {
                if revoked_at.is_none() && t0.elapsed() > Duration::from_millis(1500) {
                    p.access.set_policy(AccessPolicy::private([]));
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
    // The in-flight replacement is never admitted.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(p.access.admitted_agents().is_empty());
    assert_eq!(p.access.registered_count(), 0);
    drop(sub);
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
    let calls = Arc::new(AtomicUsize::new(0));
    let failing = {
        let inner = identity(bk, bob.clone());
        let signer = inner.signer.clone();
        let calls = calls.clone();
        let s: holochain_moq_realtime::AdmissionSigner = Arc::new(move |sid, ch| {
            let n = calls.fetch_add(1, Ordering::SeqCst);
            let fut = signer(sid, ch);
            Box::pin(async move {
                if n == 0 {
                    fut.await
                } else {
                    Err(anyhow::anyhow!("conductor unavailable"))
                }
            })
        });
        AdmissionIdentity::new(inner.agent, s)
    };
    let mut policy = fast_policy(age);
    policy.max_attempts_per_window = 3;
    let mut sub = RenewingSubscription::start(
        connector(&p, session, failing, Arc::new(AtomicUsize::new(0))),
        policy,
    )
    .await
    .unwrap();
    let t0 = Instant::now();
    let err = loop {
        match timeout(Duration::from_secs(6), sub.recv()).await {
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
        "failed closed at {failed_at:?}, BEFORE the {age:?} expiry"
    );
    assert!(
        err.chain()
            .any(|c| c.downcast_ref::<AdmissionRenewalFailed>().is_some()),
        "{err:#}"
    );
    assert!(!is_transport_lost(&err), "terminal, not retryable: {err:#}");
    // 1 initial signature + at most 3 bounded replacement attempts.
    let n = calls.load(Ordering::SeqCst);
    assert!(n >= 2 && n <= 4, "signer called {n} times");
    assert_eq!(sub.renewal_attempts() as usize, n - 1);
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
