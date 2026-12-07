//! Redaction (R14), REAL-TRANSPORT: run admitted, refused, forged and forwarded-style attempts
//! with all `holochain_moq_realtime` logging captured at DEBUG, then assert that no secret-ish
//! value (signature, binding/challenge, proof bytes, full certificate fingerprint) appears in the
//! captured logs, in any error text, or in any `Debug` output. This file owns the process-wide
//! tracing subscriber, so it lives in its own test binary.

mod support;

use holochain_moq_protocol::{Challenge, SessionId};
use holochain_moq_realtime::{
    transport::{Publication, Subscription},
    AccessPolicy, AdmissionIdentity,
};
use std::{
    io::Write,
    sync::{Arc, Mutex},
    time::Duration,
};
use support::*;

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);
impl Write for Capture {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn redaction_debug_and_logs() {
    let cap = Capture::default();
    let writer = cap.clone();
    tracing_subscriber::fmt()
        .with_env_filter("holochain_moq_realtime=trace,moq_transport=debug")
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .init();

    let session = SessionId(uuid::Uuid::new_v4());
    let (_ak, alice) = keypair(1);
    let (bk, bob) = keypair(2);
    let (ck, carol) = keypair(3);
    let mut p = bind_private_with(
        "redact",
        session,
        &alice,
        vec![bob.clone()],
        limits(Duration::from_millis(1500)),
    );
    p.publication
        .send(bytes::Bytes::from_static(b"media-x"))
        .await
        .unwrap();
    let (addr, pin) = (p.addr, p.identity);

    // Secrets observed by the signer (binding/challenge and signature) for every attempt.
    let secrets: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
    let recording = |key: ed25519_dalek::SigningKey, agent: String| {
        let inner = signer(key, agent.clone());
        let secrets = secrets.clone();
        let s: holochain_moq_realtime::AdmissionSigner =
            Arc::new(move |sid: SessionId, ch: Challenge| {
                let secrets = secrets.clone();
                let fut = inner(sid, ch);
                Box::pin(async move {
                    let (a, sig) = fut.await?;
                    secrets.lock().unwrap().push(ch.to_vec());
                    secrets.lock().unwrap().push(sig.to_vec());
                    Ok((a, sig))
                })
            });
        AdmissionIdentity::new(agent, s)
    };

    // admitted, refused (not allowed), and a raw forged attempt.
    let mut ok = try_join(addr, pin, session, Some(recording(bk.clone(), bob.clone())))
        .await
        .unwrap();
    assert!(ok.recv().await.unwrap().is_some());
    let err = refusal_of(
        try_join(
            addr,
            pin,
            session,
            Some(recording(ck.clone(), carol.clone())),
        )
        .await,
    )
    .await;
    let mut texts = vec![format!("{err:#}"), format!("{err:?}")];

    let mut raw = RawViewer::connect(&format!("https://{addr}"), pin)
        .await
        .unwrap();
    let forged = build_proof(
        &bob,
        &bk.verifying_key(),
        &ck,
        session,
        &pin,
        raw.pinned.binding().exporter(),
    );
    secrets.lock().unwrap().push(forged.to_vec());
    raw.send_control(forged);
    raw.announce_control();
    let closed = raw.closed_within(Duration::from_secs(5)).await.unwrap();
    texts.push(format!("{closed:?}"));
    texts.push(format!(
        "{:?} {:?} {:?}",
        raw.pinned,
        raw.pinned.binding(),
        raw.pinned.verified_peer()
    ));
    p.access.set_policy(AccessPolicy::private([]));
    tokio::time::sleep(Duration::from_millis(300)).await;
    texts.push(format!(
        "{:?} {:?}",
        p.access,
        p.publication.access_control()
    ));

    // A peer that closes with an UNKNOWN code and arbitrary reason text: the text must not be
    // echoed into the viewer's error or any log.
    {
        let mut obs = Observer::spawn(Duration::from_secs(2), Some((0x1234, "peer-secret-text")));
        let url: url::Url = format!("https://{}", obs.addr).parse().unwrap();
        use holochain_moq_realtime::SubscribeTransport;
        let mut node = holochain_moq_realtime::MoqSubscribeNode::new_with_pinned_identity(
            url,
            "alice",
            obs.identity,
        )
        .unwrap()
        .with_admission_proof(session, recording(bk.clone(), bob.clone()));
        node.connect().await.unwrap();
        let e = refusal_of(node.subscribe("t").await).await;
        texts.push(format!("{e:#} {e:?}"));
        let _ = obs.first_object.take();
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let logs = String::from_utf8_lossy(&cap.0.lock().unwrap()).into_owned();
    assert!(
        logs.contains("possible_forwarding") || logs.len() > 100,
        "logging was not captured"
    );
    let mut all = vec![logs];
    all.extend(texts);
    let all = all.join("\n").to_lowercase();
    let secrets = secrets.lock().unwrap();
    assert!(
        secrets.len() >= 5,
        "signer recorded {} values",
        secrets.len()
    );
    for s in secrets.iter() {
        assert!(
            !all.contains(&hex(s)),
            "a {}-byte secret appeared in logs/errors/Debug",
            s.len()
        );
        // also its first 16 bytes (a prefix leak)
        assert!(
            !all.contains(&hex(&s[..16.min(s.len())])),
            "a secret PREFIX appeared"
        );
    }
    // Only the first 8 hex characters of a certificate fingerprint may be logged, never the full value.
    assert!(
        !all.contains(&pin.to_hex().to_lowercase()),
        "full certificate fingerprint logged"
    );
    assert!(!all.contains("exporter="), "an exporter field was logged");
    assert!(
        !all.contains("peer-secret-text"),
        "a peer close reason was echoed"
    );
    // Per-connection and identity lines are not info-level.
    assert!(
        !all.lines()
            .any(|l| l.contains("info") && l.contains("accepted quic connection")),
        "per-connection info log"
    );
}
