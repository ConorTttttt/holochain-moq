//! MoQ-backed implementation of the subscribe role, playing the *QUIC
//! client* side of the connection: it dials a publishing node directly (no
//! relay).

use crate::quic_transport::{ClientEndpoint, PinnedConnection, SetupError};
use crate::{
    admission::{
        admission_setup_error, present_proof_via, refusal_reason, retryable_admission,
        retryable_admission_code, signer_budget_wait, AdmissionIdentity, AdmissionRefused,
        AdmissionSetupError, ProofBytes, RefusalReason, RetryableAdmission, SignerBudgetExhausted,
        SigningRoute, ACCESS_POLICY_CHANGED_CODE, ADMISSION_EXPIRED_CODE, ADMISSION_REFUSED_CODE,
        PREADMISSION_OVERLOAD_CODE,
    },
    live::check_track_names,
    recovery::{
        encode_request, KeyframeRequester, RecoveryError, CONTROL_NAMESPACE, CONTROL_TRACK,
    },
    stats::{QuicPathStats, SubscriptionStats},
    transport::{SubscribeTransport, Subscription},
};
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use bytes::Bytes;
use futures::future::BoxFuture;
use holochain_moq_protocol::{
    AgentPubKeyB64, Challenge, SessionId as AppSessionId, TransportIdentity,
};
use moq_transport::{
    coding::TrackNamespace,
    message::RequestErrorCode,
    serve::{
        self, ServeError, StreamReader, SubgroupsReader, SubgroupsWriter, TrackReader,
        TrackReaderMode, TrackWriter, TracksReader, TracksWriter,
    },
    session::{Publisher, Session, Subscriber},
};
use std::sync::Arc;
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::Duration,
};
use tokio::{sync::Notify, task::JoinHandle, time::Instant};
use url::Url;

/// Proves possession of a Holochain agent key over a 32-byte challenge, for a specific session.
/// Given `(session_id, challenge)`, returns the claimed `AgentPubKeyB64` and its 64-byte Ed25519
/// signature (see `holochain_moq_protocol::admission` for the exact bytes to sign -
/// `signing_payload`/`ADMISSION_CONTEXT`). Under Admission v2 the "challenge" is the v2 binding
/// hash ([`crate::admission::binding_v2`]) computed by this crate, never a publisher- or
/// peer-chosen value. Async because signing may go through a remote conductor/keystore; this crate
/// never constructs one (no Holochain dependency here) - the application layer supplies it, paired
/// with the agent it signs as in an [`AdmissionIdentity`].
pub type AdmissionSigner = Arc<
    dyn Fn(AppSessionId, Challenge) -> BoxFuture<'static, Result<(AgentPubKeyB64, [u8; 64])>>
        + Send
        + Sync,
>;

/// A subscribing node: dials a publishing node's QUIC/MoQ endpoint directly.
pub struct MoqSubscribeNode {
    client: ClientEndpoint,
    url: Url,
    namespace: String,
    active: Option<(Session, Publisher, Subscriber)>,
    /// The pin this node dials with (`None` only for the test-only unpinned constructor).
    pin: Option<TransportIdentity>,
    /// The live pinned connection (kept for admission: the proof is bound to ITS exporter).
    pinned: Option<PinnedConnection>,
    admission: Option<(AppSessionId, AdmissionIdentity)>,
    signing_route: SigningRoute,
    setup_timeout: Duration,
    receive_limits: ReceiveLimits,
}

impl MoqSubscribeNode {
    /// TEST ONLY (compiled under `cfg(any(test, feature = "test-insecure"))`): `url` is the
    /// publisher's address, e.g. `https://127.0.0.1:4443`, and `trust_localhost_cert` must be `true`
    /// (blanket-trust of a self-signed certificate). Production code uses
    /// [`Self::new_with_pinned_identity`]; there is no unpinned production constructor.
    #[cfg(any(test, feature = "test-insecure"))]
    pub fn new(url: Url, namespace: &str, trust_localhost_cert: bool) -> Result<Self> {
        if !trust_localhost_cert {
            bail!("unpinned connections are test-only; use new_with_pinned_identity");
        }
        let client = ClientEndpoint::new_unpinned_for_tests().context("creating QUIC endpoint")?;
        Ok(Self::with_client(client, url, namespace, None))
    }

    /// Accept the connection only if the peer presents exactly the certificate fingerprint in
    /// `expected` - obtained out of band, e.g. from a Holochain `PeerEndpoint` record (see
    /// `holochain_moq_protocol::endpoint` and PROTOCOL.md "Phase 2: identity binding"). No
    /// `disable_verify`, no trust-on-first-use, and TLS resumption is disabled so the pin is
    /// checked on every connection.
    pub fn new_with_pinned_identity(
        url: Url,
        namespace: &str,
        expected: TransportIdentity,
    ) -> Result<Self> {
        let client = ClientEndpoint::new_pinned(expected).context("creating QUIC endpoint")?;
        Ok(Self::with_client(client, url, namespace, Some(expected)))
    }

    fn with_client(
        client: ClientEndpoint,
        url: Url,
        namespace: &str,
        pin: Option<TransportIdentity>,
    ) -> Self {
        Self {
            client,
            url,
            namespace: namespace.to_string(),
            active: None,
            pin,
            pinned: None,
            admission: None,
            signing_route: SigningRoute::default(),
            setup_timeout: crate::quic_transport::MOQ_SETUP_TIMEOUT,
            receive_limits: ReceiveLimits::default(),
        }
    }

    /// Configure this node to prove `session_id`'s admission (Admission v2) as
    /// `identity.agent`, signing through `identity.signer`, on the next
    /// [`connect`](SubscribeTransport::connect)/[`subscribe`](SubscribeTransport::subscribe). Call
    /// before `connect()`; the same identity is used again on a reconnect (a fresh
    /// `MoqSubscribeNode` per attempt, and a fresh signature per connection: a proof is bound to
    /// one connection and is never cached).
    ///
    /// The proof is built only for a connection pinned to the publisher's certificate; a node
    /// built with the test-only unpinned constructor fails with
    /// [`AdmissionSetupError::Unpinned`] and sends nothing. Not calling this is the pre-existing
    /// behaviour for a *public* session (no proof), and a *private* publisher never serves a viewer
    /// that does not present one (it closes the session at its admission deadline, `0x4146`).
    pub fn with_admission_proof(
        mut self,
        session_id: AppSessionId,
        identity: AdmissionIdentity,
    ) -> Self {
        self.admission = Some((session_id, identity));
        self
    }

    /// This node dials a relay only because the peer's advertised direct path failed. Its proofs
    /// may then use at most half of the session's signer budget (`SIGNER_FALLBACK_*`), so a hostile
    /// relay cannot leave the direct path without signatures. Accounting only: pinning, the proof
    /// and its verification are the same.
    pub fn as_relay_fallback(mut self) -> Self {
        self.signing_route = SigningRoute::Fallback;
        self
    }
}

impl MoqSubscribeNode {
    /// Ceiling on what one hostile publisher can make this viewer buffer (see [`ReceiveLimits`]).
    pub fn with_receive_limits(mut self, limits: ReceiveLimits) -> Self {
        self.receive_limits = limits;
        self
    }

    /// Bound the MoQ SETUP exchange (default `MOQ_SETUP_TIMEOUT`, 5 s). Transport + CONNECT are
    /// bounded separately by the client endpoint's connect timeout.
    pub fn with_setup_timeout(mut self, timeout: Duration) -> Self {
        self.setup_timeout = timeout;
        self
    }

    /// `connect`, abandoning every handshake phase as soon as `cancel` resolves. Failures carry a
    /// [`crate::quic_transport::SetupError`] (downcast the error chain): transport unavailable,
    /// auth rejected, admission timeout, local cancellation, or unsupported peer version.
    pub async fn connect_with_cancel(
        &mut self,
        cancel: impl std::future::Future<Output = ()>,
    ) -> Result<()> {
        let crate::quic_transport::MoqClientSession {
            pinned,
            session,
            publisher,
            subscriber,
        } = crate::quic_transport::establish_moq_client(
            &self.client,
            &self.url,
            self.setup_timeout,
            cancel,
        )
        .await
        .map_err(anyhow::Error::new)
        .context("connecting to the publisher failed")?;
        tracing::info!(url = %self.url, "MoQT session established");

        self.pinned = Some(pinned);
        self.active = Some((session, publisher, subscriber));
        Ok(())
    }
}

#[async_trait]
impl SubscribeTransport for MoqSubscribeNode {
    type Subscription = MoqSubscription;

    async fn connect(&mut self) -> Result<()> {
        self.connect_with_cancel(std::future::pending()).await
    }

    /// Starts the subscription and returns as soon as the session task is running. **`Ok` does not
    /// mean admitted**: for a private session the proof is built and the admission decision made
    /// afterwards, in the background, and a refusal (or an admission timeout) surfaces at the first
    /// `recv()`. Use [`MoqSubscribeNode::subscribe_with_cancel`] to be able to abort that phase.
    async fn subscribe(&mut self, track: &str) -> Result<MoqSubscription> {
        self.subscribe_with_cancel(track, std::future::pending())
            .await
    }

    async fn disconnect(mut self) -> Result<()> {
        self.active = None;
        Ok(())
    }
}

impl MoqSubscribeNode {
    /// [`subscribe`](SubscribeTransport::subscribe), with `cancel` observed through the whole
    /// admission phase: while the (possibly slow) signer runs and while waiting for the publisher
    /// to admit us. When `cancel` resolves first, the proof is dropped unsent, the connection is
    /// closed, and the subscription's first `recv()` returns a
    /// [`crate::quic_transport::SetupError::Cancelled`] (downcast the error chain). A cancelled
    /// signer can therefore never be admitted afterwards. `cancel` is observed in EVERY phase,
    /// public or private: namespace discovery, signing, the admission wait and media reception
    /// (`recv()` then returns `SetupError::Cancelled`, never a clean end or a transport loss).
    ///
    /// **`Ok` does not mean admitted**: a refusal or admission timeout shows at `recv()`.
    pub async fn subscribe_with_cancel(
        &mut self,
        track: &str,
        cancel: impl std::future::Future<Output = ()> + Send + 'static,
    ) -> Result<MoqSubscription> {
        let mut subscriptions = self.subscribe_tracks_with_cancel(&[track], cancel).await?;
        Ok(subscriptions.pop().expect("one for each track"))
    }

    /// [`subscribe_with_cancel`](Self::subscribe_with_cancel) for up to
    /// [`MAX_TRACKS`](crate::MAX_TRACKS) different tracks of the namespace over ONE connection.
    /// Returns one subscription for each name, in the same order; they can be read by different
    /// tasks.
    ///
    /// * Admission, `cancel`, refusal, expiry and a lost connection apply to the connection, so
    ///   they end every track with the same error.
    /// * The first track is the primary one: without it the whole subscription fails. Each other
    ///   track is optional. If the publisher does not have it, its `recv()` returns [`TrackAbsent`]
    ///   and the rest continues.
    /// * A track that ends, or whose subscription is dropped, leaves the others running. The
    ///   connection is closed when all have ended or been dropped.
    /// * [`ReceiveLimits`] count what all tracks buffer together, and exceeding them ends every
    ///   track.
    pub async fn subscribe_tracks_with_cancel(
        &mut self,
        tracks: &[&str],
        cancel: impl std::future::Future<Output = ()> + Send + 'static,
    ) -> Result<Vec<MoqSubscription>> {
        check_track_names(tracks)?;
        let (session, mut publisher, mut subscriber) = self
            .active
            .take()
            .context("subscribe() called before connect()")?;
        let admission = self.admission.clone();
        let presenting_proof = admission.is_some();
        let route = self.signing_route;
        let pinned = self.pinned.take();
        let pin = self.pin;
        // `cancel` is observed in EVERY phase (signing, admission wait, namespace discovery,
        // subscription setup and media reception, public or private) through one watch channel the
        // session task and its inner phases all listen to. The watcher task ends as soon as the
        // session task (the only receiver holder) is gone.
        let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
        tokio::spawn(async move {
            let fired = tokio::select! {
                _ = cancel => true,
                _ = cancel_tx.closed() => false,
            };
            if fired {
                cancel_tx.send_replace(true);
            }
        });
        let outer_closer = pinned.as_ref().map(|p| p.closer().clone());
        let limit_closer = outer_closer.clone();

        let track_namespace = TrackNamespace::from_utf8_path(&self.namespace);
        let expected_namespace = track_namespace.clone();
        let mut writers = Vec::with_capacity(tracks.len());
        let mut readers = Vec::with_capacity(tracks.len());
        let mut feeds = Vec::with_capacity(tracks.len());
        for track in tracks {
            let (writer, reader) = serve::Track::new(track_namespace.clone(), *track).produce();
            // The tracks share the byte budget of one subscription.
            let queue = Arc::new(ObjectQueue::with_budget(
                SUBSCRIPTION_QUEUE_CAPACITY,
                SUBSCRIPTION_QUEUE_MAX_BYTES / tracks.len(),
            ));
            let (end, end_rx) = tokio::sync::watch::channel(None);
            writers.push(writer);
            readers.push((reader, queue.clone(), end_rx));
            feeds.push(TrackFeed { queue, end });
        }

        // Independent tasks, not one `select!`: `session.run()` and
        // `subscriber.subscribe(track_writer)` can both legitimately
        // resolve (e.g. once the subscription handshake settles) well
        // before every object has been read out of `track_reader`. Racing
        // `forward_objects` against them in the same `select!` would cancel
        // it - and silently truncate the stream - the instant either of
        // the other two finished first.
        //
        // This task classifies how each track ended: `End::Clean` means the
        // publisher itself signalled the end of that track (MoQT PUBLISH_DONE /
        // TrackEnded, see `run_track`); anything else - the session dying, or the publisher
        // ending the subscription with an error - is a failure. `biased`
        // so a clean end always wins over the session closing right after it.
        let (control, control_reader) = ControlWriter::new()?;
        let control_for_task = control.clone();
        let session_task = tokio::spawn(async move {
            let feeds = &feeds;
            let res: Result<()> = async move {
            let mut outer_cancel = cancel_rx.clone();
            let mut cancel_rx = cancel_rx;
            // Stage 14F: if this node was told to prove a session's admission, do so
            // first - writing the proof into `control` before its namespace is ever
            // announced - and only then proceed to the pre-Stage-14F sequence
            // unchanged. The reverse control track's namespace must be announced
            // (`publisher.publish_namespace(control_reader)`) *concurrently* with
            // authentication, not after it: the publisher cannot read our proof (and
            // so cannot admit us, and so never announces its own content namespace)
            // until it sees this announcement - gating the announcement behind
            // waiting for the publisher's content-namespace announcement would
            // deadlock the two sides against each other. Racing this whole thing
            // against `session.run()` (rather than racing each phase separately) is
            // what lets `session` be used exactly once, and mirrors the publisher's
            // own per-session task (`crate::live`).
            let admission_and_subscribe = async {
                // Kept alive until after `subscribe` below returns (never dropped
                // early): dropping the `Announced` handle right after `.ok()`
                // appears to cancel the announcement it represents - the same class
                // of "dropping a stateful, gradually-unwinding handle corrupts
                // things" issue as the abandoned challenge-track design (see
                // `admission.rs`'s module docs) and `MoqLivePublication::finish`.
                let mut announced_keepalive = None;
                if let Some((session_id, identity)) = admission {
                    let pinned = pinned
                        .as_ref()
                        .context("presenting an admission proof requires a connected session")?;
                    // Build the proof FIRST (pin, own agent, binding, one signer call, identity
                    // and self-verification checks): on any failure nothing has been sent.
                    let built = tokio::select! {
                        biased;
                        _ = cancelled(&mut cancel_rx) => None,
                        r = present_proof_via(pinned, pin.as_ref(), session_id, &identity, route) => Some(r),
                    };
                    let Some(built) = built else {
                        // Cancelled while the signer was working: nothing was sent, and the
                        // connection is closed so the publisher can never admit it.
                        pinned.closer.close(0, "hm-setup/cancelled");
                        return Err(anyhow::Error::new(SetupError::Cancelled));
                    };
                    let proof = match built {
                        Ok(proof) => proof,
                        Err(err) => {
                            if admission_setup_error(&err).is_some()
                                || signer_budget_wait(&err).is_some()
                            {
                                // Local, terminal setup failure: do not hold the publisher's
                                // pre-admission slot until its deadline.
                                pinned.closer.close(0, "hm-admission/viewer-abort");
                            }
                            return Err(err.context("presenting the admission proof"));
                        }
                    };
                    write_proof(&control_for_task, proof)
                        .context("presenting the admission proof")?;
                    // Wait for the publisher's content-namespace announcement before
                    // subscribing to it, exactly as the publisher already waits for
                    // ours on the reverse track (`live.rs`'s
                    // `open_control`/`first_proof`) - a private session's
                    // `publish_namespace` for the main content is now gated on
                    // successful admission, so it can genuinely lag the session being
                    // accepted; a public session (no `admission`) never hits this path.
                    let waited = tokio::select! {
                        biased;
                        _ = cancelled(&mut cancel_rx) => None,
                        r = subscriber.published_namespace() => Some(r),
                    };
                    let Some(waited) = waited else {
                        pinned.closer.close(0, "hm-setup/cancelled");
                        return Err(anyhow::Error::new(SetupError::Cancelled));
                    };
                    let Some(mut announced) = waited else {
                        bail!("the publisher never announced its content namespace");
                    };
                    if announced.info.namespace != expected_namespace {
                        return Err(anyhow::Error::new(NamespaceNotOffered));
                    }
                    announced
                        .ok()
                        .context("the publisher's content namespace announcement failed")?;
                    announced_keepalive = Some(announced);
                }
                let result = if presenting_proof {
                    run_tracks(subscriber.clone(), writers, feeds).await
                } else {
                    // A public session has no proof to wait behind, so `subscribe` starts
                    // straight away - but the publisher's `PUBLISH_NAMESPACE` still has to be
                    // answered (`REQUEST_OK`), or its 30s pending-request timeout fires and it
                    // ends an otherwise healthy session (Stage 15.4.1: every public viewer was
                    // recycled at exactly 30s). Answer it alongside `subscribe`, on a clone
                    // sharing the same announcement queue, and hold the accepted handle until
                    // `subscribe` returns (dropping it would send `PUBLISH_NAMESPACE_CANCEL`).
                    // This never gates or delays `subscribe`, and only a genuinely unanswered
                    // announcement (this future never completing) still times out.
                    //
                    // It also ends the subscription at once when the publisher announces another
                    // namespace than the one asked for: `moq-transport` parks a SUBSCRIBE for an
                    // unknown namespace, so `subscribe` alone would wait 30s for no answer.
                    let mut ack_subscriber = subscriber.clone();
                    let expected_namespace = expected_namespace.clone();
                    let acknowledge = async move {
                        let announced = match ack_subscriber.published_namespace().await {
                            Some(announced) if announced.info.namespace != expected_namespace => {
                                return Err(anyhow::Error::new(NamespaceNotOffered));
                            }
                            Some(mut announced) => match announced.ok() {
                                Ok(()) => Some(announced),
                                Err(err) => {
                                    tracing::debug!(
                                        ?err,
                                        "content namespace acknowledgement failed"
                                    );
                                    None
                                }
                            },
                            None => None,
                        };
                        // Keep `announced` alive for as long as the subscription runs.
                        let _held = announced;
                        std::future::pending::<Result<()>>().await
                    };
                    tokio::select! {
                        res = run_tracks(subscriber.clone(), writers, feeds) => res,
                        res = acknowledge => res,
                    }
                };
                drop(announced_keepalive);
                result
            };
            let work = async {
                tokio::select! {
                    biased;
                    res = admission_and_subscribe => res,
                    // Serve the reverse control track. Its ending never ends the
                    // subscription: a publisher that does not use recovery is fine.
                    // Announcing it runs the whole time `admission_and_subscribe` does
                    // (see above) - not merely once that future gets around to it.
                    res = async {
                        if let Err(err) = publisher.publish_namespace(control_reader).await {
                            tracing::debug!(?err, "control namespace ended");
                        }
                        std::future::pending::<Result<()>>().await
                    } => res,
                }
            };
            let mut run = Box::pin(session.run());
            let mut work = Box::pin(work);
            let classify_run =
                |res: std::result::Result<(), moq_transport::session::SessionError>| match res {
                    // The publisher ended this session with an admission close code: `0x4144`
                    // is definitive and deliberately not a `TransportLost`; `0x4146`/`0x4147`
                    // are retryable (a `TransportLost` carrying a typed `RetryableAdmission`).
                    Err(err) => match classify_close(&err) {
                        Some(Close::Refused(reason)) => {
                            Err(anyhow::Error::new(AdmissionRefused { reason }))
                        }
                        Some(Close::Retryable(code, reason)) => {
                            Err(anyhow::Error::new(RetryableAdmission::new(code, &reason)))
                        }
                        // Never echo a peer-supplied close reason for a code we do not own.
                        None => match peer_close(&err) {
                            Some((code, _)) => Err(anyhow::anyhow!(
                                "session closed by the publisher (application code {code:#x})"
                            )),
                            None => Err(anyhow::Error::new(err).context("session error")),
                        },
                    },
                    Ok(()) => Err(anyhow::anyhow!(
                        "session closed before the publisher ended the track"
                    )),
                };
            tokio::select! {
                biased;
                // Cancel wins any race with admission completing or media flowing: the connection
                // is closed now, so a cancelled viewer is never (or no longer) registered.
                _ = cancelled(&mut outer_cancel) => {
                    if let Some(c) = &outer_closer {
                        c.close(0, "hm-setup/cancelled");
                    }
                    Err(anyhow::Error::new(SetupError::Cancelled))
                }
                res = &mut work => match res {
                    // While presenting a proof, the work can fail (the publisher never
                    // announced its content namespace) at the very moment the publisher's
                    // refusal close arrives. Give the session a moment to say why it
                    // ended, so a refusal is not misreported as a lost transport.
                    Err(e) if presenting_proof => {
                        match tokio::time::timeout(SESSION_REASON_WAIT, &mut run).await {
                            Ok(res) => match classify_run(res) {
                                Err(typed)
                                    if refusal_reason(&typed).is_some()
                                        || retryable_admission_code(&typed).is_some() =>
                                {
                                    Err(typed)
                                }
                                _ => Err(e),
                            },
                            Err(_) => Err(e),
                        }
                    }
                    other => other,
                },
                res = &mut run => classify_run(res),
            }
            }
            .await;
            // A FAILED session ends every track that has not ended yet, even one that never
            // produced an object (so `forward_objects` is still waiting for its mode): without
            // this `recv()` would wait forever on a silent publisher that expired or refused us.
            // A clean end is left to `forward_objects`, which delivers every remaining object
            // first.
            if let Err(err) = res {
                let end = End::from_error(&err);
                for feed in feeds {
                    feed.fail(end.clone());
                }
            }
        });
        let session_task = Arc::new(AbortOnDrop(session_task));
        let limits = self.receive_limits;
        let budget = Arc::new(Budget::default());
        let breach: Arc<Mutex<Option<&'static str>>> = Arc::new(Mutex::new(None));
        Ok(readers
            .into_iter()
            .map(|(track_reader, queue, end_rx)| {
                let forward = forward_objects(
                    track_reader,
                    queue.clone(),
                    limits,
                    budget.clone(),
                    limit_closer.clone(),
                    breach.clone(),
                );
                let close = CloseOnDrop(queue.clone());
                let forward_task = tokio::spawn(async move {
                    let _close = close;
                    if let Err(err) = forward.await {
                        tracing::warn!(?err, "forwarding objects from track ended with an error");
                    }
                });
                MoqSubscription {
                    queue,
                    control: control.clone(),
                    end: None,
                    end_rx,
                    breach: breach.clone(),
                    _session_task: session_task.clone(),
                    _forward_task: AbortOnDrop(forward_task),
                }
            })
            .collect())
    }
}

/// The session task's side of one subscribed track.
struct TrackFeed {
    queue: Arc<ObjectQueue>,
    end: tokio::sync::watch::Sender<Option<End>>,
}

impl TrackFeed {
    /// Record how the track ended. The first reason stays.
    fn ended(&self, end: End) {
        self.end.send_if_modified(|current| {
            let first = current.is_none();
            if first {
                *current = Some(end);
            }
            first
        });
    }

    /// The track failed: wake its reader even if no object ever came.
    fn fail(&self, end: End) {
        self.ended(end);
        self.queue.close();
    }
}

/// How long the session is given to say why it ended before a failure is reported without a reason.
const SESSION_REASON_WAIT: Duration = Duration::from_millis(500);

/// Subscribe to every track and wait until all have ended. An error is a failure of the session or
/// of the primary (first) track; the other tracks fail on their own.
async fn run_tracks(
    subscriber: Subscriber,
    writers: Vec<TrackWriter>,
    feeds: &[TrackFeed],
) -> Result<()> {
    let tracks = writers.into_iter().zip(feeds).enumerate();
    let running = futures::future::try_join_all(
        tracks.map(|(i, (writer, feed))| run_track(subscriber.clone(), writer, feed, i == 0)),
    );
    running.await?;
    Ok(())
}

async fn run_track(
    mut subscriber: Subscriber,
    writer: TrackWriter,
    feed: &TrackFeed,
    primary: bool,
) -> Result<()> {
    let mut accepted = false;
    let subscribe = async {
        let subscription = subscriber.subscribe_open(writer).await?;
        accepted = true;
        subscription.closed().await
    };
    let res = tokio::select! {
        res = subscribe => res,
        // The application dropped this track; leaving here unsubscribes from it.
        _ = feed.end.closed() => return Ok(()),
    };
    match res {
        Ok(()) => feed.ended(End::Clean),
        // Dropped at this very moment: not a failure of the connection.
        Err(_) if feed.end.is_closed() => {}
        Err(err) if primary => {
            return Err(anyhow::Error::new(err).context("subscription ended with an error"));
        }
        Err(ServeError::Closed(code))
            if !accepted && code == RequestErrorCode::DoesNotExist as u64 =>
        {
            feed.fail(End::Absent);
        }
        Err(err) => {
            // When the whole session is ending, it reports the reason for every track.
            tokio::time::sleep(SESSION_REASON_WAIT).await;
            feed.fail(End::Failed(format!("subscription ended with an error: {err}")));
        }
    }
    Ok(())
}

/// Resolves once the caller's cancel future has fired.
async fn cancelled(rx: &mut tokio::sync::watch::Receiver<bool>) {
    let _ = rx.wait_for(|v| *v).await;
}

/// Reads every ephemeral object delivered on `track_reader`, in whichever
/// delivery mode the publisher chose (stream / subgroups / datagram - see
/// ARCHITECTURE.md section 6), and forwards the payload bytes to `queue`.
async fn forward_objects(
    track_reader: TrackReader,
    queue: Arc<ObjectQueue>,
    limits: ReceiveLimits,
    budget: Arc<Budget>,
    closer: Option<crate::quic_transport::SessionCloser>,
    breach: Arc<Mutex<Option<&'static str>>>,
) -> Result<()> {
    let res = match track_reader
        .mode()
        .await
        .context("failed to get track mode")?
    {
        TrackReaderMode::Stream(stream) => forward_stream(stream, queue, limits, budget).await,
        TrackReaderMode::Subgroups(subgroups) => {
            forward_subgroups_with(subgroups, queue, limits, budget).await
        }
        TrackReaderMode::Datagrams(mut datagrams) => {
            while let Some(datagram) = datagrams.read().await? {
                queue.push(datagram.payload);
            }
            Ok(())
        }
    };
    if let Err(err) = &res {
        if let Some(l) = err.downcast_ref::<ReceiveLimitExceeded>() {
            // Latch FIRST: closing the session makes the session task fail, and `recv()` must
            // never be able to report that as a plain transport loss for a breach.
            *breach.lock().unwrap() = Some(l.what);
            // Close the connection: moq-transport keeps every chunk it has received for the
            // lifetime of the group, so the only way to release that memory is to end the session.
            if let Some(closer) = closer {
                closer.close(0, "hm-viewer/receive-limit");
            }
        }
    }
    res
}

/// Ceiling on what a publisher can make this viewer buffer.
///
/// moq-transport 0.16.2 retains every received chunk of an object, and every object of a
/// subgroup/group, until that subgroup is finished and dropped, regardless of how fast the
/// application reads. QUIC flow-control windows do NOT bound that retention: moq-transport reads
/// the stream continuously, which returns credit to the peer (windows only bound what quinn holds
/// that the application layer has not yet read). Byte and object counts are therefore the only
/// handle: when a limit is exceeded the subscription fails with [`ReceiveLimitExceeded`] (surfaced
/// from `recv()`, see below) and the connection is closed (`hm-viewer/receive-limit`). The
/// overshoot before the check is whatever arrived since the last chunk was read (at most the
/// client receive windows, 2 MiB per stream / 8 MiB per connection). Engineering defaults, not
/// benchmarked.
///
/// Scope. Subgroup tracks (what `MoqLivePublication` produces) are read by one task PER subgroup
/// and accounted across ALL subgroups of the subscription (`max_subscription_*`), so a stalled
/// subgroup cannot hide a flood on the next ones. Tracks subscribed together
/// ([`MoqSubscribeNode::subscribe_tracks_with_cancel`]) share the byte and object counts; only
/// `max_subscription_subgroups` applies to each. A stream-mode track delivers its groups in
/// order on one QUIC stream, so only the current group can grow (per-group limits apply).
/// Datagram tracks are not accounted (a datagram is at most one QUIC packet).
///
/// `MoqPublishNode`-style publishers that put EVERY object of a long stream into one never-ending
/// subgroup, and direct users of the codec crates, need [`ReceiveLimits::unlimited`] or higher
/// limits: the defaults cut such a stream at `max_group_objects`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReceiveLimits {
    /// Largest single object, checked against the declared size first and then against the bytes
    /// actually received.
    pub max_object_bytes: usize,
    /// Most bytes received in one subgroup / stream group (all its objects).
    pub max_group_bytes: usize,
    /// Most objects in one subgroup / stream group. Needed in addition to the byte limit:
    /// MEASURED (nf_r2_viewer_memory): moq-transport spends about 2.2 KiB per retained 128-byte
    /// object (heap +105 MiB for 49 259 objects), so many tiny objects cost far more memory than
    /// their bytes suggest.
    pub max_group_objects: usize,
    /// Most bytes buffered across ALL subgroups of one subscription (read but not yet handed to
    /// the application queue).
    pub max_subscription_bytes: usize,
    /// Most objects buffered across ALL subgroups of one subscription.
    pub max_subscription_objects: usize,
    /// Most subgroup feeds open or not yet fully delivered at once (a feed is a task, a channel
    /// and a retained subgroup reader; EMPTY subgroups cost nothing against the byte/object
    /// budget, so they need their own bound).
    pub max_subscription_subgroups: usize,
    /// What happens at `max_subscription_subgroups` (live semantics, no permanent failure for a
    /// merely lossy stream): when a NEW subgroup arrives while the cap is full, the OLDEST feed
    /// (the stalled front) is dropped and counted as a loss, and the new one is admitted - memory
    /// stays bounded because at most `max_subscription_subgroups` feeds ever exist. The
    /// subscription fails with `ReceiveLimitExceeded` ("subscription subgroups") only when the
    /// cap has been full AND no object has reached the application for this long, counted from
    /// the LATER of the moment the cap was first found full since the last delivery (cleared only
    /// by an actual delivery, never by the feed count dipping) and the last delivery (an idle
    /// period before a burst is not a stall): a hostile pattern of endless new unfinished subgroups with
    /// no progress.
    pub subgroup_stall_timeout: Duration,
}

impl Default for ReceiveLimits {
    fn default() -> Self {
        Self {
            max_object_bytes: 16 * 1024 * 1024,
            max_group_bytes: 64 * 1024 * 1024,
            max_group_objects: 20_000,
            // Equal to the per-group ceilings (L-4): one subscription may buffer about as much as
            // one group may. Worst case MEASURED earlier: about 2.4 x the payload for big objects
            // (64 MiB -> about 150 MiB) and about 2.2 KiB per small object (20 000 -> about
            // 44 MiB). Not re-measured for the concurrent reader; engineering default.
            max_subscription_bytes: 64 * 1024 * 1024,
            max_subscription_objects: 20_000,
            max_subscription_subgroups: 64,
            subgroup_stall_timeout: Duration::from_secs(10),
        }
    }
}

impl ReceiveLimits {
    /// No ceiling (the pre-3.6A behaviour). Only for trusted publishers.
    pub const fn unlimited() -> Self {
        Self {
            max_object_bytes: usize::MAX,
            max_group_bytes: usize::MAX,
            max_group_objects: usize::MAX,
            max_subscription_bytes: usize::MAX,
            max_subscription_objects: usize::MAX,
            max_subscription_subgroups: usize::MAX,
            subgroup_stall_timeout: Duration::MAX,
        }
    }
}

/// A publisher exceeded the viewer's [`ReceiveLimits`].
#[derive(Debug, thiserror::Error)]
#[error("publisher exceeded the viewer receive limit ({what})")]
pub struct ReceiveLimitExceeded {
    pub what: &'static str,
}

async fn forward_stream(
    mut stream_reader: StreamReader,
    queue: Arc<ObjectQueue>,
    limits: ReceiveLimits,
    budget: Arc<Budget>,
) -> Result<()> {
    while let Some(mut group) = stream_reader.next().await? {
        // `moq-transport` keeps the whole group until it ends, so it counts until then.
        let acct = FeedAcct::new(budget.clone());
        let mut group_bytes = 0usize;
        let mut group_objects = 0usize;
        while let Some(mut object) = group.next().await? {
            group_objects += 1;
            if group_objects > limits.max_group_objects {
                return Err(ReceiveLimitExceeded {
                    what: "group objects",
                }
                .into());
            }
            if object.info.size > limits.max_object_bytes {
                return Err(ReceiveLimitExceeded {
                    what: "declared object size",
                }
                .into());
            }
            acct.add(0, 1, &limits)?;
            let mut buf = Vec::new();
            while let Some(chunk) = object.read().await? {
                group_bytes = group_bytes.saturating_add(chunk.len());
                if buf.len().saturating_add(chunk.len()) > limits.max_object_bytes {
                    return Err(ReceiveLimitExceeded {
                        what: "object bytes",
                    }
                    .into());
                }
                if group_bytes > limits.max_group_bytes {
                    return Err(ReceiveLimitExceeded {
                        what: "group bytes",
                    }
                    .into());
                }
                acct.add(chunk.len(), 0, &limits)?;
                buf.extend_from_slice(&chunk);
            }
            queue.push(Bytes::from(buf));
        }
    }
    Ok(())
}

/// Bytes/objects buffered across all subgroups of one subscription, or of all tracks subscribed
/// together.
#[derive(Default)]
struct Budget {
    bytes: std::sync::atomic::AtomicUsize,
    objects: std::sync::atomic::AtomicUsize,
    /// Highest number of feeds that were open at once (diagnostics and tests).
    peak_feeds: std::sync::atomic::AtomicUsize,
    /// Stalled front feeds dropped as a loss when the subgroup cap was full.
    dropped_feeds: std::sync::atomic::AtomicUsize,
}

/// Subtract without ever wrapping; returns what was actually removed.
fn sat_sub(a: &std::sync::atomic::AtomicUsize, n: usize) -> usize {
    let mut cur = a.load(Ordering::SeqCst);
    loop {
        let removed = cur.min(n);
        match a.compare_exchange_weak(cur, cur - removed, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return removed,
            Err(actual) => cur = actual,
        }
    }
}

/// Add without ever wrapping; returns the new value.
fn sat_add(a: &std::sync::atomic::AtomicUsize, n: usize) -> usize {
    let mut cur = a.load(Ordering::SeqCst);
    loop {
        let new = cur.saturating_add(n);
        match a.compare_exchange_weak(cur, new, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return new,
            Err(actual) => cur = actual,
        }
    }
}

impl Budget {
    fn add(
        &self,
        bytes: usize,
        objects: usize,
        limits: &ReceiveLimits,
    ) -> Result<(), ReceiveLimitExceeded> {
        let b = sat_add(&self.bytes, bytes);
        let o = sat_add(&self.objects, objects);
        if b > limits.max_subscription_bytes {
            return Err(ReceiveLimitExceeded {
                what: "subscription bytes",
            });
        }
        if o > limits.max_subscription_objects {
            return Err(ReceiveLimitExceeded {
                what: "subscription objects",
            });
        }
        Ok(())
    }

    fn release(&self, bytes: usize, objects: usize) {
        let (b, o) = (sat_sub(&self.bytes, bytes), sat_sub(&self.objects, objects));
        // A clamp means somebody released more than was added: visible in tests.
        debug_assert!(b == bytes && o == objects, "budget over-release");
    }
}

/// What ONE feed currently holds against the [`Budget`]. It is the SINGLE owner of that
/// accounting: every add goes through it (budget first, then its own counters, so it never claims
/// more than the budget holds), forwarding releases through it, and `Drop` (when the last `Arc`,
/// held by the feed AND its reader task, goes away) releases whatever is still held. A feed that
/// is dropped while chunks are still arriving therefore cannot leak or underflow the budget.
struct FeedAcct {
    budget: Arc<Budget>,
    bytes: std::sync::atomic::AtomicUsize,
    objects: std::sync::atomic::AtomicUsize,
}

impl FeedAcct {
    fn new(budget: Arc<Budget>) -> Self {
        Self {
            budget,
            bytes: Default::default(),
            objects: Default::default(),
        }
    }

    fn add(
        &self,
        bytes: usize,
        objects: usize,
        limits: &ReceiveLimits,
    ) -> Result<(), ReceiveLimitExceeded> {
        let r = self.budget.add(bytes, objects, limits);
        sat_add(&self.bytes, bytes);
        sat_add(&self.objects, objects);
        r
    }

    fn release(&self, bytes: usize, objects: usize) {
        let b = sat_sub(&self.bytes, bytes);
        let o = sat_sub(&self.objects, objects);
        debug_assert!(b == bytes && o == objects, "feed over-release");
        self.budget.release(b, o);
    }
}

impl Drop for FeedAcct {
    fn drop(&mut self) {
        let b = self.bytes.swap(0, Ordering::SeqCst);
        let o = self.objects.swap(0, Ordering::SeqCst);
        self.budget.release(b, o);
    }
}

/// Aborts its task when dropped (a finished/abandoned subgroup reader must not linger).
struct AbortOnDrop(JoinHandle<()>);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct SubgroupFeed {
    acct: Arc<FeedAcct>,
    rx: tokio::sync::mpsc::UnboundedReceiver<Result<Bytes>>,
    _task: AbortOnDrop,
}

/// Reads ONE subgroup to the end (concurrently with its siblings), enforcing the per-object,
/// per-group and per-subscription ceilings. Ceiling breaches go out of band on `breach` so they
/// are reported at once even while an earlier subgroup is stalled; stream errors are in order.
async fn read_subgroup(
    mut subgroup: moq_transport::serve::SubgroupReader,
    tx: tokio::sync::mpsc::UnboundedSender<Result<Bytes>>,
    breach: tokio::sync::mpsc::UnboundedSender<ReceiveLimitExceeded>,
    limits: ReceiveLimits,
    acct: Arc<FeedAcct>,
) {
    let (mut group_bytes, mut group_objects) = (0usize, 0usize);
    loop {
        let mut object = match subgroup.next().await {
            Ok(Some(o)) => o,
            Ok(None) => return,
            Err(e) => {
                let _ = tx.send(Err(e.into()));
                return;
            }
        };
        group_objects += 1;
        let fail = |what| {
            let _ = breach.send(ReceiveLimitExceeded { what });
        };
        if group_objects > limits.max_group_objects {
            return fail("group objects");
        }
        if object.info.size > limits.max_object_bytes {
            return fail("declared object size");
        }
        if let Err(e) = acct.add(0, 1, &limits) {
            return fail(e.what);
        }
        let mut buf = Vec::new();
        loop {
            match object.read().await {
                Ok(Some(chunk)) => {
                    group_bytes = group_bytes.saturating_add(chunk.len());
                    if buf.len().saturating_add(chunk.len()) > limits.max_object_bytes {
                        return fail("object bytes");
                    }
                    if group_bytes > limits.max_group_bytes {
                        return fail("group bytes");
                    }
                    if let Err(e) = acct.add(chunk.len(), 0, &limits) {
                        return fail(e.what);
                    }
                    buf.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                Err(e) => {
                    let _ = tx.send(Err(e.into()));
                    return;
                }
            }
        }
        if tx.send(Ok(Bytes::from(buf))).is_err() {
            return;
        }
    }
}

#[cfg(test)]
async fn forward_subgroups(
    subgroups_reader: SubgroupsReader,
    queue: Arc<ObjectQueue>,
    limits: ReceiveLimits,
) -> Result<()> {
    forward_subgroups_with(subgroups_reader, queue, limits, Arc::new(Budget::default())).await
}

async fn forward_subgroups_with(
    mut subgroups_reader: SubgroupsReader,
    queue: Arc<ObjectQueue>,
    limits: ReceiveLimits,
    budget: Arc<Budget>,
) -> Result<()> {
    // Subgroups are read CONCURRENTLY (one task each, so a stalled one cannot hide a flood on the
    // next) but handed to the application strictly in arrival order of the subgroups (see the
    // history in `MoqPublication::send`: out-of-order delivery across subgroups is confusing).
    let (breach_tx, mut breach_rx) = tokio::sync::mpsc::unbounded_channel();
    let mut feeds: std::collections::VecDeque<SubgroupFeed> = std::collections::VecDeque::new();
    let mut reader_done = false;
    let mut last_delivery = tokio::time::Instant::now();
    // When the cap was FIRST found full since the last delivery. It is cleared ONLY when an object
    // is actually delivered to the application: dipping below the cap (a finished subgroup
    // draining) does not reset it, so a publisher cannot restart the stall clock for free. The
    // stall clock never counts time before it, so an idle stream followed by a burst is no breach.
    let mut full_since: Option<tokio::time::Instant> = None;
    loop {
        if reader_done && feeds.is_empty() {
            return Ok(());
        }
        enum Ev {
            Breach(ReceiveLimitExceeded),
            Item(Option<Result<Bytes>>),
            Next(
                Result<
                    Option<moq_transport::serve::SubgroupReader>,
                    moq_transport::serve::ServeError,
                >,
            ),
        }
        let ev = tokio::select! {
            biased;
            Some(b) = breach_rx.recv() => Ev::Breach(b),
            item = async { feeds.front_mut().unwrap().rx.recv().await }, if !feeds.is_empty() => Ev::Item(item),
            next = subgroups_reader.next(), if !reader_done => Ev::Next(next),
        };
        match ev {
            Ev::Breach(b) => return Err(b.into()),
            Ev::Item(Some(Ok(b))) => {
                let n = b.len();
                queue.push(b);
                last_delivery = tokio::time::Instant::now();
                full_since = None;
                if let Some(f) = feeds.front() {
                    f.acct.release(n, 1);
                }
            }
            Ev::Item(Some(Err(e))) => return Err(e),
            Ev::Item(None) => {
                feeds.pop_front();
            }
            Ev::Next(next) => match next? {
                Some(subgroup) => {
                    // A feed costs a task, a channel and a retained reader even when the subgroup
                    // is EMPTY: at most `max_subscription_subgroups` exist at once. Rule when the
                    // cap is full (see `ReceiveLimits::subgroup_stall_timeout`): no progress for
                    // the stall timeout -> breach; otherwise drop the OLDEST (stalled) feed as a
                    // loss and admit the new subgroup.
                    if feeds.len() >= limits.max_subscription_subgroups {
                        let since = *full_since.get_or_insert_with(tokio::time::Instant::now);
                        if since.max(last_delivery).elapsed() > limits.subgroup_stall_timeout {
                            return Err(ReceiveLimitExceeded {
                                what: "subscription subgroups",
                            }
                            .into());
                        }
                        // (Dropping the feed aborts its task; its accounting is released by
                        // `FeedAcct::drop` when the last reference goes - no eager release here.)
                        if feeds.pop_front().is_some() {
                            budget.dropped_feeds.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                    let acct = Arc::new(FeedAcct::new(budget.clone()));
                    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
                    let task = tokio::spawn(read_subgroup(
                        subgroup,
                        tx,
                        breach_tx.clone(),
                        limits,
                        acct.clone(),
                    ));
                    feeds.push_back(SubgroupFeed {
                        acct,
                        rx,
                        _task: AbortOnDrop(task),
                    });
                    budget.peak_feeds.fetch_max(feeds.len(), Ordering::SeqCst);
                }
                None => reader_done = true,
            },
        }
    }
}

/// Maximum number of objects waiting for the application.
pub const SUBSCRIPTION_QUEUE_CAPACITY: usize = 256;

/// Maximum retained ingress-time span of the application queue during live
/// delivery once the reader is active or the initial backlog overflows. Keeps
/// the existing initial buffer for short streams. This budget does not include
/// source or network age.
pub const SUBSCRIPTION_QUEUE_AGE: Duration = Duration::from_millis(500);

/// The most bytes a subscription's queue retains. The object COUNT is bounded by
/// [`SUBSCRIPTION_QUEUE_CAPACITY`], but objects are arbitrary in size, so without a
/// byte bound a peer's large objects could pin `capacity x size` of memory. When
/// the budget would be exceeded the oldest objects are dropped - the same policy
/// and the same `objects_dropped_overflow` counter as the count bound - and the
/// newest object is always kept (so one object larger than the budget is still
/// delivered, never more than one over it). 32 MiB holds the full 256-object queue
/// at 128 KiB per object.
pub const SUBSCRIPTION_QUEUE_MAX_BYTES: usize = 32 * 1024 * 1024;

/// Bounded drop-oldest queue between the MoQ reader task and the application.
struct ObjectQueue {
    capacity: usize,
    max_bytes: usize,
    state: Mutex<QueueState>,
    notify: Notify,
    received: AtomicU64,
    received_bytes: AtomicU64,
}

struct QueueState {
    items: VecDeque<(Instant, Bytes)>,
    /// Bytes currently queued (the sum of `items`' lengths).
    bytes: usize,
    closed: bool,
    has_read: bool,
    dropped: u64,
    stale_dropped: u64,
}

impl ObjectQueue {
    fn new(capacity: usize) -> Self {
        Self::with_budget(capacity, SUBSCRIPTION_QUEUE_MAX_BYTES)
    }

    fn with_budget(capacity: usize, max_bytes: usize) -> Self {
        Self {
            capacity,
            max_bytes,
            state: Mutex::new(QueueState {
                items: VecDeque::with_capacity(capacity),
                bytes: 0,
                closed: false,
                has_read: false,
                dropped: 0,
                stale_dropped: 0,
            }),
            notify: Notify::new(),
            received: AtomicU64::new(0),
            received_bytes: AtomicU64::new(0),
        }
    }

    fn push(&self, object: Bytes) {
        self.received.fetch_add(1, Ordering::Relaxed);
        self.received_bytes
            .fetch_add(object.len() as u64, Ordering::Relaxed);
        {
            let mut st = self.state.lock().unwrap();
            let len = object.len();
            let now = Instant::now();
            while let Some((received, _)) = st.items.front() {
                let over_capacity = st.items.len() >= self.capacity
                    || st.bytes.saturating_add(len) > self.max_bytes;
                let stale = (st.has_read || st.dropped > 0)
                    && now.duration_since(*received) > SUBSCRIPTION_QUEUE_AGE;
                if !over_capacity && !stale {
                    break;
                }
                if let Some((_, old)) = st.items.pop_front() {
                    st.bytes -= old.len();
                }
                st.dropped += 1;
                if stale && !over_capacity {
                    st.stale_dropped += 1;
                }
            }
            st.bytes += len;
            st.items.push_back((now, object));
        }
        self.notify.notify_one();
    }

    fn close(&self) {
        self.state.lock().unwrap().closed = true;
        self.notify.notify_one();
    }

    /// Next buffered object; `None` once closed *and* drained.
    async fn pop(&self) -> Option<Bytes> {
        loop {
            {
                let mut st = self.state.lock().unwrap();
                if let Some((_, object)) = st.items.pop_front() {
                    st.bytes -= object.len();
                    st.has_read = true;
                    return Some(object);
                }
                if st.closed {
                    return None;
                }
            }
            self.notify.notified().await;
        }
    }
}

struct CloseOnDrop(Arc<ObjectQueue>);
impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// How long, after the track's queue closes, to wait for the session task to
/// report how the subscription ended.
const END_SIGNAL_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Clone)]
enum End {
    Clean,
    Failed(String),
    /// The publisher definitively refused admission (`0x4144`).
    Refused(RefusalReason),
    /// The publisher closed with a retryable admission code (`0x4146`/`0x4147`) and this fixed reason.
    Retryable(u32, &'static str),
    /// A local admission setup failure: terminal, nothing was sent.
    Setup(AdmissionSetupError),
    /// The caller cancelled admission (`subscribe_with_cancel`): not a transport loss.
    Cancelled,
    /// The publisher exceeded the viewer's [`ReceiveLimits`]: distinct, not a transport loss.
    ReceiveLimit(&'static str),
    /// The signer budget was exhausted: the signer was NOT called; retry after this long.
    SignerBudget(Duration),
    /// The publisher announced another namespace than the one asked for.
    NamespaceNotOffered,
    /// The publisher does not have this optional track.
    Absent,
}

impl End {
    fn outcome(&self) -> Result<Option<Bytes>> {
        match self {
            End::Clean => Ok(None),
            End::Refused(reason) => Err(anyhow::Error::new(AdmissionRefused { reason: *reason })),
            End::Retryable(code, reason) => {
                Err(anyhow::Error::new(RetryableAdmission::new(*code, reason)))
            }
            End::Setup(err) => Err(anyhow::Error::new(*err)),
            End::Cancelled => Err(anyhow::Error::new(SetupError::Cancelled)),
            End::ReceiveLimit(what) => Err(anyhow::Error::new(ReceiveLimitExceeded { what })),
            End::SignerBudget(wait) => Err(anyhow::Error::new(SignerBudgetExhausted::new(*wait))),
            End::NamespaceNotOffered => Err(anyhow::Error::new(NamespaceNotOffered)),
            End::Absent => Err(anyhow::Error::new(TrackAbsent)),
            End::Failed(msg) => Err(anyhow::Error::new(TransportLost(msg.clone()))),
        }
    }

    /// Classify how the session task failed.
    fn from_error(err: &anyhow::Error) -> End {
        if let Some(wait) = signer_budget_wait(err) {
            End::SignerBudget(wait)
        } else if is_namespace_not_offered(err) {
            End::NamespaceNotOffered
        } else if let Some(reason) = refusal_reason(err) {
            End::Refused(reason)
        } else if let Some(r) = retryable_admission(err) {
            End::Retryable(r.code, r.reason)
        } else if err
            .chain()
            .any(|e| e.downcast_ref::<SetupError>() == Some(&SetupError::Cancelled))
        {
            End::Cancelled
        } else if let Some(setup) = admission_setup_error(err) {
            End::Setup(setup)
        } else {
            End::Failed(format!("{err:#}"))
        }
    }
}

/// What an application close from the peer meant for admission (R9).
enum Close {
    /// `0x4144` with its (classified) reason.
    Refused(RefusalReason),
    /// `0x4146` / `0x4147` with the received reason (sanitised by [`RetryableAdmission::new`]).
    Retryable(u32, String),
}

/// Read the application close code AND reason a peer ended the session with, in both modes. This
/// is the one place that knows how `moq-transport`/`web-transport` surface a remote close code;
/// pinned by `tests/admission_v2.rs`, which exercises it over real QUIC in each mode:
///
/// * WebTransport mode: the close travels as a WebTransport capsule and surfaces as
///   `WebTransportError::Closed(code, reason)`.
/// * Raw QUIC mode: the code is the QUIC application close code (not HTTP/3-mapped) and surfaces as
///   `ConnectionError::ApplicationClosed`.
/// * A force-closed WebTransport connection also surfaces as `ApplicationClosed`, with the
///   HTTP/3-mapped code, which is mapped back with `error_from_http3`.
fn peer_close(err: &moq_transport::session::SessionError) -> Option<(u32, String)> {
    use moq_transport::session::SessionError;
    use web_transport::quinn::{SessionError as QuinnSession, WebTransportError};
    match err {
        SessionError::WebTransport(web_transport::Error::Session(
            QuinnSession::WebTransportError(WebTransportError::Closed(code, reason)),
        )) => Some((*code, reason.clone())),
        SessionError::WebTransport(web_transport::Error::Session(
            QuinnSession::ConnectionError(quinn::ConnectionError::ApplicationClosed(close)),
        )) => {
            // Raw QUIC carries the code as is; a WebTransport connection that was FORCE-closed
            // (CONNECTION_CLOSE after the capsule grace) carries the HTTP/3-mapped value.
            let wire = close.error_code.into_inner();
            let code = web_transport_quinn::proto::error_from_http3(wire)
                .or_else(|| u32::try_from(wire).ok())?;
            Some((code, String::from_utf8_lossy(&close.reason).into_owned()))
        }
        _ => None,
    }
}

fn classify_close(err: &moq_transport::session::SessionError) -> Option<Close> {
    let (code, reason) = peer_close(err)?;
    match code {
        ADMISSION_REFUSED_CODE => Some(Close::Refused(RefusalReason::from_close_reason(&reason))),
        PREADMISSION_OVERLOAD_CODE | ACCESS_POLICY_CHANGED_CODE | ADMISSION_EXPIRED_CODE => {
            Some(Close::Retryable(code, reason))
        }
        _ => None,
    }
}

/// The error a subscription's `recv` returns when its session ended
/// *abnormally*: the QUIC/MoQ connection or subscription failed, or the
/// publisher tore its side down (`MoqLivePublication::abort`) instead of ending
/// the track. It is a signal that the session is over and a **new** session is
/// needed; the failed connection is never resumed.
///
/// The three ways a session ends, as a subscriber sees them:
///
/// | ending | what `recv` yields |
/// |---|---|
/// | the publisher finished the track (`finish`) | `Ok(None)` - clean media completion |
/// | the transport/session failed, or the publisher aborted | `Err(TransportLost)` - see [`is_transport_lost`] |
/// | this side dropped the subscription (caller shutdown) | nothing: the caller stopped reading, there is no error to observe |
///
/// A publisher does not see a failing subscriber as an error either:
/// `send`/`send_object` never block on or fail because of a subscriber session,
/// which simply disappears from `LiveStats::session_count`.
#[derive(Debug, thiserror::Error)]
#[error("connection to the publisher was lost: {0}")]
pub struct TransportLost(pub String);

/// Is this (or any error it wraps) a [`TransportLost`]? Use it on the
/// `anyhow::Error` a subscription's `recv` returned - or on the source of a
/// higher-layer error that wraps it - to tell a session failure from normal
/// end-of-track.
pub fn is_transport_lost(err: &anyhow::Error) -> bool {
    err.chain().any(|e| e.is::<TransportLost>())
}

/// The publisher we reached announced another namespace than the one this node was asked to
/// subscribe in, so what we want is not published there (e.g. the publisher has moved on to
/// another session). Reported by `recv()`; not a [`TransportLost`]: the connection was fine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the publisher does not offer the requested namespace")]
pub struct NamespaceNotOffered;

/// Is this (or any error it wraps) a [`NamespaceNotOffered`]?
pub fn is_namespace_not_offered(err: &anyhow::Error) -> bool {
    err.chain().any(|e| e.is::<NamespaceNotOffered>())
}

/// The publisher does not have this optional track, e.g. a share without sound. Reported by
/// `recv()` of a track other than the first in [`MoqSubscribeNode::subscribe_tracks_with_cancel`];
/// the other tracks continue. Not a [`TransportLost`]: trying again would not help.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the publisher does not have this track")]
pub struct TrackAbsent;

/// Is this (or any error it wraps) a [`TrackAbsent`]?
pub fn is_track_absent(err: &anyhow::Error) -> bool {
    err.chain().any(|e| e.is::<TrackAbsent>())
}

/// A single subscribed track, yielding ephemeral objects as they arrive.
///
/// Dropping a subscription is an intentional disconnect: it aborts its reader task and, with the
/// last subscription of the connection, the session task (no background work is spawned, it
/// cannot block, and it is idempotent - the tasks are simply cancelled). The
/// publisher observes that connection go away and releases only this
/// subscriber's session; other subscribers and the source are unaffected.
/// There is no graceful UNSUBSCRIBE for the last one: from the publisher's side it
/// looks like a peer that closed its connection. Rejoining is a
/// new subscription.
pub struct MoqSubscription {
    queue: Arc<ObjectQueue>,
    control: Arc<Mutex<ControlWriter>>,
    end: Option<End>,
    /// How the track ended, from the session task.
    end_rx: tokio::sync::watch::Receiver<Option<End>>,
    /// Set by the forwarder when the publisher exceeded the receive limits.
    breach: Arc<Mutex<Option<&'static str>>>,
    // Shared by the tracks of one connection.
    _session_task: Arc<AbortOnDrop>,
    _forward_task: AbortOnDrop,
}

impl MoqSubscription {
    /// A handle for asking the publisher for a new keyframe. Cloneable; usable
    /// from the decoder without knowing about MoQ. Requests are sent on the
    /// reverse control track (see the `recovery` module) and concern the publication's primary
    /// track, whichever track this subscription reads.
    pub fn keyframe_requester(&self) -> MoqKeyframeRequester {
        MoqKeyframeRequester(self.control.clone())
    }

    /// A snapshot of this subscription's statistics (see [`crate::stats`]). Scope:
    /// this subscription, i.e. this one QUIC/MoQ session; a reconnect creates a new
    /// subscription whose counters start at zero.
    pub fn stats(&self) -> SubscriptionStats {
        let (queue_depth, dropped) = {
            let st = self.queue.state.lock().unwrap();
            (st.items.len(), st.dropped)
        };
        SubscriptionStats {
            objects_received: self.queue.received.load(Ordering::Relaxed),
            bytes_received: self.queue.received_bytes.load(Ordering::Relaxed),
            objects_dropped_overflow: dropped,
            queue_depth,
            queue_capacity: self.queue.capacity,
            path: QuicPathStats::UNAVAILABLE,
        }
    }

    /// Bytes currently retained by the application queue for this subscription.
    pub fn queue_bytes(&self) -> usize {
        self.queue.state.lock().unwrap().bytes
    }

    /// How many objects this subscription has discarded because the
    /// application read them too slowly (count, byte, or live age bound; see
    /// [`SUBSCRIPTION_QUEUE_CAPACITY`] and [`SUBSCRIPTION_QUEUE_AGE`]).
    pub fn overflow_dropped(&self) -> u64 {
        self.queue.state.lock().unwrap().dropped
    }

    /// Subset of [`Self::overflow_dropped`] evicted specifically because their
    /// retained ingress age exceeded [`SUBSCRIPTION_QUEUE_AGE`] while count and
    /// byte limits were not exceeded.
    pub fn stale_dropped(&self) -> u64 {
        self.queue.state.lock().unwrap().stale_dropped
    }
}

#[async_trait]
impl Subscription for MoqSubscription {
    /// Next object, `Ok(None)` once the publisher has *cleanly* ended the
    /// track, `Err` if the connection or subscription failed instead. The two
    /// are distinguished by the publisher's own end-of-track signal, not by
    /// timing, so a slow reader still sees a clean end as clean. Calling
    /// `recv` again after the end returns the same outcome.
    async fn recv(&mut self) -> Result<Option<Bytes>> {
        if let Some(end) = &self.end {
            return end.outcome();
        }
        if let Some(object) = self.queue.pop().await {
            return Ok(Some(object));
        }
        // The queue is closed: the track is over. A receive-limit breach is reported as such
        // (it also made us close the session, which would otherwise look like a generic loss);
        // otherwise learn how from the session task, which finishes at the same moment.
        let breached = *self.breach.lock().unwrap();
        let end = if let Some(what) = breached {
            End::ReceiveLimit(what)
        } else {
            let signalled = async {
                let end = self.end_rx.wait_for(|end| end.is_some()).await;
                end.map(|end| end.clone())
            };
            match tokio::time::timeout(END_SIGNAL_WAIT, signalled).await {
                Ok(Ok(end)) => end.expect("waited for"),
                Ok(Err(_)) => End::Failed("subscription task failed".to_string()),
                Err(_) => End::Failed(
                    "the track closed but the publisher never signalled a clean end".to_string(),
                ),
            }
        };
        let outcome = end.outcome();
        self.end = Some(end);
        outcome
    }
}

/// Write the already-built, already-self-verified proof as the first object (group 0) on the
/// reverse control track (`control`) - before that track's namespace is ever announced (done
/// afterwards, concurrently, by the caller), so the proof is already queued and available the
/// moment the publisher subscribes to read it.
fn write_proof(control: &Arc<Mutex<ControlWriter>>, proof: ProofBytes) -> Result<()> {
    let mut c = control.lock().unwrap();
    c.subgroups
        .append(0)
        .context("opening the admission-proof object")?
        .write(proof.into_bytes())
        .context("writing the admission proof")?;
    Ok(())
}

/// The subscriber's side of the reverse control track: one MoQ group per request.
struct ControlWriter {
    subgroups: SubgroupsWriter,
    next_id: u64,
    last_sent: Option<std::time::Instant>,
    // Keep the track alive for as long as the subscription.
    _tracks_writer: TracksWriter,
    _tracks_reader: TracksReader,
}

/// Subscriber-side floor between requests; anything faster is merged.
const REQUEST_SEND_MIN_INTERVAL: std::time::Duration = std::time::Duration::from_millis(50);

impl ControlWriter {
    fn new() -> Result<(Arc<Mutex<Self>>, TracksReader)> {
        let (mut tracks_writer, _request, tracks_reader) = serve::Tracks {
            namespace: TrackNamespace::from_utf8_path(CONTROL_NAMESPACE),
        }
        .produce();
        let track = tracks_writer
            .create(CONTROL_TRACK)
            .context("creating the control track")?;
        let subgroups = track.subgroups().context("control track already claimed")?;
        Ok((
            Arc::new(Mutex::new(Self {
                subgroups,
                next_id: 0,
                last_sent: None,
                _tracks_writer: tracks_writer,
                _tracks_reader: tracks_reader.clone(),
            })),
            tracks_reader,
        ))
    }
}

/// See [`MoqSubscription::keyframe_requester`].
#[derive(Clone)]
pub struct MoqKeyframeRequester(Arc<Mutex<ControlWriter>>);

impl KeyframeRequester for MoqKeyframeRequester {
    fn request_keyframe(&self) -> std::result::Result<(), RecoveryError> {
        let mut c = self.0.lock().unwrap();
        let now = std::time::Instant::now();
        if c.last_sent
            .is_some_and(|t| now.duration_since(t) < REQUEST_SEND_MIN_INTERVAL)
        {
            return Ok(()); // merged with the request just sent
        }
        let id = c.next_id;
        let mut group = c.subgroups.append(0).map_err(|_| RecoveryError::Closed)?;
        group
            .write(encode_request(id))
            .map_err(|_| RecoveryError::Closed)?;
        c.next_id += 1;
        c.last_sent = Some(now);
        Ok(())
    }
}

#[cfg(test)]
mod queue_tests {
    use super::*;

    fn obj(n: usize, fill: u8) -> Bytes {
        Bytes::from(vec![fill; n])
    }

    fn retained(q: &ObjectQueue) -> (usize, usize, u64) {
        let st = q.state.lock().unwrap();
        (st.items.len(), st.bytes, st.dropped)
    }

    #[test]
    fn the_byte_budget_drops_the_oldest_and_keeps_the_newest() {
        let q = ObjectQueue::with_budget(100, 100);
        for i in 0..5u8 {
            q.push(obj(40, i));
            let (_, bytes, _) = retained(&q);
            assert!(bytes <= 100, "{bytes}");
        }
        let (n, bytes, dropped) = retained(&q);
        assert_eq!((n, bytes, dropped), (2, 80, 3));
        let st = q.state.lock().unwrap();
        assert_eq!(st.items.back().unwrap().1[0], 4, "the newest is kept");
        assert_eq!(st.items.front().unwrap().1[0], 3);
    }

    #[tokio::test(start_paused = true)]
    async fn arrivals_discard_stale_backlog_even_below_count_and_byte_limits() {
        let q = ObjectQueue::with_budget(10, 100);
        q.push(obj(1, 0));
        tokio::time::advance(SUBSCRIPTION_QUEUE_AGE).await;
        tokio::time::advance(Duration::from_millis(1)).await;
        q.push(obj(1, 1));
        // Initial buffering preserves a short stream until reading starts.
        assert_eq!(q.pop().await.unwrap()[0], 0);
        tokio::time::advance(SUBSCRIPTION_QUEUE_AGE).await;
        q.push(obj(1, 2));
        tokio::time::advance(Duration::from_millis(1)).await;
        q.push(obj(1, 3));
        assert_eq!(retained(&q), (2, 2, 1));
        assert_eq!(q.state.lock().unwrap().stale_dropped, 1);
        assert_eq!(q.pop().await.unwrap()[0], 2);
        q.close();
        assert_eq!(q.pop().await.unwrap()[0], 3);
        assert!(q.pop().await.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn queue_accounting_conserves_received_objects_across_capacity_byte_and_age_evictions() {
        let q = ObjectQueue::with_budget(4, 20);
        let mut popped = 0u64;

        // 1. Byte eviction (2 x 12 > 20 -> 1 evicted) + initial read activates age bound.
        q.push(obj(12, 0));
        q.push(obj(12, 1));
        assert_eq!(q.pop().await.unwrap()[0], 1);
        popped += 1;

        // 2. Age eviction below count and byte bounds.
        q.push(obj(4, 2));
        tokio::time::advance(SUBSCRIPTION_QUEUE_AGE + Duration::from_millis(10)).await;
        q.push(obj(4, 3));

        // 3. Count eviction (capacity 4 -> 5th item evicts oldest).
        for fill in 4..8u8 {
            q.push(obj(2, fill));
        }

        let (depth, bytes, dropped) = retained(&q);
        let stale = q.state.lock().unwrap().stale_dropped;
        let received = q.received.load(Ordering::Relaxed);
        assert!(depth <= 4);
        assert!(bytes <= 20);
        assert!(stale >= 1 && stale <= dropped);
        assert_eq!(
            received,
            popped + dropped + depth as u64,
            "every received object must be popped, dropped, or still queued"
        );

        q.close();
        while q.pop().await.is_some() {
            popped += 1;
        }
        let (final_depth, final_bytes, final_dropped) = retained(&q);
        assert_eq!((final_depth, final_bytes), (0, 0));
        assert_eq!(received, popped + final_dropped);
    }

    #[test]
    fn one_object_over_the_budget_is_kept_alone_and_evicted_by_the_next() {
        let q = ObjectQueue::with_budget(100, 100);
        q.push(obj(10, 1));
        q.push(obj(10, 2));
        q.push(obj(300, 3));
        assert_eq!(retained(&q), (1, 300, 2), "older objects made way for it");
        q.push(obj(10, 4));
        assert_eq!(
            retained(&q),
            (1, 10, 3),
            "and it is not kept beside the next"
        );
    }

    #[test]
    fn the_count_bound_still_holds_and_bytes_are_released_on_read() {
        let q = ObjectQueue::with_budget(3, usize::MAX);
        for i in 0..10u8 {
            q.push(obj(5, i));
        }
        assert_eq!(retained(&q), (3, 15, 7));
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(async {
            for expect in [7u8, 8, 9] {
                assert_eq!(q.pop().await.unwrap()[0], expect);
            }
        });
        assert_eq!(
            retained(&q),
            (0, 0, 7),
            "nothing retained after everything was read"
        );
    }
}

#[cfg(test)]
mod close_mapping_tests {
    //! UNIT tests of how a received connection-level close is classified (no network). The
    //! capsule-delivered path and both transport modes are covered over real QUIC in
    //! `tests/admission_v2.rs`; this one pins the force-close (HTTP/3-mapped CONNECTION_CLOSE) path.
    use super::*;
    use moq_transport::session::SessionError;
    use web_transport::quinn::SessionError as QuinnSession;

    fn app_closed(wire: u64, reason: &str) -> SessionError {
        SessionError::WebTransport(web_transport::Error::Session(
            QuinnSession::ConnectionError(quinn::ConnectionError::ApplicationClosed(
                quinn::ApplicationClose {
                    error_code: quinn::VarInt::from_u64(wire).unwrap(),
                    reason: Bytes::from(reason.to_string()),
                },
            )),
        ))
    }

    #[test]
    fn http3_mapped_and_raw_codes_classify_identically() {
        for code in [0x4144u32, 0x4146, 0x4147] {
            let mapped = web_transport_quinn::proto::error_to_http3(code);
            for wire in [mapped, u64::from(code)] {
                let (c, r) = peer_close(&app_closed(wire, "hm-admission/revoked")).unwrap();
                assert_eq!(
                    (c, r.as_str()),
                    (code, "hm-admission/revoked"),
                    "wire {wire:#x}"
                );
            }
        }
        assert!(matches!(
            classify_close(&app_closed(
                web_transport_quinn::proto::error_to_http3(0x4144),
                "hm-admission/revoked"
            )),
            Some(Close::Refused(RefusalReason::Revoked))
        ));
        assert!(matches!(
            classify_close(&app_closed(
                web_transport_quinn::proto::error_to_http3(0x4147),
                "hm-admission/policy-changed"
            )),
            Some(Close::Retryable(0x4147, _))
        ));
    }
}

#[cfg(test)]
mod budget_tests {
    //! IN-PROCESS tests (no network) of the per-subscription budget across concurrently open
    //! subgroups: a stalled subgroup at the front of the delivery order must not hide a flood on
    //! the following ones.
    use super::*;
    use moq_transport::{
        coding::TrackNamespace,
        serve::{Subgroup, Subgroups, Track},
    };

    fn produce() -> (moq_transport::serve::SubgroupsWriter, SubgroupsReader) {
        Subgroups {
            track: Arc::new(Track::new(
                TrackNamespace::from_utf8_path("ns"),
                "t".to_string(),
            )),
        }
        .produce()
    }

    fn sg(g: u64) -> Subgroup {
        Subgroup {
            group_id: g,
            subgroup_id: 0,
            priority: 0,
        }
    }

    async fn flood_behind_a_stalled_subgroup(limits: ReceiveLimits) -> (Result<()>, usize) {
        let (mut writer, reader) = produce();
        let queue = Arc::new(ObjectQueue::new(SUBSCRIPTION_QUEUE_CAPACITY));
        let q = queue.clone();
        let forward = tokio::spawn(forward_subgroups(reader, q, limits));
        // Subgroup 0: one object and then it STALLS (the writer stays alive, never finished).
        let mut g0 = writer.create(sg(0)).unwrap();
        g0.write(Bytes::from_static(b"first")).unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        // Subgroups 1..: each flooded with small objects (inside every per-group limit) while the
        // forwarder is concurrently reading, finished at once.
        let mut keep = Vec::new();
        for gid in 1..=20u64 {
            // (create fails with Cancel once the forwarder has given up: that is the breach.)
            let Ok(mut g) = writer.create(sg(gid)) else {
                break;
            };
            for _ in 0..500 {
                let _ = g.write(Bytes::from(vec![1u8; 100]));
            }
            keep.push(g);
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        let res = tokio::time::timeout(Duration::from_secs(3), forward).await;
        let queued = queue.state.lock().unwrap().items.len();
        drop(g0);
        match res {
            Ok(joined) => (joined.unwrap(), queued),
            Err(_) => (
                Err(anyhow::anyhow!("forwarder still running (no breach)")),
                queued,
            ),
        }
    }

    #[tokio::test]
    async fn a_stalled_subgroup_cannot_hide_a_flood_behind_it() {
        let limits = ReceiveLimits {
            max_subscription_objects: 1_500,
            ..Default::default()
        };
        let (res, _) = flood_behind_a_stalled_subgroup(limits).await;
        let err = res.expect_err("the per-subscription budget must trip");
        let breach = err
            .downcast_ref::<ReceiveLimitExceeded>()
            .expect("distinct error");
        assert_eq!(breach.what, "subscription objects");
    }

    #[tokio::test]
    async fn without_a_subscription_budget_the_same_flood_is_accepted_silently() {
        let limits = ReceiveLimits {
            max_subscription_objects: usize::MAX,
            max_subscription_bytes: usize::MAX,
            ..Default::default()
        };
        let (res, _) = flood_behind_a_stalled_subgroup(limits).await;
        assert!(
            res.unwrap_err().to_string().contains("still running"),
            "no budget: nothing stops the buffering"
        );
    }

    /// Two tracks of one connection: each stays inside the budget on its own, and together they
    /// exceed it, so a publisher cannot multiply the budget with more tracks.
    #[tokio::test]
    async fn tracks_of_one_connection_share_one_budget() {
        let limits = ReceiveLimits {
            max_subscription_objects: 1_500,
            ..Default::default()
        };
        let budget = Arc::new(Budget::default());
        let mut forwards = Vec::new();
        let mut keep = Vec::new();
        for track in 0..2 {
            let (mut writer, reader) = produce();
            let queue = Arc::new(ObjectQueue::new(SUBSCRIPTION_QUEUE_CAPACITY));
            forwards.push(tokio::spawn(forward_subgroups_with(
                reader,
                queue,
                limits,
                budget.clone(),
            )));
            // A stalled group, and 1000 objects waiting behind it.
            let stalled = writer.create(sg(0)).unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
            let mut waiting = writer.create(sg(1)).unwrap();
            for _ in 0..1_000 {
                let _ = waiting.write(Bytes::from_static(b"x"));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            keep.push((writer, stalled, waiting));
            if track == 0 {
                assert!(!forwards[0].is_finished(), "1000 of 1500 objects");
            }
        }
        let second = forwards.pop().unwrap();
        let err = tokio::time::timeout(Duration::from_secs(3), second)
            .await
            .expect("the shared budget must trip")
            .unwrap()
            .expect_err("a breach");
        let breach = err.downcast_ref::<ReceiveLimitExceeded>().unwrap();
        assert_eq!(breach.what, "subscription objects");
        assert!(!forwards[0].is_finished(), "the first track did not grow");
        forwards[0].abort();
    }

    /// M-1 (hostile): a stalled front subgroup plus an endless supply of NEW subgroups with no
    /// progress. Memory stays bounded (at most the cap of feeds, ever) and the subscription ends
    /// with a distinct breach once nothing has been delivered for the stall timeout (300 ms here).
    #[tokio::test]
    async fn endless_new_subgroups_behind_a_stalled_one_stay_bounded_and_end_in_a_breach() {
        let (mut writer, reader) = produce();
        let queue = Arc::new(ObjectQueue::new(SUBSCRIPTION_QUEUE_CAPACITY));
        let budget = Arc::new(Budget::default());
        let limits = ReceiveLimits {
            subgroup_stall_timeout: Duration::from_millis(300),
            ..Default::default()
        };
        let forward = tokio::spawn(forward_subgroups_with(
            reader,
            queue,
            limits,
            budget.clone(),
        ));
        let mut g0 = writer.create(sg(0)).unwrap();
        g0.write(Bytes::from_static(b"first")).unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        let started = std::time::Instant::now();
        let mut kept = Vec::new();
        let mut gid = 1u64;
        while started.elapsed() < Duration::from_secs(5) {
            // (create fails with Cancel once the forwarder has given up: that is the breach.)
            let Ok(g) = writer.create(sg(gid)) else {
                break;
            };
            kept.push(g); // UNFINISHED subgroups: never any progress
            gid += 1;
            if gid % 20 == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
        let res = tokio::time::timeout(Duration::from_secs(5), forward)
            .await
            .expect("the forwarder must give up")
            .unwrap();
        drop((g0, kept));
        let err = res.expect_err("no progress for the stall timeout must breach");
        assert_eq!(
            err.downcast_ref::<ReceiveLimitExceeded>().unwrap().what,
            "subscription subgroups"
        );
        let peak = budget.peak_feeds.load(Ordering::SeqCst);
        assert!(
            peak <= ReceiveLimits::default().max_subscription_subgroups,
            "peak feeds {peak}"
        );
    }

    /// N-2: 300 SEQUENTIAL finished subgroups (more than the cap in total, but never more than a
    /// couple in flight) must not breach and EVERY object is received. This does NOT exercise the
    /// cap itself (moq-transport hands a reader only the NEWEST subgroup, so a literal burst would
    /// be skipped by the reader; the writer waits for each object before the next subgroup): the
    /// cap is exercised by the stalled-front tests.
    #[tokio::test]
    async fn sequential_finished_subgroups_beyond_the_cap_count_never_breach() {
        let (mut writer, reader) = produce();
        let queue = Arc::new(ObjectQueue::new(SUBSCRIPTION_QUEUE_CAPACITY));
        let budget = Arc::new(Budget::default());
        let forward = tokio::spawn(forward_subgroups_with(
            reader,
            queue.clone(),
            ReceiveLimits::default(),
            budget.clone(),
        ));
        for gid in 0..300u64 {
            let mut g = writer.create(sg(gid)).unwrap();
            g.write(Bytes::from(format!("obj-{gid}"))).unwrap();
            drop(g);
            let t0 = std::time::Instant::now();
            while queue.received.load(Ordering::SeqCst) <= gid {
                assert!(
                    t0.elapsed() < Duration::from_secs(10),
                    "object {gid} never received"
                );
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        }
        drop(writer);
        tokio::time::timeout(Duration::from_secs(5), forward)
            .await
            .unwrap()
            .unwrap()
            .expect("a healthy stream must not breach");
        assert_eq!(
            queue.received.load(Ordering::SeqCst),
            300,
            "every object was received"
        );
        assert_eq!(
            budget.dropped_feeds.load(Ordering::SeqCst),
            0,
            "nothing was dropped"
        );
        assert_eq!(budget.bytes.load(Ordering::SeqCst), 0);
        assert_eq!(budget.objects.load(Ordering::SeqCst), 0);
    }

    /// N-2: a STALLED front subgroup plus 200 healthy newer ones (live audio: one group per
    /// packet, the front lost). The stalled front is dropped as a loss when the cap fills and the
    /// newer media keeps flowing; nothing fails.
    #[tokio::test]
    async fn a_stalled_front_plus_two_hundred_healthy_groups_keeps_delivering() {
        let (mut writer, reader) = produce();
        let queue = Arc::new(ObjectQueue::new(SUBSCRIPTION_QUEUE_CAPACITY));
        let budget = Arc::new(Budget::default());
        let forward = tokio::spawn(forward_subgroups_with(
            reader,
            queue.clone(),
            ReceiveLimits::default(),
            budget.clone(),
        ));
        let mut g0 = writer.create(sg(0)).unwrap();
        g0.write(Bytes::from_static(b"first")).unwrap(); // then it stalls (never finished)
        tokio::time::sleep(Duration::from_millis(50)).await;
        for gid in 1..=200u64 {
            let mut g = writer.create(sg(gid)).unwrap();
            g.write(Bytes::from(format!("obj-{gid}"))).unwrap();
            drop(g);
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(
            !forward.is_finished(),
            "no breach: the stream is merely lossy"
        );
        let mut last = 0u64;
        queue.close();
        while let Some(o) = queue.pop().await {
            if let Some(n) = o.strip_prefix(b"obj-") {
                last = last.max(String::from_utf8_lossy(n).parse().unwrap());
            }
        }
        assert!(
            last >= 190,
            "newer media reached the application (newest seen: {last})"
        );
        assert!(
            budget.peak_feeds.load(Ordering::SeqCst)
                <= ReceiveLimits::default().max_subscription_subgroups
        );
        assert!(
            budget.dropped_feeds.load(Ordering::SeqCst) >= 1,
            "the cap really filled and the stalled front was dropped as a loss"
        );
        drop(g0);
        forward.abort();
    }

    /// L-1: the stall clock starts when the cap first becomes FULL, not at the last delivery. A
    /// long idle period (paused time, 60 s against a 300 ms timeout) followed by a stalled front
    /// plus many newer subgroups must NOT breach: the front is dropped as a loss instead.
    #[tokio::test(start_paused = true)]
    async fn an_idle_period_before_the_cap_fills_is_not_a_stall() {
        let (mut writer, reader) = produce();
        let queue = Arc::new(ObjectQueue::new(SUBSCRIPTION_QUEUE_CAPACITY));
        let budget = Arc::new(Budget::default());
        let limits = ReceiveLimits {
            subgroup_stall_timeout: Duration::from_millis(300),
            ..Default::default()
        };
        let forward = tokio::spawn(forward_subgroups_with(
            reader,
            queue.clone(),
            limits,
            budget.clone(),
        ));
        let mut g0 = writer.create(sg(0)).unwrap();
        g0.write(Bytes::from_static(b"first")).unwrap(); // delivered, then g0 stalls
        tokio::time::sleep(Duration::from_secs(60)).await; // IDLE, far longer than the timeout
        for gid in 1..=150u64 {
            let mut g = writer.create(sg(gid)).unwrap();
            g.write(Bytes::from(format!("obj-{gid}"))).unwrap();
            drop(g);
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        assert!(!forward.is_finished(), "an idle period is not a stall");
        assert!(
            budget.dropped_feeds.load(Ordering::SeqCst) >= 1,
            "the cap filled and the stalled front was dropped as a loss"
        );
        drop(g0);
        forward.abort();
    }

    /// L-1: the stall clock is cleared ONLY by an actual delivery. A publisher that makes the feed
    /// count dip below the cap (an empty, FINISHED subgroup draining at the front) between runs of
    /// unfinished subgroups must still hit the stall breach about one timeout after the cap first
    /// filled.
    #[tokio::test(start_paused = true)]
    async fn dipping_below_the_cap_does_not_restart_the_stall_clock() {
        let (mut writer, reader) = produce();
        let queue = Arc::new(ObjectQueue::new(SUBSCRIPTION_QUEUE_CAPACITY));
        let budget = Arc::new(Budget::default());
        let limits = ReceiveLimits {
            subgroup_stall_timeout: Duration::from_millis(400),
            ..Default::default()
        };
        let forward = tokio::spawn(forward_subgroups_with(
            reader,
            queue,
            limits,
            budget.clone(),
        ));
        let mut kept = Vec::new();
        let started = tokio::time::Instant::now();
        let mut gid = 0u64;
        'attack: while started.elapsed() < Duration::from_secs(5) {
            // An EMPTY, FINISHED subgroup (it drains when it reaches the front) ...
            match writer.create(sg(gid)) {
                Ok(g) => drop(g),
                Err(_) => break 'attack,
            }
            gid += 1;
            tokio::time::sleep(Duration::from_millis(2)).await;
            // ... then about 62 UNFINISHED ones, so the count keeps returning to the cap.
            for _ in 0..62 {
                match writer.create(sg(gid)) {
                    Ok(g) => kept.push(g),
                    Err(_) => break 'attack,
                }
                gid += 1;
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        }
        let res = tokio::time::timeout(Duration::from_secs(5), forward)
            .await
            .expect("the forwarder must give up")
            .unwrap();
        let err = res.expect_err("the interleaved attack must still breach");
        assert_eq!(
            err.downcast_ref::<ReceiveLimitExceeded>().unwrap().what,
            "subscription subgroups"
        );
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "breached within a few timeouts, not after the whole attack: {:?}",
            started.elapsed()
        );
        drop(kept);
    }

    /// L-1: 60 s idle, THEN endless unfinished subgroups: the breach comes about one timeout after
    /// the cap fills (not immediately, not never); the idle-then-burst test shows the healthy case.
    #[tokio::test(start_paused = true)]
    async fn idle_then_endless_unfinished_subgroups_breach_one_timeout_after_the_cap_fills() {
        let (mut writer, reader) = produce();
        let queue = Arc::new(ObjectQueue::new(SUBSCRIPTION_QUEUE_CAPACITY));
        let budget = Arc::new(Budget::default());
        let limits = ReceiveLimits {
            subgroup_stall_timeout: Duration::from_millis(400),
            ..Default::default()
        };
        let forward = tokio::spawn(forward_subgroups_with(
            reader,
            queue,
            limits,
            budget.clone(),
        ));
        let mut g0 = writer.create(sg(0)).unwrap();
        g0.write(Bytes::from_static(b"first")).unwrap();
        tokio::time::sleep(Duration::from_secs(60)).await; // idle
        let burst_start = tokio::time::Instant::now();
        let mut kept = Vec::new();
        let mut gid = 1u64;
        while burst_start.elapsed() < Duration::from_secs(5) {
            match writer.create(sg(gid)) {
                Ok(g) => kept.push(g),
                Err(_) => break,
            }
            gid += 1;
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        let res = tokio::time::timeout(Duration::from_secs(5), forward)
            .await
            .expect("the forwarder must give up")
            .unwrap();
        let err = res.expect_err("endless unfinished subgroups must breach");
        assert_eq!(
            err.downcast_ref::<ReceiveLimitExceeded>().unwrap().what,
            "subscription subgroups"
        );
        let took = burst_start.elapsed();
        assert!(
            took >= Duration::from_millis(400) && took < Duration::from_secs(3),
            "breach {took:?} after the burst began (cap fills in ~130 ms, timeout 400 ms)"
        );
        drop((g0, kept));
    }

    /// L-2: deterministic interleaving of `FeedAcct` add / release / drop across two feeds: the
    /// budget is exact at every step and back at zero after the last drop.
    #[test]
    fn feed_accounting_is_exact_across_interleaved_add_release_and_drop() {
        let unlimited = ReceiveLimits::unlimited();
        let budget = Arc::new(Budget::default());
        let held = |b: &Budget| {
            (
                b.bytes.load(Ordering::SeqCst),
                b.objects.load(Ordering::SeqCst),
            )
        };
        let f1 = Arc::new(FeedAcct::new(budget.clone()));
        let f2 = Arc::new(FeedAcct::new(budget.clone()));
        f1.add(0, 1, &unlimited).unwrap();
        f1.add(100, 0, &unlimited).unwrap();
        f2.add(0, 1, &unlimited).unwrap();
        f2.add(50, 0, &unlimited).unwrap();
        assert_eq!(held(&budget), (150, 2));
        f1.release(100, 1); // forwarded
        assert_eq!(held(&budget), (50, 1));
        let f1_task_ref = f1.clone(); // the reader task still holds the feed's accounting
        drop(f1);
        assert_eq!(held(&budget), (50, 1), "the task reference keeps it alive");
        f1_task_ref.add(7, 0, &unlimited).unwrap(); // a chunk arriving after the feed was dropped
        assert_eq!(held(&budget), (57, 1));
        drop(f1_task_ref); // last reference: whatever it still held is released
        assert_eq!(held(&budget), (50, 1));
        f2.release(50, 1);
        drop(f2);
        assert_eq!(held(&budget), (0, 0), "exact zero");
    }

    /// M-2: many feeds are dropped (cap 4) while chunks of their unfinished objects are still
    /// arriving, on a multi-thread runtime. After everything is drained the budget is back at
    /// exactly zero (no leak, no wrap-around underflow).
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn feed_drops_while_chunks_arrive_leave_the_budget_at_exactly_zero() {
        let (mut writer, reader) = produce();
        let queue = Arc::new(ObjectQueue::new(SUBSCRIPTION_QUEUE_CAPACITY));
        let budget = Arc::new(Budget::default());
        let limits = ReceiveLimits {
            max_subscription_subgroups: 4,
            subgroup_stall_timeout: Duration::from_secs(60),
            ..Default::default()
        };
        let forward = tokio::spawn(forward_subgroups_with(
            reader,
            queue.clone(),
            limits,
            budget.clone(),
        ));
        let mut g0 = writer.create(sg(0)).unwrap();
        g0.write(Bytes::from_static(b"first")).unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        let chunk = Bytes::from(vec![1u8; 1024]);
        let mut open = Vec::new();
        for gid in 1..=300u64 {
            let Ok(mut g) = writer.create(sg(gid)) else {
                break;
            };
            // An UNFINISHED 64 KiB object that has received a few chunks so far.
            if let Ok(mut obj) = g.create(64 * 1024, None) {
                for _ in 0..4 {
                    let _ = obj.write(chunk.clone());
                }
                open.push((g, obj));
            }
            if gid % 10 == 0 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        }
        // More chunks keep arriving for feeds that were already dropped.
        for (_, obj) in open.iter_mut() {
            let _ = obj.write(chunk.clone());
            tokio::task::yield_now().await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            budget.dropped_feeds.load(Ordering::SeqCst) >= 1,
            "feeds really were dropped mid-stream"
        );
        assert!(
            !forward.is_finished(),
            "the forwarder must still be running (a breach would hide the interleaving)"
        );
        drop(open);
        drop(g0);
        drop(writer);
        forward.abort();
        let joined = forward.await;
        assert!(
            matches!(&joined, Err(e) if e.is_cancelled()),
            "ended by our abort, not by a breach: {:?}",
            joined.as_ref().map(|r| r.is_ok())
        );
        let t0 = std::time::Instant::now();
        while budget.bytes.load(Ordering::SeqCst) != 0 || budget.objects.load(Ordering::SeqCst) != 0
        {
            assert!(
                t0.elapsed() < Duration::from_secs(5),
                "budget never drained: {} bytes, {} objects",
                budget.bytes.load(Ordering::SeqCst) as isize,
                budget.objects.load(Ordering::SeqCst) as isize
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(budget.bytes.load(Ordering::SeqCst), 0);
        assert_eq!(budget.objects.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_healthy_stream_of_subgroups_is_delivered_in_order_and_never_trips_the_budget() {
        let (mut writer, reader) = produce();
        let queue = Arc::new(ObjectQueue::new(SUBSCRIPTION_QUEUE_CAPACITY));
        let forward = tokio::spawn(forward_subgroups(
            reader,
            queue.clone(),
            ReceiveLimits::default(),
        ));
        for gid in 0..30u64 {
            let mut g = writer.create(sg(gid)).unwrap();
            g.write(Bytes::from(format!("obj-{gid}"))).unwrap();
            drop(g);
            // Deterministic under load: the next subgroup is created only after this one was
            // delivered (the reader hands over only the NEWEST subgroup, so racing it would skip).
            let t0 = std::time::Instant::now();
            while queue.received.load(Ordering::SeqCst) <= gid {
                assert!(
                    t0.elapsed() < Duration::from_secs(10),
                    "object {gid} never delivered"
                );
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        }
        drop(writer);
        forward.await.unwrap().unwrap();
        let mut got = Vec::new();
        queue.close();
        while let Some(o) = queue.pop().await {
            got.push(String::from_utf8(o.to_vec()).unwrap());
        }
        assert!(!got.is_empty());
        // Paced writes (10 ms) against a prompt reader: every subgroup is delivered, in order.
        let expected: Vec<String> = (0..30).map(|g| format!("obj-{g}")).collect();
        assert_eq!(got, expected, "the actual delivered sequence");
    }
}
