//! [`MoqLivePublication`]: one live source, many subscribers, bounded history.
//!
//! ```text
//!                       ┌── session A ──▶ subscriber A
//! source ─▶ publication ┼── session B ──▶ subscriber B      (one shared MoQ track)
//!  (once)               └── session C ──▶ subscriber C
//! ```
//!
//! # Ownership
//!
//! * The **publication handle** owns the one MoQ track (`TracksWriter` +
//!   `SubgroupsWriter`) and is the only thing that writes to it. Whoever
//!   drives it (e.g. `publish_frames`) generates each object once.
//! * A background **accept task** owns the QUIC server and one task per
//!   subscriber session. Each session task holds only a *reader* clone of
//!   the shared track, so sessions come and go without touching the writer,
//!   and one session failing ends only that session's task.
//! * Dropping the handle finishes the track gracefully: no new sessions are
//!   accepted, subscribers observe a clean end of stream, and existing
//!   sessions stay up until the peers close them. [`MoqLivePublication::abort`]
//!   instead tears every session down (subscribers see a lost connection).
//!
//! # History and slow subscribers
//!
//! Every object is written as its own MoQ group/subgroup. moq-transport keeps
//! only the *latest* subgroup of a track and each session's reader is handed
//! that latest one whenever it asks for the next, so:
//!
//! * a late subscriber receives at most the most recent object, then live
//!   objects - never a replay from the start;
//! * a subscriber that cannot keep up skips to the newest object; skipped
//!   objects are dropped, not queued (order stays monotonic, gaps are
//!   possible);
//! * the publisher never waits on any subscriber, and holds one object of
//!   history however long the publication lives, plus what the limits in
//!   `viewer_track` allow each slow viewer. A viewer that takes
//!   nothing, or far too little, is disconnected (retryable).
//!
//! # Several tracks
//!
//! [`MoqLivePublication::bind_with_tracks`] adds tracks to the same connection, e.g. sound beside
//! video. The publication itself writes the primary track, and each added track has a
//! [`TrackHandle`], so that different tasks can write them. Admission, expiry and revocation belong
//! to the connection and therefore cover every track. Only the primary track has keyframe recovery.
//!
//! (`MoqPublishNode`, by contrast, puts every object in one subgroup that
//! moq-transport caches in full - the Phase 1 hello-stream ordering model.)

use crate::{
    access::AccessControl,
    admission::{admit_v2, looks_like_proof, Refusal, RefusalReason, PROOF_V2_LEN},
    media::{MediaObject, MediaPublication},
    quic_transport::{self, PreAdmissionLimits, ServerEndpoint, TransportCountersHandle},
    recovery::{decode_request, KeyframeRequests, CONTROL_NAMESPACE, CONTROL_TRACK},
    stats::{PublicationStats, PublishCounters},
    transport::Publication,
    viewer_track::{self, ViewerCounters, ViewerLimits},
};
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use bytes::Bytes;
use moq_transport::{
    coding::TrackNamespace,
    serve::{
        self, Subgroup, SubgroupReader, SubgroupWriter, SubgroupsReader, SubgroupsWriter,
        TrackReader, TrackReaderMode, TracksReader, TracksWriter,
    },
    session::{PublishedNamespace, Subscribe, Subscriber},
};
use std::{
    net::SocketAddr,
    path::Path,
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex,
    },
};
use tokio::{sync::oneshot, task::JoinHandle, task::JoinSet};

// # Access control (Admission v2)
//
// A publication is *public* (no [`AccessControl`], or one whose policy is `Public`) or *private*.
// Access is decided by the shared [`AccessControl`] registry, not by a closure read once per
// connection, so changing the policy ([`AccessControl::set_policy`]) affects **connected** viewers
// too: removed agents are closed with `0x4144 hm-admission/revoked`, and a public->private change
// closes the public viewers with `0x4147 hm-admission/policy-changed` (retryable). Private->public
// keeps admitted sessions. See `crate::access` and `crate::admission`.
//
// Per-session state machine (spec R7), fail closed, bounded by one deadline measured from the
// QUIC `Incoming` (`AcceptedSession::deadline`):
//
//   ACCEPTED -> MOQ_SETUP -> public:  admit pool slot, register PublicViewer -> SERVING
//                            private: AWAIT_PROOF -> VERIFY -> REGISTER(Admitted) + admit pool slot
//                                     -> SERVING
//   any failure or the deadline -> REFUSED -> CLOSED
//
// Nothing media-related (`publish_namespace`, the cached group, audio/video/recovery control, the
// keyframe hub) is reachable for a private session before REGISTER succeeded. A *public* session
// reaches `publish_namespace` exactly as before: no proof, no extra latency, and no control-track
// read before it.

/// The most tracks one connection carries, the primary one included.
pub const MAX_TRACKS: usize = 4;

/// A track published beside the primary one (see [`MoqLivePublication::bind_with_tracks`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackSpec {
    pub name: String,
    /// When the link cannot carry everything, tracks with a higher value are sent first. The
    /// primary track has 0.
    pub priority: u8,
}

/// The writing half of one track.
struct LiveTrack {
    subgroups: SubgroupsWriter,
    // The open group for `send_object` (dropped, i.e. closed, when the next
    // group begins): (group number, its writer).
    current: Option<(u64, SubgroupWriter)>,
    priority: u8,
    counters: Arc<PublishCounters>,
}

impl LiveTrack {
    fn send(&mut self, payload: Bytes) -> Result<()> {
        self.current = None;
        let mut subgroup = self
            .subgroups
            .append(self.priority)
            .context("failed to open a MoQ subgroup")?;
        let len = payload.len();
        subgroup.write(payload).context("failed to write object")?;
        self.counters.record(len);
        Ok(())
    }

    fn send_object(&mut self, object: &MediaObject) -> Result<()> {
        match &self.current {
            Some((group, _)) if object.group < *group => {
                anyhow::bail!(
                    "group {} is older than the open group {group}",
                    object.group
                )
            }
            Some((group, _)) if object.group == *group => {}
            _ => {
                // Close the previous group first, then open the new one.
                self.current = None;
                let writer = self
                    .subgroups
                    .create(Subgroup {
                        group_id: object.group,
                        subgroup_id: 0,
                        priority: self.priority,
                    })
                    .context("failed to open a MoQ group")?;
                self.current = Some((object.group, writer));
            }
        }
        let (_, writer) = self.current.as_mut().expect("group open");
        let encoded = object.encode();
        let len = encoded.len();
        writer.write(encoded).context("failed to write object")?;
        self.counters.record(len);
        Ok(())
    }
}

/// An added track, shared by its [`TrackHandle`] and the publication, which ends it with itself.
type SharedTrack = Arc<Mutex<Option<LiveTrack>>>;

/// Writes one track added with [`MoqLivePublication::bind_with_tracks`]. The same rules as for the
/// primary track apply: sending never waits for a viewer, and only the newest group is kept, so
/// objects sent in a burst can be lost.
///
/// Dropping it ends this track alone (viewers see a clean end). When the publication ends, so does
/// the track, and sending fails.
pub struct TrackHandle(SharedTrack);

impl TrackHandle {
    fn with<T>(&self, f: impl FnOnce(&mut LiveTrack) -> Result<T>) -> Result<T> {
        f(self
            .0
            .lock()
            .unwrap()
            .as_mut()
            .context("the publication has ended")?)
    }
}

impl Drop for TrackHandle {
    fn drop(&mut self) {
        if let Ok(mut track) = self.0.lock() {
            *track = None;
        }
    }
}

#[async_trait]
impl Publication for TrackHandle {
    /// See [`MoqLivePublication::send`](Publication::send).
    async fn send(&mut self, payload: Bytes) -> Result<()> {
        self.with(|track| track.send(payload))
    }
}

#[async_trait]
impl MediaPublication for TrackHandle {
    /// See [`MoqLivePublication::send_object`](MediaPublication::send_object).
    async fn send_object(&mut self, object: &MediaObject) -> Result<()> {
        self.with(|track| track.send_object(object))
    }
}

/// The publication's side of the added tracks: ends them when it is dropped.
struct AddedTracks(Vec<SharedTrack>);

impl Drop for AddedTracks {
    fn drop(&mut self) {
        for track in &self.0 {
            if let Ok(mut track) = track.lock() {
                *track = None;
            }
        }
    }
}

pub struct MoqLivePublication {
    local_addr: SocketAddr,
    primary: LiveTrack,
    added: AddedTracks,
    // Kept alive for the life of the handle: dropping the writer closes the
    // track for every subscriber, and a reader clone keeps the track open
    // while there are zero subscribers.
    _tracks_writer: TracksWriter,
    _tracks_reader: TracksReader,
    sessions: Arc<AtomicUsize>,
    accepted_total: Arc<AtomicU64>,
    transport: TransportCountersHandle,
    viewers: Arc<ViewerCounters>,
    keyframe_requests: KeyframeRequests,
    access: Option<AccessControl>,
    accept_task: JoinHandle<()>,
    // Control channel to the accept task. Dropping it (or `finish`) means
    // "stop accepting, wind down gracefully"; `abort` sends an ack channel
    // and waits for every session to be cancelled.
    control: oneshot::Sender<oneshot::Sender<()>>,
}

impl MoqLivePublication {
    /// Bind and start accepting subscriber sessions immediately. Objects are
    /// published on `track` under `namespace`.
    pub fn bind(
        addr: SocketAddr,
        cert_path: &Path,
        key_path: &Path,
        namespace: &str,
        track: &str,
    ) -> Result<Self> {
        Self::bind_with_recovery(
            addr,
            cert_path,
            key_path,
            namespace,
            track,
            KeyframeRequests::default(),
        )
    }

    /// Like [`bind`](Self::bind), restricted by `access` (spec Admission v2): while its policy is
    /// `Private`, a connecting session must present a valid v2 admission proof, verified and
    /// registered before this publication's media namespace or keyframe-request hub become
    /// reachable to it. The same `access` handle changes the policy later
    /// ([`AccessControl::set_policy`]), including for sessions that are already connected.
    pub fn bind_with_access_control(
        addr: SocketAddr,
        cert_path: &Path,
        key_path: &Path,
        namespace: &str,
        track: &str,
        keyframe_requests: KeyframeRequests,
        access: AccessControl,
    ) -> Result<Self> {
        Self::bind_configured(
            addr,
            cert_path,
            key_path,
            namespace,
            track,
            keyframe_requests,
            Some(access),
            PreAdmissionLimits {
                max_admitted_sessions: MAX_SUBSCRIBER_SESSIONS,
                ..PreAdmissionLimits::default()
            },
        )
    }

    /// Like [`bind`](Self::bind), with an explicit keyframe-request hub (so the
    /// coalescing/throttling policy is configurable). Hand the same hub to the
    /// encoder that feeds this publication.
    pub fn bind_with_recovery(
        addr: SocketAddr,
        cert_path: &Path,
        key_path: &Path,
        namespace: &str,
        track: &str,
        keyframe_requests: KeyframeRequests,
    ) -> Result<Self> {
        Self::bind_configured(
            addr,
            cert_path,
            key_path,
            namespace,
            track,
            keyframe_requests,
            None,
            PreAdmissionLimits {
                max_admitted_sessions: MAX_SUBSCRIBER_SESSIONS,
                ..PreAdmissionLimits::default()
            },
        )
    }

    /// Like [`bind`](Self::bind), with an explicit ceiling on concurrently
    /// connected subscriber sessions (see [`MAX_SUBSCRIBER_SESSIONS`]).
    pub fn bind_with_max_sessions(
        addr: SocketAddr,
        cert_path: &Path,
        key_path: &Path,
        namespace: &str,
        track: &str,
        max_sessions: usize,
    ) -> Result<Self> {
        Self::bind_configured(
            addr,
            cert_path,
            key_path,
            namespace,
            track,
            KeyframeRequests::default(),
            None,
            PreAdmissionLimits {
                max_admitted_sessions: max_sessions,
                ..PreAdmissionLimits::default()
            },
        )
    }

    /// The fully explicit constructor: optional access control and the transport's bounded
    /// pre-admission limits (deadlines, pools, per-source caps; `max_admitted_sessions` is this
    /// publication's concurrent session ceiling). Every other `bind*` constructor is a thin
    /// wrapper over this one.
    #[allow(clippy::too_many_arguments)]
    pub fn bind_configured(
        addr: SocketAddr,
        cert_path: &Path,
        key_path: &Path,
        namespace: &str,
        track: &str,
        keyframe_requests: KeyframeRequests,
        access: Option<AccessControl>,
        limits: PreAdmissionLimits,
    ) -> Result<Self> {
        let (publication, _) = Self::bind_with_tracks(
            addr,
            cert_path,
            key_path,
            namespace,
            track,
            &[],
            keyframe_requests,
            access,
            limits,
        )?;
        Ok(publication)
    }

    /// Like [`bind_configured`](Self::bind_configured), with tracks beside the primary one on the
    /// same connections. Returns one [`TrackHandle`] for each entry of `added`, in that order. All
    /// names must differ, and there can be at most [`MAX_TRACKS`] in total. Every track exists
    /// before the first viewer is accepted; none can be added later. The limits on what a slow
    /// viewer can make the publisher keep (`viewer_track`) apply to each track.
    #[allow(clippy::too_many_arguments)]
    pub fn bind_with_tracks(
        addr: SocketAddr,
        cert_path: &Path,
        key_path: &Path,
        namespace: &str,
        track: &str,
        added: &[TrackSpec],
        keyframe_requests: KeyframeRequests,
        access: Option<AccessControl>,
        limits: PreAdmissionLimits,
    ) -> Result<(Self, Vec<TrackHandle>)> {
        let names: Vec<&str> = std::iter::once(track)
            .chain(added.iter().map(|t| t.name.as_str()))
            .collect();
        check_track_names(&names)?;
        let max_sessions = limits.max_admitted_sessions;
        let mut server = ServerEndpoint::bind(addr, cert_path, key_path, limits)
            .context("creating QUIC endpoint")?;
        let local_addr = server.local_addr();

        let (mut tracks_writer, _tracks_request, tracks_reader) = serve::Tracks {
            namespace: TrackNamespace::from_utf8_path(namespace),
        }
        .produce();
        let mut live_tracks = Vec::with_capacity(names.len());
        let mut create = |name: &str, priority: u8| -> Result<LiveTrack> {
            let subgroups = tracks_writer
                .create(name)
                .context("failed to create the track")?
                .subgroups()
                .context("track already claimed")?;
            live_tracks.push(
                tracks_reader
                    .clone()
                    .get_track_reader(&TrackNamespace::from_utf8_path(namespace), name)
                    .context("the new track is missing")?,
            );
            Ok(LiveTrack {
                subgroups,
                current: None,
                priority,
                counters: Arc::new(PublishCounters::default()),
            })
        };
        let primary = create(track, 0)?;
        let added = added
            .iter()
            .map(|t| Ok(Arc::new(Mutex::new(Some(create(&t.name, t.priority)?)))))
            .collect::<Result<Vec<SharedTrack>>>()?;
        let handles = added.iter().cloned().map(TrackHandle).collect();

        let sessions = Arc::new(AtomicUsize::new(0));
        let accepted_total = Arc::new(AtomicU64::new(0));
        // This publication's scope: a renewal may only replace a session of the SAME publication,
        // never the audio/video sibling that shares the registry.
        let scope = NEXT_SCOPE.fetch_add(1, Ordering::SeqCst);
        let transport = server.counters_handle();
        let (control, mut control_rx) = oneshot::channel::<oneshot::Sender<()>>();
        let viewers = Arc::new(ViewerCounters::default());
        let task_viewers = viewers.clone();
        let hub = keyframe_requests.clone();
        let accept_sessions = sessions.clone();
        let task_accepted = accepted_total.clone();
        let task_access = access.clone();
        let accept_task = tokio::spawn(async move {
            let mut tasks: JoinSet<()> = JoinSet::new();
            loop {
                tokio::select! {
                    ctl = &mut control_rx => {
                        if let Ok(ack) = ctl {
                            // Abort: cancel every session and wait until each
                            // is really gone before acknowledging.
                            tasks.abort_all();
                            while tasks.join_next().await.is_some() {}
                            let _ = ack.send(());
                            return;
                        }
                        break; // handle dropped: graceful wind-down
                    }
                    accepted = server.accept() => {
                        let Some(accepted) = accepted else { break };
                        let quic_transport::AcceptedSession {
                            session,
                            transport,
                            binding,
                            remote,
                            conn_seq,
                            deadline,
                            closer,
                            permit,
                        } = accepted;
                        // A session costs a task and its buffers for as long as it
                        // lasts: past the ceiling a new connection is closed at once
                        // (the peer sees a failed connection), and a slot is free again
                        // as soon as a session ends.
                        if accept_sessions.load(Ordering::SeqCst) >= max_sessions {
                            // `debug`, not `warn`: a peer can trigger this as often as it can connect, and it must
                            // not be able to grow the log without bound.
                            tracing::debug!(peer = %remote, max_sessions, "session limit reached; refusing a connection");
                            closer.close(quic_transport::OVERLOAD_CODE, quic_transport::OVERLOAD_REASON);
                            drop(session);
                            continue;
                        }
                        tracing::debug!(peer = %remote, "accepted QUIC connection");
                        let ctx = SessionCtx {
                            session,
                            transport,
                            binding,
                            conn_seq,
                            remote,
                            scope,
                            deadline,
                            closer,
                            permit,
                            live_tracks: live_tracks.clone(),
                            viewers: task_viewers.clone(),
                            hub: hub.clone(),
                            access: task_access.clone(),
                        };
                        task_accepted.fetch_add(1, Ordering::SeqCst);
                        let guard = SessionGuard::new(accept_sessions.clone());
                        tasks.spawn(async move {
                            let _guard = guard;
                            if let Err(err) = serve_session(ctx).await {
                                tracing::debug!(?err, "subscriber session ended with an error");
                            }
                        });
                    }
                    Some(_) = tasks.join_next(), if !tasks.is_empty() => {}
                }
            }
            // Finished: accept no more. The track has ended, so each session
            // is told (PUBLISH_DONE) and given `SESSION_DRAIN` to deliver that
            // and any in-flight objects; after that the remaining sessions are
            // closed, so an end never leaves connections open indefinitely.
            let _ = tokio::time::timeout(SESSION_DRAIN, async {
                while tasks.join_next().await.is_some() {}
            })
            .await;
            tasks.abort_all();
            while tasks.join_next().await.is_some() {}
        });

        let publication = Self {
            local_addr,
            primary,
            added: AddedTracks(added),
            _tracks_writer: tracks_writer,
            _tracks_reader: tracks_reader,
            sessions,
            accepted_total,
            transport,
            viewers,
            keyframe_requests,
            access,
            accept_task,
            control,
        };
        Ok((publication, handles))
    }

    /// The access registry this publication enforces, if it was bound with one.
    pub fn access_control(&self) -> Option<AccessControl> {
        self.access.clone()
    }

    /// The address subscribers should dial.
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// The hub through which subscribers' keyframe requests arrive; give it to
    /// the encoder (`Av1Source::with_keyframe_requests`).
    pub fn keyframe_requests(&self) -> KeyframeRequests {
        self.keyframe_requests.clone()
    }

    /// A cheap, cloneable view of the publication's connection state that
    /// stays usable while the handle itself is being driven elsewhere.
    pub fn stats(&self) -> LiveStats {
        LiveStats {
            sessions: self.sessions.clone(),
            accepted_total: self.accepted_total.clone(),
            transport: self.transport.clone(),
            counters: self.primary.counters.clone(),
            viewers: self.viewers.clone(),
        }
    }

    /// End the publication gracefully. `linger` is how long in-flight
    /// objects get to reach subscribers *before* the end of the track is
    /// signalled (objects are ephemeral and delivered on independent QUIC
    /// streams, so the end signal can otherwise overtake the last one).
    ///
    /// Contract: after `finish(linger)`, every subscriber that was connected
    /// and keeping up observes a clean end (`recv() -> Ok(None)`), and each
    /// object accepted by `send` has reached it provided it needed less than
    /// `linger` to arrive (loopback: a few ms). Subscribers that were behind
    /// may have skipped objects, as always. `finish` does not return until the
    /// graceful wind-down has actually run its course: every session has been
    /// given `SESSION_DRAIN` to receive the end and any in-flight objects and
    /// is then closed (`stats().session_count()` is 0 by the time this
    /// returns), so a caller that exits right after `finish` cannot cut that
    /// drain short. Plain `drop` ends the track the same way but without the
    /// linger (so the final in-flight object(s) can be lost) and without
    /// waiting for the drain to finish before the `MoqLivePublication` value
    /// itself is gone - the drain still runs, just detached.
    pub async fn finish(self, linger: std::time::Duration) {
        tokio::time::sleep(linger).await;
        // Everything but `accept_task` must be dropped *before* we await it, not
        // merely left unnamed in a `let Self { accept_task, .. } = self;`
        // pattern: fields a `..` rest-pattern doesn't bind are still governed by
        // the enclosing block's normal (lexical) drop order, so they would stay
        // alive until `finish` itself returns - exactly what we're waiting on,
        // a deadlock. Naming and dropping them explicitly, first, is what
        // actually signals the accept task: dropping `control` is what tells it
        // to wind down gracefully (its `ctl = &mut control_rx` branch), and
        // dropping `_tracks_writer` ends the track.
        let Self {
            local_addr: _,
            primary,
            added,
            _tracks_writer,
            _tracks_reader,
            sessions: _,
            accepted_total: _,
            transport: _,
            viewers: _,
            keyframe_requests: _,
            access: _,
            accept_task,
            control,
        } = self;
        drop((control, primary, added, _tracks_writer, _tracks_reader));
        // The task already self-bounds its wind-down with `SESSION_DRAIN` and
        // `abort_all`, so awaiting it here adds no new timeout of its own - it
        // turns "the drain runs eventually, detached" into "the drain has run
        // by the time `finish` returns".
        let _ = accept_task.await;
    }

    /// Tear the QUIC server and every subscriber session down, without
    /// finishing the track: subscribers see a lost connection (`Err`), never
    /// a clean end. Completes once every session task is gone (the writers are
    /// dropped only afterwards, so no end-of-track signal can race the abort).
    pub async fn abort(self) {
        let Self {
            primary,
            added,
            _tracks_writer,
            _tracks_reader,
            control,
            accept_task,
            ..
        } = self;
        let (ack_tx, ack_rx) = oneshot::channel();
        if control.send(ack_tx).is_ok() {
            let _ = ack_rx.await;
        }
        accept_task.abort();
        drop((primary, added, _tracks_writer, _tracks_reader));
    }
}

/// One to [`MAX_TRACKS`] different names, for either side of a connection.
pub(crate) fn check_track_names(names: &[&str]) -> Result<()> {
    if names.is_empty() || names.len() > MAX_TRACKS {
        bail!(
            "a connection carries 1 to {MAX_TRACKS} tracks, not {}",
            names.len()
        );
    }
    for (i, name) in names.iter().enumerate() {
        if names[..i].contains(name) {
            bail!("track '{name}' is listed twice");
        }
    }
    Ok(())
}

/// Process-wide source of publication scope ids (see `AccessControl::register_admitted`).
static NEXT_SCOPE: AtomicU64 = AtomicU64::new(1);

/// The most subscriber sessions one publication serves at the same time. Each
/// session holds a task and its buffers until it ends, and a peer can open
/// connections without limit, so a ceiling is needed; this one is a safety limit
/// far above any real fan-out in this direct peer-to-peer design, not a tuning knob.
pub const MAX_SUBSCRIBER_SESSIONS: usize = 1024;

/// How long, after a publication ends, its sessions are kept to deliver the
/// end-of-track signal before being closed.
const SESSION_DRAIN: std::time::Duration = std::time::Duration::from_millis(500);

/// Read-only connection statistics for a [`MoqLivePublication`].
#[derive(Clone)]
pub struct LiveStats {
    sessions: Arc<AtomicUsize>,
    accepted_total: Arc<AtomicU64>,
    transport: TransportCountersHandle,
    counters: Arc<PublishCounters>,
    viewers: Arc<ViewerCounters>,
}

impl LiveStats {
    /// Sessions accepted over the publication's whole life (cumulative; a session counts when it
    /// passed the transport's limits and got a session task, whatever happened to it afterwards).
    pub fn accepted_total(&self) -> u64 {
        self.accepted_total.load(Ordering::SeqCst)
    }

    /// The transport's refusal counters (pool, per-source, reserve ...) for this publication.
    pub fn transport_counters(&self) -> &crate::quic_transport::TransportCounters {
        self.transport.get()
    }

    /// Subscriber sessions currently connected (a session may not have
    /// subscribed to the track yet).
    pub fn session_count(&self) -> usize {
        self.sessions.load(Ordering::SeqCst)
    }

    /// Objects handed to the primary track so far (cumulative; see
    /// [`crate::stats::PublicationStats`]).
    pub fn objects_published(&self) -> u64 {
        self.counters.objects()
    }

    /// Bytes of those objects as written to MoQ (cumulative).
    pub fn bytes_published(&self) -> u64 {
        self.counters.bytes()
    }

    /// Groups that were not handed to a viewer because too much was already waiting for it, summed
    /// over all viewers (cumulative).
    pub fn groups_skipped(&self) -> u64 {
        self.viewers.groups_skipped.load(Ordering::Relaxed)
    }

    /// Connections closed because the viewer did not take the stream (cumulative).
    pub fn stalled_viewers(&self) -> u64 {
        self.viewers.stalled.load(Ordering::Relaxed)
    }

    /// All publication statistics together.
    pub fn snapshot(&self) -> PublicationStats {
        PublicationStats {
            sessions: self.session_count(),
            objects_published: self.objects_published(),
            bytes_published: self.bytes_published(),
        }
    }
}

struct SessionGuard(Arc<AtomicUsize>);
impl SessionGuard {
    fn new(count: Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(count)
    }
}
impl Drop for SessionGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[async_trait]
impl Publication for MoqLivePublication {
    /// Publish one object to every current subscriber. Never blocks on a
    /// subscriber. Each object is its own group, so the publication retains
    /// only the latest one (see the module docs).
    async fn send(&mut self, payload: Bytes) -> Result<()> {
        self.primary.send(payload)
    }
}

#[async_trait]
impl MediaPublication for MoqLivePublication {
    /// Publish one media object. Each media group is one MoQ group (one
    /// subgroup, one QUIC stream): the first object of a new group opens it and
    /// closes the previous one. moq-transport keeps only the latest group, so
    /// the publication retains at most the current group's objects, and a late
    /// subscriber is served that group from its first object. Don't mix with
    /// [`Publication::send`] (which makes every object its own group).
    async fn send_object(&mut self, object: &MediaObject) -> Result<()> {
        self.primary.send_object(object)
    }
}

/// How many times to retry subscribing to a subscriber's control track (it may
/// not have announced it yet) and how long to wait between tries.
const CONTROL_SUBSCRIBE_ATTEMPTS: u32 = 40;
const CONTROL_SUBSCRIBE_RETRY: std::time::Duration = std::time::Duration::from_millis(50);

/// How long a close is given to reach the peer before the session task drops the connection.
const CLOSE_FLUSH: std::time::Duration = std::time::Duration::from_millis(500);

/// Everything one session task needs, moved out of the accept loop.
struct SessionCtx {
    session: web_transport::Session,
    transport: quic_transport::TransportMode,
    binding: quic_transport::ChannelBinding,
    conn_seq: u64,
    remote: SocketAddr,
    scope: u64,
    deadline: tokio::time::Instant,
    closer: quic_transport::SessionCloser,
    permit: quic_transport::PreAdmissionPermit,
    live_tracks: Vec<TrackReader>,
    viewers: Arc<ViewerCounters>,
    hub: KeyframeRequests,
    access: Option<AccessControl>,
}

/// The viewer left a group of some track waiting for too long.
#[derive(Debug, thiserror::Error)]
#[error("the viewer did not take the stream")]
struct ViewerStalled;

/// Close the session with a fixed code/reason and give the close a moment to reach the peer.
async fn refuse(
    closer: &quic_transport::SessionCloser,
    waiter: &web_transport::Session,
    refusal: Refusal,
) {
    // Close and return AT ONCE: the caller leaves its select (dropping `session.run()`, which
    // stops reading the peer) and only then waits for the close to flush (`flush_close`).
    let _ = waiter;
    closer.close(refusal.close_code(), refusal.close_reason());
}

/// Give a close a moment to reach the peer, after the session's reading has been dropped.
async fn flush_close(waiter: &web_transport::Session) {
    let _ = tokio::time::timeout(CLOSE_FLUSH, waiter.closed()).await;
}

/// The whole life of one accepted connection (spec R7). See the access-control comment at the top
/// of this file for the state machine.
async fn serve_session(ctx: SessionCtx) -> Result<()> {
    let SessionCtx {
        session,
        transport,
        binding,
        conn_seq,
        remote,
        scope,
        deadline,
        closer,
        permit,
        live_tracks,
        viewers,
        hub,
        access,
    } = ctx;
    // Only used to let a close reach the peer (`closed()`); the closer closes the same connection.
    let waiter = session.clone();

    // MOQ_SETUP, bounded by the admission deadline (`Session::accept` has no timeout of its own).
    // `accept_moq` adds the SETUP bound (`MOQ_SETUP_TIMEOUT`, closing 0x4146 itself) and the
    // reduced pre-admission request-id limit; the admission deadline stays the outer bound.
    let accepted = tokio::time::timeout_at(
        deadline,
        quic_transport::accept_moq(
            session,
            transport,
            &closer,
            quic_transport::MOQ_SETUP_TIMEOUT,
        ),
    )
    .await;
    let (moq_session, publisher, subscriber) = match accepted {
        Ok(r) => r.context("MoQT session handshake failed")?,
        Err(_) => {
            refuse(&closer, &waiter, Refusal::Deadline).await;
            bail!("admission deadline exceeded during MoQT setup");
        }
    };
    let mut publisher = publisher.context("no publisher role")?;

    // Racing admission AND serving against `session.run()` (rather than each phase separately) is
    // what lets `session` (moved into `run()`) be used exactly once.
    let work = async {
        let mut subscriber = subscriber;
        // Held until the session ends: unregisters on drop; releases the admitted pool slot.
        let _registered;
        let _admitted;
        let mut control: Option<ControlTrack> = None;
        // Set at REGISTER for a PRIVATE session only: when the admission age elapses the session
        // is closed `0x4145` (public sessions have no age).
        let mut admission_age: Option<std::time::Duration> = None;

        match &access {
            // No access control at all: the pre-v2 public path (no registry, no proof).
            None => {
                _registered = None;
                _admitted = match permit.admit() {
                    Ok(p) => p,
                    Err(quic_transport::Overload) => {
                        refuse(&closer, &waiter, Refusal::Overload).await;
                        bail!("admitted pool exhausted");
                    }
                };
            }
            Some(ac) if ac.is_public() => {
                _admitted = match permit.admit() {
                    Ok(p) => p,
                    Err(quic_transport::Overload) => {
                        refuse(&closer, &waiter, Refusal::Overload).await;
                        bail!("admitted pool exhausted");
                    }
                };
                match ac.register_public(conn_seq, Arc::new(closer.clone())) {
                    Ok(r) => _registered = Some(r),
                    Err(refusal) => {
                        refuse(&closer, &waiter, refusal).await;
                        bail!("access policy changed before the session was registered");
                    }
                }
            }
            Some(ac) => {
                // AWAIT_PROOF -> VERIFY, entirely before REGISTER, all inside the deadline.
                let Some(sub) = subscriber.as_mut() else {
                    refuse(
                        &closer,
                        &waiter,
                        Refusal::Admission(RefusalReason::InvalidProof),
                    )
                    .await;
                    bail!("no subscriber role offered: cannot receive an admission proof");
                };
                let first = tokio::time::timeout_at(deadline, async {
                    let mut ct = open_control(sub).await?;
                    let object = ct.first_proof(PROOF_V2_LEN).await?;
                    Ok::<_, anyhow::Error>((ct, object))
                })
                .await;
                let (ct, object) = match first {
                    Err(_) => {
                        refuse(&closer, &waiter, Refusal::Deadline).await;
                        bail!("admission deadline exceeded while waiting for the proof");
                    }
                    Ok(Err(err)) => {
                        refuse(
                            &closer,
                            &waiter,
                            Refusal::Admission(RefusalReason::InvalidProof),
                        )
                        .await;
                        return Err(err.context("no admission proof"));
                    }
                    Ok(Ok(v)) => v,
                };
                // Cryptographic verification runs OUTSIDE the registry lock.
                let agent = match admit_v2(&object, ac.session_id(), &binding) {
                    Ok(agent) => agent,
                    Err(reason) => {
                        refuse(&closer, &waiter, Refusal::Admission(reason)).await;
                        bail!(
                            "admission refused: {}",
                            reason.token().unwrap_or("unspecified")
                        );
                    }
                };
                // A connection that was cancelled (closed by anyone) or whose admission deadline
                // passed while we were verifying must NEVER be registered afterwards: a slow
                // signer or a late proof cannot revive it.
                if closer.is_closing() {
                    bail!("session was closed before it could be registered");
                }
                if tokio::time::Instant::now() >= deadline {
                    refuse(&closer, &waiter, Refusal::Deadline).await;
                    bail!("admission deadline passed before the session was registered");
                }
                // REGISTER re-checks the CURRENT policy under the lock.
                let reg = match ac.register_admitted(
                    conn_seq,
                    agent,
                    Arc::new(closer.clone()),
                    Some(remote.ip()),
                    scope,
                ) {
                    Ok(r) => r,
                    Err(refusal) => {
                        refuse(&closer, &waiter, refusal).await;
                        bail!("admission refused at registration");
                    }
                };
                // Convert the pre-admission slot to an admitted one at REGISTER. A renewal of a
                // still-registered same-source session is not a newcomer for the transport's
                // first-session reserve (make-before-break must not be refused by it AFTER the
                // viewer already signed).
                let admitted = if reg.is_renewal() {
                    permit.admit_renewal()
                } else {
                    permit.admit()
                };
                _admitted = match admitted {
                    Ok(p) => p,
                    Err(quic_transport::Overload) => {
                        refuse(&closer, &waiter, Refusal::Overload).await;
                        bail!("admitted pool exhausted");
                    }
                };
                reg.confirm();
                _registered = Some(reg);
                control = Some(ct);
                admission_age = Some(ac.max_admission_age());
            }
        }
        // SERVING: lift the small pre-admission stream limits.
        closer.raise_stream_limits(
            quic_transport::ADMITTED_STREAMS,
            quic_transport::ADMITTED_STREAMS,
        );
        closer.raise_receive_limits();

        // This viewer's own tracks, so that it cannot make the publisher keep more than its limits.
        let (mut viewer_tracks, _, reader) = serve::Tracks {
            namespace: live_tracks[0].namespace.clone(),
        }
        .produce();
        let viewers = &viewers;
        let mut copies = Vec::with_capacity(live_tracks.len());
        for live_track in live_tracks {
            let viewer_track = viewer_tracks
                .create(live_track.name.clone())
                .context("failed to create the viewer's track")?
                .subgroups()
                .context("the viewer's track is already claimed")?;
            copies.push(async move {
                let TrackReaderMode::Subgroups(source) = live_track.mode().await? else {
                    bail!("the live track has no groups");
                };
                match viewer_track::run(source, viewer_track, ViewerLimits::default(), viewers)
                    .await?
                {
                    // The viewer is told by the end of its track.
                    viewer_track::Ended::Source => Ok(()),
                    viewer_track::Ended::Stalled => Err(ViewerStalled.into()),
                }
            });
        }
        // Resolves only with the reason to end the session.
        let copy_to_viewer = async move {
            match futures::future::try_join_all(copies).await {
                Err(err) => err,
                Ok(_) => {
                    drop(viewer_tracks);
                    std::future::pending::<anyhow::Error>().await
                }
            }
        };

        let expiry = async {
            match admission_age {
                Some(age) => tokio::time::sleep(age).await,
                None => std::future::pending::<()>().await,
            }
        };
        tokio::select! {
            biased;
            // Maximum admission age (measured from REGISTER): close, retryable with a fresh
            // proof on a new connection. The viewer side renews before this (`crate::renewal`).
            _ = expiry => {
                refuse(&closer, &waiter, Refusal::Expired).await;
                bail!("maximum admission age elapsed");
            }
            // Must stay `biased` and ahead of `publish_namespace`: when the copy yields after a
            // hand-over, that branch picks the group up before the copy can replace it.
            err = copy_to_viewer => {
                if err.is::<ViewerStalled>() {
                    // Retryable: the viewer may come back, but not with what it left waiting.
                    refuse(&closer, &waiter, Refusal::Overload).await;
                }
                return Err(err);
            }
            res = publisher.publish_namespace(reader) => res.context("failed to serve namespace"),
            // Never ends the session: a subscriber without recovery is fine.
            _ = async {
                match (control, subscriber) {
                    (Some(ct), _) => serve_control(ct, hub).await,
                    (None, Some(mut sub)) => {
                        if let Ok(ct) = open_control(&mut sub).await {
                            serve_control(ct, hub).await;
                        }
                    }
                    (None, None) => {}
                }
                std::future::pending::<()>().await
            } => unreachable!(),
        }
    };
    // `closer.close` (revocation, policy change, refusal) cancels at once: media and control
    // serving stop immediately instead of waiting for the QUIC connection to die.
    // `run` is kept ALIVE but un-polled once we leave the select: the peer stops being read (flow
    // control throttles it) yet its streams are not reset, so the close we just sent reaches it
    // as a clean application close instead of a decode error.
    let mut run = Box::pin(moq_session.run());
    let res = tokio::select! {
        res = &mut run => res.context("session error"),
        res = work => res,
        _ = closer.cancelled() => Ok(()),
    };
    if closer.is_closing() {
        flush_close(&waiter).await;
    }
    drop(run);
    res
}

/// A subscription to the peer's reverse control track, kept open from admission (private
/// sessions) into serving, so the very same track carries the proof and later keyframe requests.
struct ControlTrack {
    // Kept alive: dropping the announcement handle cancels it.
    announced: PublishedNamespace,
    subscription: Subscribe,
    objects: ControlObjects,
}

/// The reading half of a [`ControlTrack`] (separate so the handles can be awaited while reading).
struct ControlObjects {
    reader: Option<TrackReader>,
    groups: Option<SubgroupsReader>,
    current: Option<SubgroupReader>,
}

/// Wait for the peer's control-namespace announcement and subscribe to its control track (with the
/// existing retry dance). Does NOT read an object.
async fn open_control(subscriber: &mut Subscriber) -> Result<ControlTrack> {
    let Some(mut announced) = subscriber.published_namespace().await else {
        bail!("peer never announced its reverse control track");
    };
    announced
        .ok()
        .context("peer's reverse control track announcement failed")?;

    for _ in 0..CONTROL_SUBSCRIBE_ATTEMPTS {
        let (writer, reader) = serve::Track::new(
            TrackNamespace::from_utf8_path(CONTROL_NAMESPACE),
            CONTROL_TRACK,
        )
        .produce();
        let subscription = match subscriber.subscribe_open(writer).await {
            Ok(s) => s,
            Err(_) => {
                tokio::time::sleep(CONTROL_SUBSCRIBE_RETRY).await;
                continue;
            }
        };
        return Ok(ControlTrack {
            announced,
            subscription,
            objects: ControlObjects {
                reader: Some(reader),
                groups: None,
                current: None,
            },
        });
    }
    bail!("could not subscribe to the peer's reverse control track")
}

/// Largest control object accepted after admission (a keyframe request is 10 bytes).
const MAX_CONTROL_OBJECT_BYTES: usize = 1024;

/// A control object declared (or found) larger than the bound for its phase.
#[derive(Debug, thiserror::Error)]
#[error("control object exceeds its size bound")]
struct ControlObjectTooLarge;

/// A second control group arrived before the single pre-admission proof was complete.
#[derive(Debug, thiserror::Error)]
#[error("extra control group before admission")]
struct ExtraControlGroup;

impl ControlTrack {
    /// The first (and only pre-admission) control object, bounded by `max` bytes: the object's
    /// DECLARED size is checked before any chunk is read, chunks are counted against `max`, and a
    /// second control group appearing while the proof is incomplete ends the attempt. Nothing
    /// larger than `max` is ever concatenated by this code.
    ///
    /// What is NOT bounded here: `moq-transport`'s stream task copies bytes of an in-flight object
    /// into its own chunk list as they arrive, independent of this reader. The bound on that is
    /// the transport's small pre-admission receive window plus the immediate close that follows
    /// the refusal (the object-size header arrives before the body, so a declared-oversize object
    /// is refused on its header), and the admission deadline for a peer that never finishes.
    async fn first_proof(&mut self, max: usize) -> Result<Bytes> {
        self.objects.first_proof(max).await
    }
}

async fn read_bounded(group: &mut SubgroupReader, max: usize) -> Result<Option<Bytes>> {
    let Some(mut object) = group.next().await.context("reading a control object")? else {
        return Ok(None);
    };
    if object.size > max {
        return Err(ControlObjectTooLarge.into());
    }
    let mut out = Vec::with_capacity(object.size.min(max));
    while let Some(chunk) = object.read().await.context("reading a control chunk")? {
        if out.len() + chunk.len() > max {
            return Err(ControlObjectTooLarge.into());
        }
        out.extend_from_slice(&chunk);
    }
    Ok(Some(Bytes::from(out)))
}

impl ControlObjects {
    async fn ensure_groups(&mut self) -> Result<&mut SubgroupsReader> {
        if self.groups.is_none() {
            let reader = self
                .reader
                .take()
                .context("control track already consumed")?;
            let TrackReaderMode::Subgroups(groups) = reader
                .mode()
                .await
                .context("failed to get the control track's mode")?
            else {
                bail!("control track was not delivered as subgroups");
            };
            self.groups = Some(groups);
        }
        Ok(self.groups.as_mut().expect("set above"))
    }

    async fn first_proof(&mut self, max: usize) -> Result<Bytes> {
        let groups = self.ensure_groups().await?;
        let mut group = groups
            .next()
            .await
            .context("reading a control group")?
            .context("the control track ended before a proof arrived")?;
        let object = {
            let read = read_bounded(&mut group, max);
            tokio::select! {
                r = read => r?.context("the control group ended before a proof arrived")?,
                _ = groups.next() => return Err(ExtraControlGroup.into()),
            }
        };
        self.current = Some(group);
        Ok(object)
    }

    async fn next_bounded(&mut self, max: usize) -> Result<Option<Bytes>> {
        loop {
            if let Some(group) = self.current.as_mut() {
                match read_bounded(group, max).await? {
                    Some(object) => return Ok(Some(object)),
                    None => self.current = None,
                }
            }
            let groups = self.ensure_groups().await?;
            match groups.next().await.context("reading a control group")? {
                Some(group) => self.current = Some(group),
                None => return Ok(None),
            }
        }
    }
}

/// Per-session control loop (only reached AFTER admission for a private session): turn each
/// keyframe-request object into a hub request, rate-limited per session. Holds no state beyond the
/// loop itself, so it is released with the session. Returns when the control track ends.
///
/// A further admission proof (any version) after admission is never evaluated: it is ignored
/// (and, if it is not a keyframe request, never reaches the hub).
async fn serve_control(control: ControlTrack, hub: KeyframeRequests) {
    let ControlTrack {
        announced,
        subscription,
        mut objects,
    } = control;
    let _in_use = hub.control_session();
    let read = async {
        let mut last: Option<std::time::Instant> = None;
        while let Ok(Some(object)) = objects.next_bounded(MAX_CONTROL_OBJECT_BYTES).await {
            if looks_like_proof(&object) {
                tracing::debug!("ignoring an admission proof received after admission");
                continue;
            }
            if decode_request(&object).is_err() {
                continue; // malformed: ignore
            }
            let now = std::time::Instant::now();
            if last.is_some_and(|t| now.duration_since(t) < hub.session_min_interval()) {
                hub.note_rate_limited();
                continue;
            }
            last = Some(now);
            hub.request();
        }
    };
    tokio::select! {
        _ = subscription.closed() => {}
        _ = read => {}
        _ = announced.closed() => {}
    }
}
