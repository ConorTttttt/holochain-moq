//! Shared REAL-TRANSPORT helpers for the admission tests: real QUIC/TLS/MoQT on loopback with the
//! pinned stack, synthetic media only. Nothing here mocks the transport.
//!
//! Contains the test-only v1 encoder (used ONLY to prove that v1 is refused; no production code
//! path can produce or accept it), a raw "hostile" viewer that can write arbitrary control
//! objects, and an observing fake publisher.
#![allow(dead_code)]

use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use bytes::Bytes;
use ed25519_dalek::{Signer, SigningKey};
use holochain_moq_protocol::{
    signing_payload, AgentPubKeyB64, Challenge, SessionId, TransportIdentity,
};
use holochain_moq_realtime::{
    certs,
    quic_transport::{
        ClientEndpoint, PinnedConnection, PreAdmissionLimits, ServerEndpoint, SessionCloser,
    },
    recovery::{CONTROL_NAMESPACE, CONTROL_TRACK},
    AccessControl, AccessPolicy, AdmissionIdentity, AdmissionSigner, MoqLivePublication,
    MoqSubscribeNode, MoqSubscription,
};
use moq_transport::{
    coding::TrackNamespace,
    serve::{self, TrackReaderMode},
    session::{Publisher, Session, Subscriber},
};
use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::time::timeout;

pub const AGENT_PREFIX: [u8; 3] = [0x84, 0x20, 0x24];
pub const T: Duration = Duration::from_secs(20);

/// A real Ed25519 keypair and the `AgentPubKeyB64` Holochain would print for it, built by hand
/// from the documented wire format (there is no conductor here to mint one).
pub fn keypair(seed: u8) -> (SigningKey, AgentPubKeyB64) {
    // The regression suites make hundreds of connections per publisher: lift the production
    // signer budget (tests of the budget itself use `keypair_strict` and never call this).
    holochain_moq_realtime::admission::relax_signer_budget_for_tests();
    keypair_strict(seed)
}

/// Like [`keypair`] but leaves the production signer budget in force.
pub fn keypair_strict(seed: u8) -> (SigningKey, AgentPubKeyB64) {
    let signing = SigningKey::from_bytes(&[seed; 32]);
    let mut raw = Vec::with_capacity(39);
    raw.extend_from_slice(&AGENT_PREFIX);
    raw.extend_from_slice(signing.verifying_key().as_bytes());
    raw.extend_from_slice(&[0; 4]);
    (signing, format!("u{}", URL_SAFE_NO_PAD.encode(raw)))
}

/// A real signer, signing exactly the bytes `holochain_moq_protocol` documents.
pub fn signer(signing: SigningKey, agent: AgentPubKeyB64) -> AdmissionSigner {
    Arc::new(move |session_id: SessionId, challenge: Challenge| {
        let (signing, agent) = (signing.clone(), agent.clone());
        Box::pin(async move {
            let payload = signing_payload(session_id, &challenge, &signing.verifying_key());
            Ok((agent, signing.sign(&payload).to_bytes()))
        })
    })
}

/// The identity a viewer holding `signing` presents.
pub fn identity(signing: SigningKey, agent: AgentPubKeyB64) -> AdmissionIdentity {
    AdmissionIdentity::new(agent.clone(), signer(signing, agent))
}

/// A signer that counts how many times it was asked to sign.
pub fn counting_identity(
    signing: SigningKey,
    agent: AgentPubKeyB64,
) -> (AdmissionIdentity, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let inner = signer(signing, agent.clone());
    let c = calls.clone();
    let counting: AdmissionSigner = Arc::new(move |sid, ch| {
        c.fetch_add(1, Ordering::SeqCst);
        inner(sid, ch)
    });
    (AdmissionIdentity::new(agent, counting), calls)
}

/// TEST-ONLY v1 proof encoder (version 1, kind 2, 119 bytes): exists solely to prove v2
/// publishers refuse v1. There is no v1 encoder in the library.
pub fn encode_v1_proof(agent: &AgentPubKeyB64, signature: &[u8; 64]) -> Bytes {
    let mut b = vec![1u8, 2];
    b.extend_from_slice(agent.as_bytes());
    b.extend_from_slice(signature);
    assert_eq!(b.len(), 119);
    Bytes::from(b)
}

/// Build the 153-byte v2 proof object for `claimed_agent` as an attacker (or a test) would: the
/// binding uses `verifier_fp` and `exporter` as given (which may be WRONG on purpose), and the
/// signature is made by `signing_key` over the zome payload for `claimed_vk`. When `signing_key`
/// is not the claimed agent's key the proof is a forgery.
pub fn build_proof(
    claimed_agent: &AgentPubKeyB64,
    claimed_vk: &ed25519_dalek::VerifyingKey,
    signing_key: &SigningKey,
    session_id: SessionId,
    verifier_fp: &TransportIdentity,
    exporter: &holochain_moq_realtime::quic_transport::Exporter,
) -> Bytes {
    use holochain_moq_realtime::{binding_v2, encode_proof_v2, ProofSignature};
    let binding = binding_v2(
        0x01,
        0x01,
        verifier_fp,
        exporter,
        session_id,
        claimed_vk.as_bytes(),
    );
    let payload = signing_payload(session_id, binding.as_challenge(), claimed_vk);
    let sig = signing_key.sign(&payload).to_bytes();
    encode_proof_v2(claimed_agent, verifier_fp, &ProofSignature::new(sig))
        .unwrap()
        .into_bytes()
}

pub fn temp_dir(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "moq-adm2-{label}-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ))
}

/// Short, test-friendly limits (admission deadline `deadline`).
pub fn limits(deadline: Duration) -> PreAdmissionLimits {
    PreAdmissionLimits {
        admission_deadline: deadline,
        ..PreAdmissionLimits::default()
    }
}

pub struct Server {
    pub _dir: PathBuf,
    pub publication: MoqLivePublication,
    pub addr: SocketAddr,
    pub identity: TransportIdentity,
    pub access: AccessControl,
}

/// A private publication (only `self_agent` + `allowed`), with its admission deadline.
pub fn bind_private_with(
    label: &str,
    session_id: SessionId,
    self_agent: &AgentPubKeyB64,
    allowed: Vec<AgentPubKeyB64>,
    limits: PreAdmissionLimits,
) -> Server {
    bind_with_policy(
        label,
        session_id,
        self_agent,
        AccessPolicy::private(allowed),
        limits,
    )
}

pub fn bind_with_policy(
    label: &str,
    session_id: SessionId,
    self_agent: &AgentPubKeyB64,
    policy: AccessPolicy,
    limits: PreAdmissionLimits,
) -> Server {
    let dir = temp_dir(label);
    let (cert, key, identity) = certs::generate_localhost_cert_with_identity(&dir).unwrap();
    let access = AccessControl::new(session_id, self_agent.clone(), policy);
    let publication = MoqLivePublication::bind_configured(
        "127.0.0.1:0".parse().unwrap(),
        &cert,
        &key,
        "alice",
        "t",
        Default::default(),
        Some(access.clone()),
        limits,
    )
    .unwrap();
    let addr = publication.local_addr();
    Server {
        _dir: dir,
        publication,
        addr,
        identity,
        access,
    }
}

/// Connect and subscribe like a real viewer, with an optional identity.
pub async fn try_join(
    addr: SocketAddr,
    identity_pin: TransportIdentity,
    session_id: SessionId,
    identity: Option<AdmissionIdentity>,
) -> Result<MoqSubscription> {
    try_join_url(
        &format!("https://{addr}"),
        identity_pin,
        session_id,
        identity,
    )
    .await
}

pub async fn try_join_url(
    url: &str,
    pin: TransportIdentity,
    session_id: SessionId,
    identity: Option<AdmissionIdentity>,
) -> Result<MoqSubscription> {
    use holochain_moq_realtime::SubscribeTransport;
    let mut node = MoqSubscribeNode::new_with_pinned_identity(url.parse()?, "alice", pin)?;
    if let Some(id) = identity {
        node = node.with_admission_proof(session_id, id);
    }
    node.connect().await?;
    node.subscribe("t").await
}

/// What a viewer's `recv` yields for a join that ends without media.
pub async fn refusal_of(joined: Result<MoqSubscription>) -> anyhow::Error {
    use holochain_moq_realtime::Subscription;
    match joined {
        Err(e) => e,
        Ok(mut sub) => match timeout(Duration::from_secs(10), sub.recv()).await {
            Ok(Err(e)) => e,
            other => panic!("expected the join to end in an error, got {other:?}"),
        },
    }
}

/// Poll `cond` for up to 10 s.
pub async fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !cond() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

/// The application close (code, reason) a peer ended a session with, in both modes.
pub fn close_of(err: &web_transport::Error) -> Option<(u32, String)> {
    use web_transport::quinn::{SessionError, WebTransportError};
    match err {
        web_transport::Error::Session(SessionError::WebTransportError(
            WebTransportError::Closed(c, r),
        )) => Some((*c, r.clone())),
        web_transport::Error::Session(SessionError::ConnectionError(
            quinn::ConnectionError::ApplicationClosed(c),
        )) => Some((
            u32::try_from(c.error_code.into_inner()).ok()?,
            String::from_utf8_lossy(&c.reason).into_owned(),
        )),
        _ => None,
    }
}

// ------------------------------------------------------------------------------------------
// A raw (hostile) viewer
// ------------------------------------------------------------------------------------------

/// A pinned, real-transport viewer that is NOT the library's viewer: it can write any bytes as
/// control objects, announce (or not) its control namespace, and watch for the publisher's
/// namespace announcement.
pub struct RawViewer {
    pub pinned: PinnedConnection,
    pub pin: TransportIdentity,
    control: serve::SubgroupsWriter,
    _control_tracks: serve::TracksWriter,
    control_reader: Option<serve::TracksReader>,
    publisher: Option<Publisher>,
    pub subscriber: Subscriber,
    run: tokio::task::JoinHandle<()>,
    _announce: Option<tokio::task::JoinHandle<()>>,
}

impl RawViewer {
    /// Dial `url` pinned to `pin` and complete the MoQ session setup (CLIENT_SETUP sent).
    pub async fn connect(url: &str, pin: TransportIdentity) -> Result<Self> {
        let client = ClientEndpoint::new_pinned(pin)?;
        let pinned = client.connect(&url.parse()?).await?;
        Self::over(pinned, pin).await
    }

    pub async fn over(pinned: PinnedConnection, pin: TransportIdentity) -> Result<Self> {
        let (session, publisher, subscriber) =
            Session::connect(pinned.session().clone(), None, pinned.transport().moq()).await?;
        let run = tokio::spawn(async move {
            let _ = session.run().await;
        });
        let (mut tracks_writer, _req, tracks_reader) = serve::Tracks {
            namespace: TrackNamespace::from_utf8_path(CONTROL_NAMESPACE),
        }
        .produce();
        let control = tracks_writer
            .create(CONTROL_TRACK)
            .context("control track")?
            .subgroups()?;
        Ok(Self {
            pinned,
            pin,
            control,
            _control_tracks: tracks_writer,
            control_reader: Some(tracks_reader),
            publisher: Some(publisher),
            subscriber,
            run,
            _announce: None,
        })
    }

    /// Write one control object as its own group (group N+1).
    pub fn send_control(&mut self, bytes: Bytes) {
        self.control
            .append(0)
            .unwrap()
            .write(bytes)
            .expect("control write");
    }

    /// Announce the control namespace (what a recovery-capable viewer does).
    pub fn announce_control(&mut self) {
        let mut publisher = self.publisher.take().expect("already announced");
        let reader = self.control_reader.take().expect("already announced");
        self._announce = Some(tokio::spawn(async move {
            let _ = publisher.publish_namespace(reader).await;
            std::future::pending::<()>().await
        }));
    }

    /// Did the publisher announce its content namespace within `within`?
    pub async fn namespace_announced_within(&mut self, within: Duration) -> bool {
        matches!(
            timeout(within, self.subscriber.published_namespace()).await,
            Ok(Some(_))
        )
    }

    /// Wait for the publisher's content announcement, subscribe to `namespace`/`track` and read
    /// the first object. Never announces our control namespace unless `announce_control` ran.
    pub async fn first_media_object(
        &mut self,
        namespace: &str,
        track: &str,
        within: Duration,
    ) -> Result<Bytes> {
        timeout(within, async {
            let mut announced = self
                .subscriber
                .published_namespace()
                .await
                .context("no namespace announced")?;
            announced.ok()?;
            let (writer, reader) =
                serve::Track::new(TrackNamespace::from_utf8_path(namespace), track).produce();
            let mut sub = self.subscriber.clone();
            tokio::spawn(async move {
                let _held = announced;
                let _ = sub.subscribe(writer).await;
            });
            let TrackReaderMode::Subgroups(mut groups) = reader.mode().await? else {
                bail!("not subgroups");
            };
            let mut group = groups.next().await?.context("no group")?;
            group.read_next().await?.context("no object")
        })
        .await
        .map_err(|_| anyhow::anyhow!("timed out"))?
    }

    /// Subscribe to `namespace`/`track` (after the publisher announces it) and report the arrival
    /// time of every object, until the stream ends.
    pub async fn stream_media(
        &mut self,
        namespace: &str,
        track: &str,
    ) -> Result<tokio::sync::mpsc::UnboundedReceiver<std::time::Instant>> {
        let mut announced = timeout(T, self.subscriber.published_namespace())
            .await?
            .context("no namespace announced")?;
        announced.ok()?;
        let (writer, reader) =
            serve::Track::new(TrackNamespace::from_utf8_path(namespace), track).produce();
        let mut sub = self.subscriber.clone();
        tokio::spawn(async move {
            let _held = announced;
            let _ = sub.subscribe(writer).await;
        });
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            let Ok(TrackReaderMode::Subgroups(mut groups)) = reader.mode().await else {
                return;
            };
            while let Ok(Some(mut g)) = groups.next().await {
                while let Ok(Some(_)) = g.read_next().await {
                    if tx.send(std::time::Instant::now()).is_err() {
                        return;
                    }
                }
            }
        });
        Ok(rx)
    }

    /// The (code, reason) the publisher closed this connection with, if it did within `within`.
    pub async fn closed_within(&self, within: Duration) -> Option<(u32, String)> {
        let err = timeout(within, self.pinned.session().closed()).await.ok()?;
        close_of(&err)
    }

    pub fn closer(&self) -> SessionCloser {
        self.pinned.closer().clone()
    }
}

impl Drop for RawViewer {
    fn drop(&mut self) {
        self.run.abort();
    }
}

// ------------------------------------------------------------------------------------------
// An observing fake publisher (records the first control object; optionally closes)
// ------------------------------------------------------------------------------------------

pub struct Observer {
    pub addr: SocketAddr,
    pub identity: TransportIdentity,
    pub first_object: Option<tokio::sync::oneshot::Receiver<Option<Bytes>>>,
    _dir: PathBuf,
    task: tokio::task::JoinHandle<()>,
}

impl Observer {
    /// A fake publisher on the wrapper: accepts ONE connection, completes MoQ setup, waits up to
    /// `wait` for the viewer to announce its control namespace and send a first control object,
    /// reports it, and then (if `close` is set) closes the connection with that code/reason.
    pub fn spawn(wait: Duration, close: Option<(u32, &'static str)>) -> Self {
        let dir = temp_dir("observer");
        let (cert, key, identity) = certs::generate_localhost_cert_with_identity(&dir).unwrap();
        let mut server = ServerEndpoint::bind(
            "127.0.0.1:0".parse().unwrap(),
            &cert,
            &key,
            PreAdmissionLimits::default(),
        )
        .unwrap();
        let addr = server.local_addr();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let Some(acc) = server.accept().await else {
                return;
            };
            let closer = acc.closer.clone();
            let (session, _publisher, subscriber) =
                Session::accept(acc.session.clone(), None, acc.transport.moq())
                    .await
                    .unwrap();
            let run = tokio::spawn(async move {
                let _ = session.run().await;
            });
            let mut subscriber = subscriber.unwrap();
            // Say why nothing was read: the tests only see `None`.
            let got = match timeout(wait, read_first_control_object(&mut subscriber)).await {
                Ok(Ok(object)) => Some(object),
                Ok(Err(e)) => {
                    eprintln!("observer: no control object: {e:#}");
                    None
                }
                Err(_) => {
                    eprintln!("observer: no control object within {wait:?}");
                    None
                }
            };
            let _ = tx.send(got);
            if let Some((code, reason)) = close {
                closer.close(code, reason);
            }
            // Keep everything alive until the viewer goes away.
            let _ = timeout(Duration::from_secs(10), acc.session.closed()).await;
            run.abort();
            drop(server);
        });
        Self {
            addr,
            identity,
            first_object: Some(rx),
            _dir: dir,
            task,
        }
    }
}

impl Drop for Observer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Wait for the peer's control announcement, subscribe to its control track and read the first
/// object (the same dance the publisher performs).
pub async fn read_first_control_object(subscriber: &mut Subscriber) -> Result<Bytes> {
    let mut announced = subscriber
        .published_namespace()
        .await
        .context("no control announcement")?;
    announced.ok()?;
    for _ in 0..40 {
        let (writer, reader) = serve::Track::new(
            TrackNamespace::from_utf8_path(CONTROL_NAMESPACE),
            CONTROL_TRACK,
        )
        .produce();
        let Ok(_subscription) = subscriber.subscribe_open(writer).await else {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        let TrackReaderMode::Subgroups(mut groups) = reader.mode().await? else {
            bail!("not subgroups");
        };
        let mut group = groups.next().await?.context("no group")?;
        return group.read_next().await?.context("no object");
    }
    bail!("could not subscribe")
}

// ------------------------------------------------------------------------------------------
// A hostile publisher: accepts MANY connections and ends each one right after the proof
// ------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
pub enum HostileEnd {
    /// Close with this application code and fixed reason.
    Close(u32, &'static str),
    /// Drop every handle without any application close.
    Drop,
}

pub struct HostilePublisher {
    pub addr: SocketAddr,
    pub identity: TransportIdentity,
    pub proofs_seen: Arc<AtomicUsize>,
    _dir: PathBuf,
    task: tokio::task::JoinHandle<()>,
}

impl HostilePublisher {
    pub fn spawn(end: HostileEnd) -> Self {
        let dir = temp_dir("hostile");
        let (cert, key, identity) = certs::generate_localhost_cert_with_identity(&dir).unwrap();
        let mut server = ServerEndpoint::bind(
            "127.0.0.1:0".parse().unwrap(),
            &cert,
            &key,
            PreAdmissionLimits {
                max_per_source: 1000,
                max_preadmission_sessions: 1000,
                ..PreAdmissionLimits::default()
            },
        )
        .unwrap();
        let addr = server.local_addr();
        let proofs_seen = Arc::new(AtomicUsize::new(0));
        let seen = proofs_seen.clone();
        let task = tokio::spawn(async move {
            while let Some(acc) = server.accept().await {
                let seen = seen.clone();
                tokio::spawn(async move {
                    let closer = acc.closer.clone();
                    let Ok((session, _p, subscriber)) =
                        Session::accept(acc.session.clone(), None, acc.transport.moq()).await
                    else {
                        return;
                    };
                    let run = tokio::spawn(async move {
                        let _ = session.run().await;
                    });
                    let mut subscriber = subscriber.unwrap();
                    if timeout(
                        Duration::from_secs(3),
                        read_first_control_object(&mut subscriber),
                    )
                    .await
                    .is_ok()
                    {
                        seen.fetch_add(1, Ordering::SeqCst);
                    }
                    match end {
                        HostileEnd::Close(code, reason) => closer.close(code, reason),
                        HostileEnd::Drop => {
                            run.abort();
                            drop((closer, subscriber, acc));
                            return;
                        }
                    }
                    let _ = timeout(Duration::from_secs(1), acc.session.closed()).await;
                    run.abort();
                });
            }
        });
        Self {
            addr,
            identity,
            proofs_seen,
            _dir: dir,
            task,
        }
    }
}

impl Drop for HostilePublisher {
    fn drop(&mut self) {
        self.task.abort();
    }
}
