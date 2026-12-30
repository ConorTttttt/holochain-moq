//! 1-to-1 screen sharing as an application on top of the existing stack, organised
//! around an explicit live [`Session`] (Stage 14B).
//!
//! ```text
//! publisher                                                  viewer
//! create session (Created)                                   list live sessions ── freshness of the
//! announce endpoint, publish session Live                      publisher's endpoints (Stage 13)
//! ScreenSource -> Av1Source -> MoqLivePublication            join by session id
//! end: finish the track, publish session Ended                 -> ReconnectingSubscriber (existing:
//!         \                                                      direct-first + relay, reconnect,
//!          `------------ Holochain (metadata only) ---------'      media epochs) -> AV1 -> sink
//! ```
//!
//! A session is application metadata: it says who is sharing, that it is live, and the
//! MoQ names to join. It is **not** the connection: joining it makes an ordinary
//! `ReconnectingSubscriber` to the publisher's usable endpoint, exactly as before.
//! Nothing here knows what "screen" means to the transport (the screen is one more
//! [`holochain_moq_video::VideoFrameSource`]); Holochain carries no frames, playback
//! state or presence and is not called while video flows. Reconnect, epochs and
//! direct -> relay fallback are the existing `ReconnectingSubscriber`'s.
//!
//! A session is joinable only while it is live, not expired (`expires_at`, chosen by the
//! publisher; there is no renewal) **and** its publisher has a live endpoint
//! advertisement. Expiry is a read rule: nothing is rewritten when it is noticed, and it
//! stops new and re-joins only, never a viewer that is already connected.

use anyhow::Context;
use holochain_moq_av_reconnect::{
    AvReconnectError, EncodedAudioSink, EncodedVideoHalf, EncodedVideoSink, VideoHalf,
};
use holochain_moq_codec_av1::{Av1Config, Av1Source, QueuePolicy};
use holochain_moq_media_timeline::MediaTimeline;
use holochain_moq_node::{
    retry_discovery, Admission, AdmissionProof, Clock, ConnectionState, DirectoryError,
    DiscoveryRetryError, DiscoveryRetryPolicy, NodeError, RealtimeNode, ReconnectError,
    RetryPolicy, SessionDirectory,
};
use holochain_moq_playback::VideoSink;
use holochain_moq_protocol::{
    AgentPubKeyB64, Endpoint, EndpointKind, Session, SessionId, SessionState, Stream, StreamId,
    StreamKind, StreamLifecycle,
};
use holochain_moq_realtime::{
    certs, publish_media, quic_transport::PreAdmissionLimits, AccessControl, AccessPolicy,
    LiveStats, MoqLivePublication, MAX_SUBSCRIBER_SESSIONS,
};
use std::{
    future::Future,
    net::SocketAddr,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use thiserror::Error;

pub mod lease;
pub use holochain_moq_av_reconnect::PlayEnd;
pub use lease::{
    no_lease_hook, LeaseEventHook, LeaseHandle, LeasePolicy, LeasePolicyError, LeaseRenewalTask,
    LeaseState, LeaseStatus,
};
mod sound;
use sound::{SoundPublisher, TimedVideo, VideoClock};
pub use sound::{ShareSound, SoundHandle, SoundInput, SoundInputKind, SoundState};

/// Stage 15.4: an observer told, by name, each time a Watch crosses a lifecycle boundary
/// (`watch.discovery_started`, `watch.session_found`, `watch.connect_started`, ...) with an
/// optional short detail. **Observation only**: it never influences the watch, receives no media
/// or key material, and a no-op is the default ([`no_probe`]). It exists because the steps before
/// the first dial are several unbounded directory reads that used to be invisible.
pub type WatchProbe = Arc<dyn Fn(&'static str, Option<String>) + Send + Sync>;

pub fn no_probe() -> WatchProbe {
    Arc::new(|_, _| {})
}

/// First part of the MoQ namespace of every shared screen; see [`session_namespace`].
pub const NAMESPACE: &str = "screenshare";
/// The track a shared screen is published under.
pub const TRACK: &str = "screen";

/// The MoQ namespace session `id` is published under: `screenshare/<session id>`. One per session,
/// so a viewer of an ended session is never served the same publisher's next one. Viewers take the
/// value from the session record and never derive it. A label, not authentication.
pub fn session_namespace(id: &SessionId) -> String {
    format!("{NAMESPACE}/{id}")
}

/// How long a session stays joinable by default (see `ShareConfig::session_ttl`).
pub const DEFAULT_SESSION_TTL: Duration = Duration::from_secs(30 * 60);

/// How long in-flight objects get to reach the viewer before the track ends.
const FINISH_LINGER: Duration = Duration::from_millis(300);

/// Milliseconds since the Unix epoch: the clock the viewer injects into the
/// endpoint-freshness check (the protocol crate reads no clock).
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone)]
pub struct ShareConfig {
    /// Where the QUIC/MoQ server listens.
    pub bind: SocketAddr,
    /// Where the self-signed certificate is written; its SHA-256 fingerprint is the
    /// transport identity that gets advertised.
    pub cert_dir: PathBuf,
    /// Encoder settings. `fps` must match the source's frame rate.
    pub av1: Av1Config,
    pub title: Option<String>,
    /// How long, from creation, the session is joinable ([`DEFAULT_SESSION_TTL`]). It
    /// becomes the session's `expires_at`. There is no renewal: after it, new viewers and
    /// re-joining viewers are refused, though anyone already connected keeps watching
    /// until the publisher ends the session or their transport fails.
    pub session_ttl: Duration,
}

/// Where the running encoder's live statistics are published (Stage 17A, observational): empty
/// until [`Sharer::run`] starts the encoder, then the encoder's own counters. Cheap to clone; the
/// handle is taken *before* the sharer moves into its task, so a caller can watch the encoder
/// without owning it.
#[derive(Clone, Default)]
pub struct MediaStatsHandle(Arc<std::sync::Mutex<Option<holochain_moq_codec_av1::EncoderStats>>>);

impl MediaStatsHandle {
    /// The encoder's counters, once it is running.
    pub fn get(&self) -> Option<holochain_moq_codec_av1::EncoderStats> {
        self.0.lock().unwrap().clone()
    }

    fn set(&self, stats: holochain_moq_codec_av1::EncoderStats) {
        *self.0.lock().unwrap() = Some(stats);
    }
}

/// The publishing half: a bound MoQ server, before and while a screen is sent.
pub struct Sharer {
    publication: MoqLivePublication,
    endpoint: Endpoint,
    av1: Av1Config,
    session_ttl: Duration,
    /// Generated at bind time (not by `announce`), so a private session's admission
    /// checks (bound to this exact id - see `bind_with_allowed`) and the id the
    /// session record is actually published under are the same value.
    session_id: SessionId,
    /// `Some` for a private session (see `bind_with_allowed`): the real allow-list (insertion
    /// order kept). It exists only in this process and is never published: the durable record
    /// is readable by every network member, so it only says that the session is private.
    /// Updated by `Self::set_allowed`.
    allowed: Option<Arc<std::sync::Mutex<Vec<AgentPubKeyB64>>>>,
    /// `Some` for a private session: the publisher's access registry (Admission v2). `set_allowed`
    /// changes its policy, which also closes viewers that are no longer allowed.
    access: Option<AccessControl>,
    /// The kind published in the session record: [`StreamKind::Screen`] unless
    /// [`Self::with_stream_kind`] says otherwise (a prerecorded file is `Video`). Only the durable
    /// label - the transport, track and encoder are identical for every kind.
    stream_kind: StreamKind,
    media: MediaStatsHandle,
    /// The sound and its tracks, until [`Self::run`] takes them. A mutex only because an audio
    /// source need not be `Sync` while `&Sharer` is used across awaits.
    sound: std::sync::Mutex<Option<SoundPublisher>>,
}

impl Sharer {
    /// A handle on the encoder's live statistics (empty until [`Self::run`] starts it).
    pub fn media_stats(&self) -> MediaStatsHandle {
        self.media.clone()
    }

    /// Publish the session as `kind` (default [`StreamKind::Screen`]).
    pub fn with_stream_kind(mut self, kind: StreamKind) -> Self {
        self.stream_kind = kind;
        self
    }

    /// Bind the QUIC/MoQ server (it accepts viewers from here on) and create its
    /// transport identity. Nothing is announced yet. The session is public: any
    /// viewer that discovers it can join, exactly as before Stage 14F.
    pub fn bind(cfg: &ShareConfig) -> anyhow::Result<Self> {
        Self::bind_session(cfg, SessionId(uuid::Uuid::new_v4()))
    }

    /// Like [`Self::bind`], for a session id the caller already has: a server that comes back as
    /// the *same* session (with a new certificate) keeps its viewers, who reconnect to it. One
    /// that comes back with [`Self::bind`] is a new session, which they do not follow.
    pub fn bind_session(cfg: &ShareConfig, session_id: SessionId) -> anyhow::Result<Self> {
        Self::bind_with_sound(cfg, session_id, None, None)
    }

    /// Like [`Self::bind`], but the session is *private* (Stage 14F): a connecting
    /// viewer must present a valid admission proof for this exact session before the
    /// publisher serves it any media - `self_agent` (always allowed) plus whatever
    /// `allowed` currently contains (held in the publisher's in-memory
    /// [`AccessControl`] registry, which [`Self::set_allowed`] updates - the publisher never
    /// calls Holochain during that check, matching the workspace's Holochain-free-realtime
    /// rule; `allowed` is a *starting* allowlist and stays in this process: the published
    /// `Session.allowed` is always an empty list, which marks the session private and names
    /// nobody). See
    /// `holochain_moq_realtime::admission` for the v2 handshake and `holochain_moq_realtime::access`
    /// for the registry.
    pub fn bind_with_allowed(
        cfg: &ShareConfig,
        self_agent: AgentPubKeyB64,
        allowed: Vec<AgentPubKeyB64>,
    ) -> anyhow::Result<Self> {
        let session_id = SessionId(uuid::Uuid::new_v4());
        Self::bind_with_sound(cfg, session_id, Some((self_agent, allowed)), None)
    }

    /// Bind session `session_id`, optionally with `sound`. `private` is `None` for a public session
    /// (see [`Self::bind`]), or this node's agent and the starting allow-list (see
    /// [`Self::bind_with_allowed`]). The sound uses two more tracks on the same connections, behind
    /// the same admission; without it the share is video-only.
    pub fn bind_with_sound(
        cfg: &ShareConfig,
        session_id: SessionId,
        private: Option<(AgentPubKeyB64, Vec<AgentPubKeyB64>)>,
        sound: Option<ShareSound>,
    ) -> anyhow::Result<Self> {
        let (cert, key, identity) = certs::generate_localhost_cert_with_identity(&cfg.cert_dir)
            .context("creating the transport certificate")?;
        let (allowed, access) = match private {
            None => (None, None),
            Some((self_agent, allowed)) => {
                let policy = AccessPolicy::private(allowed.iter().cloned());
                (
                    Some(Arc::new(std::sync::Mutex::new(allowed))),
                    Some(AccessControl::new(session_id, self_agent, policy)),
                )
            }
        };
        let added = if sound.is_some() {
            sound::tracks(TRACK)
        } else {
            vec![]
        };
        let (publication, handles) = MoqLivePublication::bind_with_tracks(
            cfg.bind,
            &cert,
            &key,
            &session_namespace(&session_id),
            TRACK,
            &added,
            Default::default(),
            access.clone(),
            PreAdmissionLimits {
                max_admitted_sessions: MAX_SUBSCRIBER_SESSIONS,
                ..PreAdmissionLimits::default()
            },
        )
        .context("binding the MoQ server")?;
        let endpoint = Endpoint {
            kind: EndpointKind::Direct,
            address: publication.local_addr().to_string(),
            transport_identity: identity,
        };
        Ok(Self {
            publication,
            endpoint,
            av1: cfg.av1.clone(),
            session_ttl: cfg.session_ttl,
            session_id,
            allowed,
            access,
            stream_kind: StreamKind::Screen,
            media: MediaStatsHandle::default(),
            sound: std::sync::Mutex::new(sound.map(|s| SoundPublisher::new(s, handles))),
        })
    }

    /// Update who is allowed to join. Takes effect immediately, including for viewers that are
    /// ALREADY connected: an agent that is no longer allowed is closed with `0x4144`
    /// `hm-admission/revoked` before this returns (spec Admission v2 R8), and every later
    /// connection or reconnect is checked against the new list. In-memory only, and nothing
    /// needs republishing: the durable record never contains the list. A no-op (and reports
    /// so) on a session bound with [`Self::bind`] (public).
    pub fn set_allowed(&self, allowed: Vec<AgentPubKeyB64>) -> bool {
        match (&self.allowed, &self.access) {
            (Some(cache), Some(access)) => {
                // ONE lock covers both the readable list and the enforced policy, so
                // concurrent callers can never leave the two disagreeing.
                let mut guard = cache.lock().unwrap();
                *guard = allowed.clone();
                access.set_policy(AccessPolicy::private(allowed));
                drop(guard);
                true
            }
            _ => false,
        }
    }

    /// The current local allow-list (`None` for a public session). Not in the durable record.
    pub fn allowed(&self) -> Option<Vec<AgentPubKeyB64>> {
        self.allowed.as_ref().map(|c| c.lock().unwrap().clone())
    }

    /// The enforcement registry of a private session (`None` for a public one).
    pub fn access_control(&self) -> Option<AccessControl> {
        self.access.clone()
    }

    /// A view of the publication's connection state: how many viewers are connected
    /// right now (`session_count`) and how many objects were published. One
    /// publication serves every viewer; this only observes it.
    pub fn stats(&self) -> LiveStats {
        self.publication.stats()
    }

    /// The direct endpoint this server is reachable at (what is normally announced).
    pub fn endpoint(&self) -> Endpoint {
        self.endpoint.clone()
    }

    /// Announce this sharer: publish `endpoint` (where and as whom to connect), then
    /// create a session and publish it `Live`. Returns the live session. Control plane
    /// only; the session is not a connection, and nothing is dialled here.
    pub async fn announce<D: SessionDirectory>(
        &self,
        node: &RealtimeNode<D>,
        endpoint: Endpoint,
        title: Option<String>,
    ) -> Result<Session, NodeError> {
        self.announce_at(node, endpoint, title, now_ms()).await
    }

    /// Like [`Self::announce`], using an explicit `created_at` timestamp (ms since Unix
    /// epoch) so deterministic tests can inject a controlled clock.
    pub async fn announce_at<D: SessionDirectory>(
        &self,
        node: &RealtimeNode<D>,
        endpoint: Endpoint,
        title: Option<String>,
        created_at: i64,
    ) -> Result<Session, NodeError> {
        let publisher = node.directory().local_identity().await?;
        node.publish_endpoint(endpoint).await?;
        let ttl_ms = i64::try_from(self.session_ttl.as_millis()).unwrap_or(i64::MAX);
        let mut session = Session::new(
            self.session_id,
            publisher,
            self.stream_kind,
            created_at,
            created_at.saturating_add(ttl_ms),
            session_namespace(&self.session_id),
            TRACK,
            title,
        )
        .and_then(Session::start)
        .map_err(DirectoryError::InvalidSession)?;
        if self.allowed.is_some() {
            // Private, naming nobody: every network member can read this record, forever.
            // Viewers only need to know that a proof is required; the publisher checks the
            // proof against its local list.
            session = session.with_allowed(Vec::new());
        }
        node.directory().publish_session(session.clone()).await?;
        Ok(session)
    }

    /// Encode `source` (a screen, or any other video source) and publish it until
    /// the source ends, `stop` resolves, or sending fails. Returns the number of
    /// objects published. The encoder is the existing AV1 pipeline: live sources
    /// drop the oldest raw frame under pressure, and viewers' keyframe requests
    /// are served by it.
    ///
    /// The sound the sharer was bound with, if any, is published alongside. Only the video decides
    /// when `run` returns: sound that ends, fails or stalls leaves it running (see
    /// [`SoundHandle::state`]).
    pub async fn run(
        &mut self,
        source: Box<dyn holochain_moq_video::VideoFrameSource>,
        stop: impl Future<Output = ()>,
    ) -> anyhow::Result<u64> {
        let sound = self.sound.get_mut().unwrap().take();
        let clock = VideoClock::default();
        let source: Box<dyn holochain_moq_video::VideoFrameSource> = if sound.is_some() {
            Box::new(TimedVideo::new(source, clock.clone()))
        } else {
            source
        };
        let mut av1 =
            Av1Source::from_video_source(self.av1.clone(), source, QueuePolicy::DropOldest)?
                .with_keyframe_requests(self.publication.keyframe_requests());
        self.media.set(av1.stats());
        let video = publish_media(&mut self.publication, &mut av1, stop);
        let Some(sound) = sound else {
            return video.await;
        };
        tokio::pin!(video);
        tokio::select! {
            result = &mut video => return result,
            _ = sound.publish(clock) => {}
        }
        video.await
    }

    /// End the track cleanly: viewers see the publisher finish (no reconnect).
    pub async fn finish(self) {
        self.publication.finish(FINISH_LINGER).await;
    }

    /// Tear the server down without finishing the track: viewers see a lost
    /// connection and reconnect.
    pub async fn abort(self) {
        self.publication.abort().await;
    }
}

/// Mark `session` ended now. Stopping is a durable, low-rate fact (the session is over),
/// not presence; nothing is deleted, the session just stops being live.
pub async fn end_session<D: SessionDirectory>(
    node: &RealtimeNode<D>,
    session: Session,
) -> Result<Session, NodeError> {
    let ended = session
        .end(now_ms())
        .map_err(DirectoryError::InvalidSession)?;
    node.directory().publish_session(ended.clone()).await?;
    Ok(ended)
}

/// Announce a live session, share `source` until it ends or `stop` resolves, then mark
/// the session ended and finish the track. The session is marked ended **first**, so by
/// the time any viewer sees the track finish, discovery no longer lists it as live and
/// nobody new can join it. `on_live` is told the session once it is
/// discoverable (e.g. to print its id). Returns the objects published.
/// `advertise` replaces the advertised address (e.g. a LAN address when binding to a
/// wildcard); the transport identity is always the server's own.
pub async fn share<D: SessionDirectory>(
    node: &RealtimeNode<D>,
    cfg: &ShareConfig,
    advertise: Option<String>,
    source: Box<dyn holochain_moq_video::VideoFrameSource>,
    on_live: impl FnOnce(&Session),
    stop: impl Future<Output = ()>,
) -> anyhow::Result<u64> {
    share_inner(
        node,
        Sharer::bind(cfg)?,
        advertise,
        cfg.title.clone(),
        source,
        on_live,
        stop,
    )
    .await
}

/// [`share`] / [`share_with_allowed`] with the session published as `kind`: `allowed` `None` is a
/// public session, `Some` a private one. This is how a source that is not a screen (a prerecorded
/// file) labels its session; everything else - transport, admission, ending - is the same code.
#[allow(clippy::too_many_arguments)]
pub async fn share_kind<D: SessionDirectory>(
    node: &RealtimeNode<D>,
    cfg: &ShareConfig,
    advertise: Option<String>,
    allowed: Option<Vec<AgentPubKeyB64>>,
    kind: StreamKind,
    source: Box<dyn holochain_moq_video::VideoFrameSource>,
    on_live: impl FnOnce(&Session),
    stop: impl Future<Output = ()>,
) -> anyhow::Result<u64> {
    share_with_sound(
        node, cfg, advertise, allowed, kind, source, None, on_live, stop,
    )
    .await
}

/// [`share_kind`] with optional `sound`, which is already open: a source that cannot be opened
/// is an error before anything is announced. See [`Sharer::run`] for how the two interact.
#[allow(clippy::too_many_arguments)]
pub async fn share_with_sound<D: SessionDirectory>(
    node: &RealtimeNode<D>,
    cfg: &ShareConfig,
    advertise: Option<String>,
    allowed: Option<Vec<AgentPubKeyB64>>,
    kind: StreamKind,
    source: Box<dyn holochain_moq_video::VideoFrameSource>,
    sound: Option<ShareSound>,
    on_live: impl FnOnce(&Session),
    stop: impl Future<Output = ()>,
) -> anyhow::Result<u64> {
    let private = match allowed {
        None => None,
        Some(allowed) => Some((node.directory().local_identity().await?, allowed)),
    };
    let session_id = SessionId(uuid::Uuid::new_v4());
    let sharer = Sharer::bind_with_sound(cfg, session_id, private, sound)?;
    share_inner(
        node,
        sharer.with_stream_kind(kind),
        advertise,
        cfg.title.clone(),
        source,
        on_live,
        stop,
    )
    .await
}

/// Like [`share`], but the session is *private* (Stage 14F): only `allowed` (plus this
/// node's own identity, always allowed) may join - see [`Sharer::bind_with_allowed`].
pub async fn share_with_allowed<D: SessionDirectory>(
    node: &RealtimeNode<D>,
    cfg: &ShareConfig,
    advertise: Option<String>,
    allowed: Vec<AgentPubKeyB64>,
    source: Box<dyn holochain_moq_video::VideoFrameSource>,
    on_live: impl FnOnce(&Session),
    stop: impl Future<Output = ()>,
) -> anyhow::Result<u64> {
    let self_agent = node.directory().local_identity().await?;
    let sharer = Sharer::bind_with_allowed(cfg, self_agent, allowed)?;
    share_inner(
        node,
        sharer,
        advertise,
        cfg.title.clone(),
        source,
        on_live,
        stop,
    )
    .await
}

async fn share_inner<D: SessionDirectory>(
    node: &RealtimeNode<D>,
    mut sharer: Sharer,
    advertise: Option<String>,
    title: Option<String>,
    source: Box<dyn holochain_moq_video::VideoFrameSource>,
    on_live: impl FnOnce(&Session),
    stop: impl Future<Output = ()>,
) -> anyhow::Result<u64> {
    let mut endpoint = sharer.endpoint();
    if let Some(address) = advertise {
        endpoint.address = address;
    }
    let session = sharer.announce(node, endpoint, title).await?;
    on_live(&session);
    let sent = sharer.run(source, stop).await;
    if let Err(e) = end_session(node, session).await {
        tracing::warn!(error = %e, "could not mark the session ended");
    }
    sharer.finish().await;
    sent
}

#[derive(Debug, Error)]
pub enum WatchError {
    #[error("no usable endpoint or peer: {0}")]
    Discovery(#[from] NodeError),
    #[error("session {0} was not found")]
    SessionNotFound(SessionId),
    #[error("session {session_id} is {state:?}, not live")]
    SessionNotLive {
        session_id: SessionId,
        state: SessionState,
    },
    /// The session is still recorded as live, but its lease ran out (at or before the
    /// reader's `now`). It is refused before anything is dialled.
    #[error("session {session_id} expired at {expires_at} and can no longer be joined")]
    SessionExpired {
        session_id: SessionId,
        expires_at: i64,
    },
    /// The publisher's Stage 14F admission check definitively refused this viewer (its
    /// agent is not on a private session's allowlist, or its proof did not verify).
    /// Terminal - unlike a lost transport, retrying cannot change it - and deliberately
    /// distinct from `SessionExpired`/`SessionNotLive` (14D/14E) and from a transport
    /// failure. See `holochain_moq_realtime::is_admission_refused`.
    #[error("not authorized: the publisher refused this agent's admission to the session")]
    Unauthorized,
    /// The session record says the session is private (`allowed` is set) but this viewer has no
    /// admission identity to prove (`admission_proof` is `None`). Local and terminal: nothing is
    /// dialled, because the publisher would only close the connection at its admission deadline.
    #[error("session {0} is private: this viewer has no admission identity (Holochain agent signer) to present, so it cannot join")]
    IdentityRequired(SessionId),
    /// The publisher is reachable but offers another session, although the record of this one
    /// still says it is live (e.g. the publisher crashed and shares something new). Terminal.
    #[error("session {0} is no longer being shared")]
    NoLongerShared(SessionId),
    #[error(transparent)]
    Session(#[from] AvReconnectError),
}

impl WatchError {
    /// True when this discovery failure may be caused by transient DHT
    /// propagation lag or temporary directory unavailability, and is safe to
    /// retry under a bounded policy. Terminal session states (`Ended`,
    /// `Expired`) and publisher admission refusals (`Unauthorized`) are never
    /// retried.
    pub fn is_retryable_discovery(&self) -> bool {
        match self {
            WatchError::SessionNotFound(_) => true,
            WatchError::Discovery(err) => err.is_retryable_discovery(),
            WatchError::SessionNotLive { .. }
            | WatchError::SessionExpired { .. }
            | WatchError::Unauthorized
            | WatchError::IdentityRequired(_)
            | WatchError::NoLongerShared(_)
            | WatchError::Session(_) => false,
        }
    }
}

/// The sessions a viewer can join at `now_ms`: screen and video-file sessions that are live **and not
/// expired** (`now_ms < expires_at`; at exactly `expires_at` a session is expired) **and**
/// whose publisher has at least one endpoint advertisement that is live by the Stage 13
/// freshness rule. Both must hold. Neither proves the publisher is reachable right now:
/// joining is what finds that out. Nothing is rewritten when a session is found expired.
pub async fn joinable_sessions<D: SessionDirectory>(
    node: &RealtimeNode<D>,
    now_ms: i64,
) -> Result<Vec<Session>, WatchError> {
    let mut joinable = vec![];
    for s in node
        .directory()
        .list_live_sessions()
        .await
        .map_err(NodeError::from)?
    {
        if matches!(s.source, StreamKind::Screen | StreamKind::Video) && s.is_joinable_at(now_ms) {
            match node.discover_live_endpoints(&s.publisher, now_ms).await {
                Ok(_) => joinable.push(s),
                Err(NodeError::PeerNotFound(_) | NodeError::EndpointNotFound { .. }) => {}
                Err(e) if e.is_retryable_discovery() => return Err(WatchError::Discovery(e)),
                Err(_) => {}
            }
        }
    }
    Ok(joinable)
}

/// The session `id`, provided it is live, not expired at `now_ms`, and its publisher has a
/// usable (Stage 13 live) endpoint. Every refusal happens here, before anything is dialled.
pub async fn find_joinable_session<D: SessionDirectory>(
    node: &RealtimeNode<D>,
    id: &SessionId,
    now_ms: i64,
) -> Result<Session, WatchError> {
    find_joinable_session_probed(node, id, now_ms, &no_probe()).await
}

/// [`find_joinable_session`], reporting each step to `probe`. The two directory reads (the
/// session record, then the publisher's live endpoints) are the places this can spend time
/// without any timeout, so each is bracketed.
pub async fn find_joinable_session_probed<D: SessionDirectory>(
    node: &RealtimeNode<D>,
    id: &SessionId,
    now_ms: i64,
    probe: &WatchProbe,
) -> Result<Session, WatchError> {
    probe("watch.session_lookup", None);
    let session = node
        .directory()
        .find_session(id)
        .await
        .map_err(NodeError::from)?
        .ok_or(WatchError::SessionNotFound(*id))?;
    probe("watch.session_found", None);
    if !session.is_live() {
        return Err(WatchError::SessionNotLive {
            session_id: session.session_id,
            state: session.state,
        });
    }
    if session.is_expired_at(now_ms) {
        return Err(WatchError::SessionExpired {
            session_id: session.session_id,
            expires_at: session.expires_at,
        });
    }
    probe("watch.endpoints_lookup", None);
    node.discover_live_endpoints(&session.publisher, now_ms)
        .await?;
    probe("watch.endpoints_found", None);
    Ok(session)
}

/// Bounded, cancellable wrapper around [`find_joinable_session_probed`].
/// Retries only transient discovery failures (e.g. DHT propagation lag or
/// temporary directory unavailability) per `policy`; terminal outcomes
/// (`Ended`, `Expired`, `Unauthorized`) return immediately without retrying.
/// Returns `Ok(None)` if `cancel` resolves before discovery completes.
pub async fn find_joinable_session_with_retry<D: SessionDirectory>(
    node: &RealtimeNode<D>,
    id: &SessionId,
    clock: &Clock,
    policy: DiscoveryRetryPolicy,
    probe: &WatchProbe,
    cancel: impl Future<Output = ()>,
) -> Result<Option<Session>, WatchError> {
    match retry_discovery(
        policy,
        cancel,
        WatchError::is_retryable_discovery,
        |attempt| {
            let now = clock();
            if attempt > 1 {
                probe("watch.discovery_retry", Some(format!("attempt {attempt}")));
            }
            find_joinable_session_probed(node, id, now, probe)
        },
    )
    .await
    {
        Ok(session) => Ok(Some(session)),
        Err(DiscoveryRetryError::Cancelled) => Ok(None),
        Err(DiscoveryRetryError::Terminal(e) | DiscoveryRetryError::Exhausted { last: e, .. }) => {
            Err(e)
        }
    }
}

/// The transport-facing description of a session: the names the existing subscriber
/// needs. The session id stands in as the stream id; nothing is published from this.
fn session_stream(s: &Session) -> Stream {
    Stream {
        stream_id: StreamId(s.session_id.0),
        owner: s.publisher.clone(),
        kind: s.source,
        namespace: s.namespace.clone(),
        track: s.track.clone(),
        title: s.title.clone(),
        codec: Some("av1".to_string()),
        lifecycle: StreamLifecycle::Active,
        created_at: s.created_at,
        expires_at: None,
    }
}

/// Join live session `id` and show it on `sink` until the track ends or `stop` resolves.
///
/// The session is found through the directory: it must be live, **not expired at
/// `clock()`**, and its publisher must have a live endpoint advertisement. An expired
/// session is refused here, before anything is dialled. Then the existing
/// `ReconnectingSubscriber` connects to the publisher: every attempt - the first and each
/// reconnect - re-checks that the session is still joinable (so an expired session is not
/// re-joined, and that refusal is final, not retried) and dials only endpoints whose
/// advertisements are live at `clock()` (Stage 13), direct first and relay on failure.
/// Each reconnect is a new media epoch and the sink is told (`epoch_started`) before its
/// first picture.
///
/// Expiry only stops *joining*. A viewer that is already connected is not cut off when the
/// session's lease runs out: it keeps watching until the publisher ends the session (the
/// track finishes and this returns `PlayEnd::Completed`) or its transport fails.
///
/// "The publisher ended the session" is otherwise a race between two mechanisms that both
/// exist for it: the clean transport end-of-track (`StreamEvent::Completed`, the common
/// case now that `MoqLivePublication::finish` actually waits for its drain - see Stage
/// 14E) and reconnect admission, which re-checks joinability on every attempt and so also
/// refuses a reconnect once the session record says `Ended` (necessarily true right after
/// `end_session` publishes it, before the track finishes - see the ordering in
/// [`share`]). Both mean the same thing to a viewer, so this normalizes them: a reconnect
/// refused *specifically* because this exact session is now `Ended` is reported as
/// `Ok(PlayEnd::Completed)`, exactly as the clean end already is. `SessionExpired`,
/// `SessionNotFound`, an unrelated admission refusal and an ordinary (unrecovered)
/// transport failure are untouched and remain errors - only a verified `Ended` for this
/// session is reclassified, never a generic `ReconnectError::Exhausted`.
pub async fn watch<D: SessionDirectory + 'static, S: VideoSink>(
    node: Arc<RealtimeNode<D>>,
    id: &SessionId,
    sink: &mut S,
    policy: RetryPolicy,
    clock: Clock,
    stop: impl Future<Output = ()>,
) -> Result<PlayEnd, WatchError> {
    watch_with_proof(node, id, sink, policy, clock, None, stop).await
}

/// [`watch`], additionally presenting a Stage 14F admission proof (see
/// `holochain_moq_node::AdmissionProof`) on the initial connect and every later
/// reconnect attempt. `None` behaves exactly as [`watch`] (no proof presented; refused
/// outright by a private session, accepted at once by a public one). The proof is
/// re-presented fresh on every attempt - it is never assumed still valid from an
/// earlier one.
#[allow(clippy::too_many_arguments)]
pub async fn watch_with_proof<D: SessionDirectory + 'static, S: VideoSink>(
    node: Arc<RealtimeNode<D>>,
    id: &SessionId,
    sink: &mut S,
    policy: RetryPolicy,
    clock: Clock,
    admission_proof: AdmissionProof,
    stop: impl Future<Output = ()>,
) -> Result<PlayEnd, WatchError> {
    watch_with_status(node, id, sink, policy, clock, admission_proof, |_| {}, stop).await
}

/// [`watch_with_proof`], additionally calling `on_connected` **once**, with a
/// `watch::Receiver` of the underlying `AvHalf`'s [`holochain_moq_node::ConnectionState`],
/// as soon as the session is first established (before its first picture). Stage 14G.3:
/// this is the only seam a caller needs to observe `Connecting`/`Reconnecting{attempt}`
/// live (e.g. for an application-level status display) without owning or reimplementing
/// any part of the reconnect machinery - the receiver is the same one
/// `AvHalf::state_watch` already exposes; nothing about reconnect, admission or discovery
/// changes. `watch`/`watch_with_proof` are unchanged, additive wrappers around this with
/// `on_connected` a no-op, so every existing caller (including `crates/screenshare`'s own
/// CLI and its tests) is unaffected.
/// Shared setup for every `watch*` variant: finds the joinable session and builds the
/// `Admission` closure that re-checks joinability on every (re)connect attempt. Factored
/// out so `watch_with_status` (decoded, `VideoSink`) and `watch_encoded` (decode-free,
/// `EncodedVideoSink`) run the *exact* same discovery/admission logic - only which `Feed`
/// they connect with differs. The returned `Arc<AtomicBool>` is set (and cleared) by the
/// admission closure on every check, so that if the overall connect ultimately fails with
/// a generic `AdmissionRefused`, the caller can tell whether the *most recent* refusal was
/// specifically "this session is Ended" without giving `node`/`av-reconnect` any notion of
/// what a session is (the `Admission` contract stays session-agnostic; this flag is purely
/// local bookkeeping around it).
async fn prepare_watch<D: SessionDirectory + 'static>(
    node: &Arc<RealtimeNode<D>>,
    id: &SessionId,
    clock: &Clock,
    probe: &WatchProbe,
) -> Result<(AgentPubKeyB64, Stream, Admission, Arc<AtomicBool>, bool), WatchError> {
    let session = find_joinable_session_probed(node, id, clock(), probe).await?;
    Ok(build_watch_plan(node, id, clock, probe, session))
}

fn build_watch_plan<D: SessionDirectory + 'static>(
    node: &Arc<RealtimeNode<D>>,
    id: &SessionId,
    clock: &Clock,
    probe: &WatchProbe,
    session: Session,
) -> (AgentPubKeyB64, Stream, Admission, Arc<AtomicBool>, bool) {
    let is_private = session.allowed.is_some();
    let stream = session_stream(&session);
    let session_ended = Arc::new(AtomicBool::new(false));
    let admission: Admission = {
        let (node, clock, id, session_ended, probe) = (
            node.clone(),
            clock.clone(),
            *id,
            session_ended.clone(),
            probe.clone(),
        );
        Arc::new(move || {
            let (node, clock, session_ended, probe) = (
                node.clone(),
                clock.clone(),
                session_ended.clone(),
                probe.clone(),
            );
            Box::pin(async move {
                // Runs before EVERY connection attempt (the first and each reconnect): two more
                // directory reads ahead of the dial, so it is bracketed too.
                probe("watch.admission_check", None);
                match find_joinable_session(&node, &id, clock()).await {
                    Ok(_) => {
                        probe("watch.admission_ok", None);
                        session_ended.store(false, Ordering::SeqCst);
                        Ok(())
                    }
                    Err(e) => {
                        let ended = matches!(
                            e,
                            WatchError::SessionNotLive {
                                state: SessionState::Ended,
                                ..
                            }
                        );
                        session_ended.store(ended, Ordering::SeqCst);
                        if e.is_retryable_discovery() {
                            probe("watch.admission_retryable", Some(e.to_string()));
                            match e {
                                WatchError::Discovery(node_err) => Err(node_err),
                                other => {
                                    Err(NodeError::Directory(DirectoryError::ZomeCallFailed {
                                        call: "get_session",
                                        source: Box::new(other),
                                    }))
                                }
                            }
                        } else {
                            probe("watch.admission_refused", None);
                            Err(NodeError::AdmissionRefused(Box::new(e)))
                        }
                    }
                }
            })
        })
    };
    (
        session.publisher,
        stream,
        admission,
        session_ended,
        is_private,
    )
}

/// Reclassifies a `play_*` result exactly as `watch_with_status` always has: a reconnect
/// refused *specifically* because this session is now `Ended` reads as the same
/// `PlayEnd::Completed` a clean transport end-of-track already produces. Shared by every
/// `watch*` variant so the reclassification rule can't drift between them.
fn classify_watch_result(
    result: Result<PlayEnd, AvReconnectError>,
    id: &SessionId,
    session_ended: &AtomicBool,
) -> Result<PlayEnd, WatchError> {
    match result {
        Ok(end) => Ok(end),
        Err(AvReconnectError::Session(ReconnectError::Exhausted {
            source: NodeError::AdmissionRefused(_),
            ..
        })) if session_ended.load(Ordering::SeqCst) => Ok(PlayEnd::Completed),
        // Stage 15.2: the publisher's own admission refusal - definitive and terminal.
        // Checked after the session-`Ended` rule so a session that has ended is still
        // reported as ended, never as unauthorized.
        Err(AvReconnectError::Session(ReconnectError::Subscription(e)))
            if holochain_moq_realtime::is_admission_refused(&e) =>
        {
            Err(WatchError::Unauthorized)
        }
        Err(AvReconnectError::Session(ReconnectError::Subscription(e)))
            if holochain_moq_realtime::is_namespace_not_offered(&e) =>
        {
            Err(WatchError::NoLongerShared(*id))
        }
        Err(e) => Err(WatchError::Session(e)),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn watch_with_status<D: SessionDirectory + 'static, S: VideoSink>(
    node: Arc<RealtimeNode<D>>,
    id: &SessionId,
    sink: &mut S,
    policy: RetryPolicy,
    clock: Clock,
    admission_proof: AdmissionProof,
    on_connected: impl FnOnce(tokio::sync::watch::Receiver<ConnectionState>),
    stop: impl Future<Output = ()>,
) -> Result<PlayEnd, WatchError> {
    let (publisher, stream, admission, session_ended, _is_private) =
        prepare_watch(&node, id, &clock, &no_probe()).await?;
    // One `Result` covering both the initial connect *and* every later reconnect inside
    // `play_video` (a viewer that connected while live and only learns of `Ended` on a
    // later reconnect attempt is the common case, not an edge case - it is exactly what
    // the manual run hit): the reclassification below must see errors from either, not
    // only a failure to connect in the first place.
    let result: Result<PlayEnd, AvReconnectError> = async {
        let mut half = VideoHalf::connect_live_admitted_with_proof(
            node,
            publisher,
            stream,
            policy,
            clock,
            admission,
            admission_proof,
        )
        .await?;
        on_connected(half.state_watch());
        Ok(half.play_video(&MediaTimeline::new(), sink, stop).await?)
    }
    .await;
    classify_watch_result(result, id, &session_ended)
}

/// Stage 14H.5: the decode-free counterpart of [`watch_with_status`], for a consumer
/// (a browser WebCodecs decoder, reached over some transport this crate knows nothing
/// about) that decodes the AV1 itself instead of receiving already-decoded pictures from
/// this process's own `RecoveringDecoder`. Discovery, admission, reconnect, epochs and
/// the `Ended`-reclassification rule are identical to `watch_with_status` - only the
/// `Feed` (`EncodedVideoHalf` instead of `VideoHalf`) and the sink (`EncodedVideoSink`
/// instead of `VideoSink`) differ. See `holochain_moq_av_reconnect::EncodedFeed` for why
/// this needs no decoder state of its own.
#[allow(clippy::too_many_arguments)]
pub async fn watch_encoded<D: SessionDirectory + 'static, S: EncodedVideoSink>(
    node: Arc<RealtimeNode<D>>,
    id: &SessionId,
    sink: &mut S,
    policy: RetryPolicy,
    clock: Clock,
    admission_proof: AdmissionProof,
    on_connected: impl FnOnce(tokio::sync::watch::Receiver<ConnectionState>),
    stop: impl Future<Output = ()>,
) -> Result<PlayEnd, WatchError> {
    watch_encoded_probed(
        node,
        id,
        sink,
        policy,
        clock,
        admission_proof,
        on_connected,
        stop,
        no_probe(),
    )
    .await
}

/// [`watch_encoded`], reporting each lifecycle boundary to `probe` (Stage 15.4): the boundaries
/// before the first dial - `watch.discovery_started`, the directory reads inside it,
/// `watch.session_selected` - then `watch.connect_started` around the connection itself
/// (`ReconnectingSubscriber`'s per-attempt admission check, endpoint discovery and dial, whose
/// finer steps are logged by `holochain_moq_node` under the same tracing span). Behaviour is
/// identical to [`watch_encoded`]; the probe only observes.
#[allow(clippy::too_many_arguments)]
pub async fn watch_encoded_probed<D: SessionDirectory + 'static, S: EncodedVideoSink>(
    node: Arc<RealtimeNode<D>>,
    id: &SessionId,
    sink: &mut S,
    policy: RetryPolicy,
    clock: Clock,
    admission_proof: AdmissionProof,
    on_connected: impl FnOnce(tokio::sync::watch::Receiver<ConnectionState>),
    stop: impl Future<Output = ()>,
    probe: WatchProbe,
) -> Result<PlayEnd, WatchError> {
    watch_encoded_with_sound(
        node,
        id,
        sink,
        None,
        policy,
        clock,
        admission_proof,
        on_connected,
        stop,
        probe,
    )
    .await
}

/// [`watch_encoded_probed`] that also gives the sound of the share, if it has any, to `sound`.
/// The sound uses the video's connection, reconnects with it and shares its epochs. It never
/// decides how the watch goes. `None` asks the publisher for the video only.
#[allow(clippy::too_many_arguments)]
pub async fn watch_encoded_with_sound<D: SessionDirectory + 'static, S: EncodedVideoSink>(
    node: Arc<RealtimeNode<D>>,
    id: &SessionId,
    sink: &mut S,
    sound: Option<&mut dyn EncodedAudioSink>,
    policy: RetryPolicy,
    clock: Clock,
    admission_proof: AdmissionProof,
    on_connected: impl FnOnce(tokio::sync::watch::Receiver<ConnectionState>),
    stop: impl Future<Output = ()>,
    probe: WatchProbe,
) -> Result<PlayEnd, WatchError> {
    tokio::pin!(stop);
    probe("watch.discovery_started", None);
    let Some(session) = find_joinable_session_with_retry(
        &node,
        id,
        &clock,
        DiscoveryRetryPolicy::joining(),
        &probe,
        &mut stop,
    )
    .await?
    else {
        return Ok(PlayEnd::Stopped);
    };
    let (publisher, stream, admission, session_ended, is_private) =
        build_watch_plan(&node, id, &clock, &probe, session);
    if is_private && admission_proof.is_none() {
        return Err(WatchError::IdentityRequired(*id));
    }
    probe(
        "watch.session_selected",
        Some(if is_private { "private" } else { "public" }.to_string()),
    );
    // Stage 15.2: a proof is signed only for a session whose durable record says it is
    // private. A public session never checks one, so signing for it would only add a
    // conductor round trip (and a way for a signing failure to break a public watch);
    // the publisher, not this decision, is what enforces privacy.
    let admission_proof = if is_private { admission_proof } else { None };
    let result: Result<PlayEnd, AvReconnectError> = async {
        probe("watch.connect_started", None);
        let with_sound = sound.is_some();
        let connect = async {
            if with_sound {
                EncodedVideoHalf::connect_live_admitted_with_sound(
                    node,
                    publisher,
                    stream,
                    policy,
                    clock,
                    admission,
                    admission_proof,
                )
                .await
            } else {
                EncodedVideoHalf::connect_live_admitted_with_proof(
                    node,
                    publisher,
                    stream,
                    policy,
                    clock,
                    admission,
                    admission_proof,
                )
                .await
            }
        };
        let half_opt = tokio::select! {
            biased;
            _ = &mut stop => None,
            connected = connect => Some(connected?),
        };
        let Some(mut half) = half_opt else {
            return Ok(PlayEnd::Stopped);
        };
        on_connected(half.state_watch());
        match sound {
            Some(sound) => half.play_encoded_with_sound(sink, sound, stop).await,
            None => half.play_encoded(sink, stop).await,
        }
    }
    .await;
    classify_watch_result(result, id, &session_ended)
}

/// The wall clock as a [`Clock`].
pub fn system_clock() -> Clock {
    Arc::new(now_ms)
}

/// What a viewer has received so far. Local, in-process observation only: it is never
/// stored, sent or published anywhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// Pictures presented (all epochs).
    pub pictures: u64,
    /// The current media epoch: 0 at first, +1 after each reconnect.
    pub epoch: u32,
    pub width: usize,
    pub height: usize,
}

/// A [`VideoSink`] wrapper that reports [`Progress`] to `report` at most once per `every`
/// while pictures are arriving (so silence means no media, not just an established
/// session), and immediately when a new epoch starts. Everything else passes straight
/// through to the wrapped sink. The cadence is wall-clock reporting only: media positions
/// never come from it.
pub struct ProgressSink<S: VideoSink> {
    inner: S,
    every: Duration,
    last: Option<std::time::Instant>,
    progress: Progress,
    report: Box<dyn FnMut(Progress) + Send>,
}

impl<S: VideoSink> ProgressSink<S> {
    pub fn new(inner: S, every: Duration, report: impl FnMut(Progress) + Send + 'static) -> Self {
        Self {
            inner,
            every,
            last: None,
            progress: Progress {
                pictures: 0,
                epoch: 0,
                width: 0,
                height: 0,
            },
            report: Box::new(report),
        }
    }

    pub fn progress(&self) -> Progress {
        self.progress
    }
}

impl<S: VideoSink> VideoSink for ProgressSink<S> {
    fn epoch_started(&mut self, epoch: u32) {
        self.inner.epoch_started(epoch);
        self.progress.epoch = epoch;
        (self.report)(self.progress);
    }

    fn present(&mut self, frame: holochain_moq_playback::PlayableVideo) {
        self.progress.pictures += 1;
        self.progress.width = frame.picture.width;
        self.progress.height = frame.picture.height;
        self.inner.present(frame);
        let now = std::time::Instant::now();
        if self
            .last
            .map_or(true, |t| now.duration_since(t) >= self.every)
        {
            self.last = Some(now);
            (self.report)(self.progress);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use holochain_moq_media_timeline::MediaTime;
    use holochain_moq_playback::{MemoryVideoSink, PlayableVideo, VideoPicture};
    use std::sync::{Arc, Mutex};

    fn pic(epoch: u32) -> PlayableVideo {
        PlayableVideo {
            epoch,
            position: MediaTime::from_micros(0),
            picture: VideoPicture {
                width: 4,
                height: 2,
                luma: vec![0; 8],
            },
        }
    }

    #[test]
    fn every_session_has_its_own_namespace() {
        let id = |n| SessionId(uuid::Uuid::from_u128(n));
        assert_eq!(
            session_namespace(&id(1)),
            "screenshare/00000000-0000-0000-0000-000000000001"
        );
        assert_ne!(session_namespace(&id(1)), session_namespace(&id(2)));
    }

    #[test]
    fn progress_counts_pictures_tracks_the_epoch_and_forwards_everything() {
        let seen = Arc::new(Mutex::new(vec![]));
        let inner = MemoryVideoSink::default();
        let view = inner.clone();
        let log = seen.clone();
        // A zero interval reports every picture, so the test needs no clock.
        let mut sink =
            ProgressSink::new(inner, Duration::ZERO, move |p| log.lock().unwrap().push(p));
        sink.present(pic(0));
        sink.present(pic(0));
        sink.epoch_started(1);
        sink.present(pic(1));
        let p = |pictures, epoch| Progress {
            pictures,
            epoch,
            width: 4,
            height: 2,
        };
        assert_eq!(
            *seen.lock().unwrap(),
            vec![
                p(1, 0),
                p(2, 0),
                Progress {
                    pictures: 2,
                    epoch: 1,
                    width: 4,
                    height: 2
                },
                p(3, 1)
            ]
        );
        assert_eq!(sink.progress(), p(3, 1));
        assert_eq!(
            view.events().len(),
            4,
            "every picture and the epoch boundary reach the sink"
        );
    }

    #[test]
    fn progress_is_rate_limited_and_silent_without_pictures() {
        let seen = Arc::new(Mutex::new(0usize));
        let log = seen.clone();
        let mut sink = ProgressSink::new(
            MemoryVideoSink::default(),
            Duration::from_secs(3600),
            move |_| *log.lock().unwrap() += 1,
        );
        assert_eq!(
            *seen.lock().unwrap(),
            0,
            "nothing is reported before media arrives"
        );
        for _ in 0..50 {
            sink.present(pic(0));
        }
        assert_eq!(
            *seen.lock().unwrap(),
            1,
            "only the first picture within the interval is reported"
        );
        assert_eq!(sink.progress().pictures, 50);
    }
}
