//! MoQ-backed implementation of the publish role, playing the *QUIC server*
//! side of the connection: a publisher listens, a subscriber dials in. This
//! is deliberately relay-free (see ARCHITECTURE.md section 4/14 - a relay is
//! introduced later, once direct peer-to-peer works).

use crate::quic_transport::{PreAdmissionLimits, ServerEndpoint};
use crate::transport::{Publication, PublishTransport};
use anyhow::{Context, Result};
use async_trait::async_trait;
use bytes::Bytes;
use moq_transport::{
    coding::TrackNamespace,
    serve::{self, Subgroup, SubgroupWriter},
    session::{Publisher, Session},
};
use std::{net::SocketAddr, path::Path, time::Duration};
use tokio::task::JoinHandle;

/// A publishing node: binds a UDP/QUIC socket, presents a TLS certificate,
/// and accepts one MoQ session at a time in the Publisher role.
pub struct MoqPublishNode {
    server: ServerEndpoint,
    local_addr: SocketAddr,
    namespace: String,
    active: Option<(Session, Publisher)>,
    setup_timeout: Duration,
    accept_wait: Option<Duration>,
}

impl MoqPublishNode {
    /// Bind and listen on `addr`, using the self-signed cert/key at
    /// `cert_path`/`key_path` (see [`crate::certs::generate_localhost_cert`]).
    /// Tracks published from this node live under `namespace`.
    pub fn bind(
        addr: SocketAddr,
        cert_path: &Path,
        key_path: &Path,
        namespace: &str,
    ) -> Result<Self> {
        let server = ServerEndpoint::bind(addr, cert_path, key_path, PreAdmissionLimits::default())
            .context("creating QUIC endpoint")?;
        let local_addr = server.local_addr();

        Ok(Self {
            server,
            local_addr,
            namespace: namespace.to_string(),
            active: None,
            setup_timeout: crate::quic_transport::MOQ_SETUP_TIMEOUT,
            accept_wait: None,
        })
    }

    /// Bound the MoQ SETUP exchange after a peer connected (default `MOQ_SETUP_TIMEOUT`, 5 s).
    /// On expiry the connection is closed and `connect` fails with `SetupError::AdmissionTimeout`.
    pub fn with_setup_timeout(mut self, timeout: Duration) -> Self {
        self.setup_timeout = timeout;
        self
    }

    /// Bound how long `connect` waits for a peer to arrive at all (default: wait indefinitely).
    pub fn with_accept_wait(mut self, wait: Duration) -> Self {
        self.accept_wait = Some(wait);
        self
    }

    /// The address peers should dial to reach this node.
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }
}

#[async_trait]
impl PublishTransport for MoqPublishNode {
    type Publication = MoqPublication;

    async fn connect(&mut self) -> Result<()> {
        let accept = self.server.accept();
        let accepted = match self.accept_wait {
            Some(wait) => tokio::time::timeout(wait, accept)
                .await
                .map_err(|_| crate::quic_transport::SetupError::AdmissionTimeout)?,
            None => accept.await,
        }
        .context("QUIC endpoint closed before a peer connected")?;
        tracing::info!(peer = %accepted.remote, "accepted QUIC connection");

        // The accepted session carries its admission deadline: never spend more than what is left
        // of it (a peer that waited in the queue has already used part of its time).
        let remaining = accepted
            .deadline
            .saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            accepted.closer.close(
                crate::quic_transport::OVERLOAD_CODE,
                crate::quic_transport::DEADLINE_REASON,
            );
            return Err(crate::quic_transport::SetupError::AdmissionTimeout)
                .context("accepted session passed its admission deadline");
        }
        let (session, publisher) = crate::quic_transport::accept_publisher(
            accepted.session,
            accepted.transport,
            &accepted.closer,
            self.setup_timeout.min(remaining),
        )
        .await
        .context("MoQT publisher handshake failed")?;
        tracing::info!("MoQT publisher session established");

        self.active = Some((session, publisher));
        Ok(())
    }

    /// Announce `track` under this node's namespace and start serving the session.
    ///
    /// **Namespace-readiness contract.** (1) The namespace is registered with the transport
    /// before the session processes any message from the peer, so a SUBSCRIBE the viewer sent
    /// *before* this call (right after its own `connect()`) is held by the connection and served
    /// as soon as this call has run; it is never answered "not found". (2) Until `publish()` is
    /// called nothing is announced and a viewer's `subscribe()` (which returns without waiting)
    /// simply sees no objects yet; moq-transport parks a SUBSCRIBE for an unannounced namespace
    /// instead of rejecting it, so a publisher that never calls `publish()` leaves viewers
    /// waiting, and viewers must bound that wait themselves (their setup timeout covers SETUP only).
    /// (3) `MoqLivePublication` announces during session setup, before it reads the peer, so its
    /// viewers can subscribe immediately after `connect()`.
    async fn publish(&mut self, track: &str) -> Result<MoqPublication> {
        let (session, mut publisher) = self
            .active
            .take()
            .context("publish() called before connect()")?;

        let (mut tracks_writer, _tracks_request, tracks_reader) = serve::Tracks {
            namespace: TrackNamespace::from_utf8_path(&self.namespace),
        }
        .produce();

        let track_writer = tracks_writer
            .create(track)
            .context("track already published on this connection")?;
        let mut subgroups_writer = track_writer.subgroups().context("track already claimed")?;

        // Drive the QUIC session and announce our namespace/track catalog to
        // the peer for as long as the connection lives. This runs
        // independently of `MoqPublication::send`, which only touches the
        // object writer.
        //
        // `tracks_writer` has to be kept alive here too, even though we
        // never call anything on it again after `create()` above: dropping
        // it closes the underlying watch channel that `tracks_reader` (and
        // therefore `publish_namespace`) reads from, which the peer
        // observes as the announced catalog going stale - a real, easy to
        // hit race where an incoming SUBSCRIBE for a track we did create
        // gets rejected as "not found" because `publish()` had already
        // returned (and dropped `tracks_writer`) by the time it arrived.
        let task: JoinHandle<Result<()>> = tokio::spawn(async move {
            let _keep_tracks_writer_alive = tracks_writer;
            // `biased`, announce FIRST: `publish_namespace` registers the namespace with the
            // transport synchronously on its first poll, and only then may `session.run()` start
            // reading the peer's messages. With the default random branch order, a SUBSCRIBE that
            // was already waiting (the viewer subscribed before the application called
            // `publish()`) was read first about half the time, found no announced namespace, and
            // was parked in moq-transport's "unknown subscription" queue that nothing drains: the
            // viewer then waited forever (61 of 250 attempts in `ns_readiness_race`).
            tokio::select! {
                biased;
                res = publisher.publish_namespace(tracks_reader) => res.context("failed to serve namespace"),
                res = session.run() => res.context("session error"),
            }
        });

        // All objects for this milestone go into a single, long-lived
        // subgroup (i.e. a single QUIC stream). MoQ only orders objects
        // *within* a subgroup, not across independently-opened subgroups -
        // two subgroups opened back-to-back can legitimately be delivered
        // to the subscriber in either order (that is the ephemeral,
        // freshness-over-completeness model ARCHITECTURE.md section 16
        // describes). "hello-stream" wants "hello" then "world" then
        // timestamps in send order, so it needs the ordering guarantee a
        // single subgroup provides. A continuous media track (Phase 6+)
        // will have its own reason to open new groups (e.g. one per
        // keyframe) and should revisit this then rather than inherit it.
        let subgroup = subgroups_writer
            .create(Subgroup {
                group_id: 0,
                subgroup_id: 0,
                priority: 0,
            })
            .context("failed to open MoQ subgroup")?;

        Ok(MoqPublication {
            writer: subgroup,
            // moq-transport considers a track "stale" once the
            // `SubgroupsWriter` it was opened from is dropped, even while a
            // `SubgroupWriter` created from it is still alive and being
            // written to - so this has to live exactly as long as `writer`
            // above, not just long enough to call `create()` once.
            _subgroups_writer: subgroups_writer,
            _task: task,
        })
    }

    async fn disconnect(mut self) -> Result<()> {
        // Ownership of the live session moves into the `MoqPublication`
        // returned by `publish()`; once that is dropped the QUIC connection
        // is torn down. Nothing left to do here but stop accepting.
        self.active = None;
        Ok(())
    }
}

/// A single published track, ready to send ephemeral objects. All objects
/// sent through one `MoqPublication` arrive in send order (see the note in
/// `publish()` about why this is one subgroup rather than one-per-message).
pub struct MoqPublication {
    writer: SubgroupWriter,
    _subgroups_writer: serve::SubgroupsWriter,
    _task: JoinHandle<Result<()>>,
}

impl MoqPublication {
    /// Tear the QUIC/MoQ session down immediately, without finishing the
    /// track - what the subscriber sees is a failed connection, not a clean
    /// end of stream. (Merely dropping a `MoqPublication` detaches the
    /// session task and ends the track gracefully instead.)
    pub fn abort(self) {
        self._task.abort();
    }
}

#[async_trait]
impl Publication for MoqPublication {
    async fn send(&mut self, payload: Bytes) -> Result<()> {
        self.writer
            .write(payload)
            .context("failed to write object")?;
        Ok(())
    }
}
