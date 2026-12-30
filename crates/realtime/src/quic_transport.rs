//! Owned QUIC / WebTransport endpoint wrapper (NF-1; spec ADMISSION-V2 R2, R3, R6, R10, R11, R14, R15).
//!
//! This is the ONLY module in the realtime crate that builds `quinn` / `rustls` /
//! `web-transport-quinn` objects. It is built on the same pinned libraries that
//! `moq-native-ietf` wraps (quinn 0.11, rustls 0.23 + ring, web-transport-quinn 0.11.12,
//! web-transport 0.10.9, moq-transport 0.16.2); it is not a second transport. It replaces the
//! `moq_native_ietf::{quic, tls}` usage so that this crate owns the `quinn::Connection`, which
//! makes the TLS exporter (channel binding), resumption policy, Retry, handshake deadlines and
//! pre-admission limits reachable.
//!
//! # What it guarantees
//! * TLS 1.3 only, ring provider. Server: no 0-RTT (`max_early_data_size = 0`), no tickets
//!   (`send_tls13_tickets = 0`), no session storage, no ticketer. Client: no early data and
//!   resumption DISABLED, so the pinned verifier runs on every connection (NF-0 finding F-11).
//! * `key_log` is rustls' default `NoKeyLog` in every build; `SSLKEYLOGFILE` is never read by this
//!   module. Development key logging exists only behind the off-by-default Cargo feature
//!   `dev-tls-keylog` AND the env var `HM_DEV_TLS_KEYLOG_FILE` (never `SSLKEYLOGFILE`).
//!   Release binaries call [`refuse_if_sslkeylogfile_set`] at startup.
//! * Exactly one WebTransport session per QUIC connection: `Request::accept`/`respond` run at
//!   most once per connection; the [`ChannelBinding`] is derived from the same `quinn::Connection`
//!   that is wrapped into the returned session, and both are returned together.
//! * The only client constructor is [`ClientEndpoint::new_pinned`]. An unpinned constructor
//!   exists only under `cfg(any(test, feature = "test-insecure"))`.
//! * Pre-admission resources are bounded ([`PreAdmissionLimits`]); all numbers are engineering
//!   DEFAULTS pending benchmarks, not measurements.
//!
//! # Deviations from the R15 sketch (forced by the pinned crates / existing callers)
//! * `ServerEndpoint::bind` takes PEM file paths (existing callers hold paths, not DER).
//! * `AcceptedSession::transport` / `PinnedConnection::transport` are [`TransportMode`]; use
//!   [`TransportMode::moq`] for the `moq_transport::session::Transport` value.
//! * `ServerEndpoint::accept` is `&mut self -> Option<AcceptedSession>`; handshakes run in
//!   internal tasks so one stalled client never blocks `accept`.
//! * Pre-admission stream limits (bidi 4 / uni 8) are applied through the quinn `ServerConfig`
//!   transport config and raised with [`SessionCloser::raise_stream_limits`].
//! * Receive windows are NOT the quinn defaults (quinn-proto 0.11.14: stream 1.25 MB, connection
//!   `VarInt::MAX`). The server sets them explicitly: per-stream 64 KiB (fixed for the life of the
//!   connection: quinn has no per-stream setter) and connection-level 256 KiB before admission,
//!   raised with [`SessionCloser::raise_receive_limits`] to 1 MiB after admission. These constrain
//!   only what the SERVER receives (viewer-to-publisher traffic is control only: SETUP, SUBSCRIBE,
//!   the admission proof, keyframe requests). Media delivery publisher-to-viewer is limited by the
//!   CLIENT endpoint's receive windows, which keep the quinn defaults. All values are engineering
//!   defaults pending benchmark, not measurements.
//! * Typed connect failures: a server that refuses at `Incoming` (pending cap, pool, per-source) or
//!   dies mid-handshake surfaces on the client as [`TransportError::Connect`] (retryable by the
//!   caller: reconnect logic treats any connect failure as transport loss); a handshake that does
//!   not finish in time is [`TransportError::ConnectTimeout`]. The wrapper cannot distinguish a
//!   refusal from other QUIC handshake failures because quinn reports both as `ConnectionError`.
//! * IPv6 loopback (`[::1]`) is exercised by a test that skips itself when the sandbox has no IPv6.
//! * Every binary that links this crate calls [`refuse_if_sslkeylogfile_set`] first in `main`
//!   (crates/app, app-web, screenshare and its bench bins, the example bins).

use crate::identity::{fingerprint_of_der_cert, PinnedFingerprintVerifier};
use holochain_moq_protocol::TransportIdentity;
use quinn::crypto::rustls::{HandshakeData, QuicClientConfig, QuicServerConfig};
use rustls::client::danger::ServerCertVerifier;
use rustls::client::Resumption;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use std::collections::HashMap;
use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::Instant;
use url::Url;

// ------------------------------------------------------------------------------------------
// Constants
// ------------------------------------------------------------------------------------------

/// RFC 5705 / 8446 7.5 exporter label for admission v2.
pub const EXPORTER_LABEL: &[u8] = b"EXPORTER-holochain-moq-admission-v2";
/// Application close code: pre-admission overload / deadline (retryable). Spec R-table 0x4146.
pub const OVERLOAD_CODE: u32 = 0x4146;
/// Fixed close reason for pool exhaustion.
pub const OVERLOAD_REASON: &str = "hm-admission/overload";
/// Fixed close reason for a missed deadline.
pub const DEADLINE_REASON: &str = "hm-admission/deadline";
/// Fixed close reason for a handshake that failed for a non-deadline reason.
const HANDSHAKE_FAILED_REASON: &str = "hm-handshake/failed";

const WT_ALPN: &[u8] = b"h3";
const MOQT_PROTOCOL: &str = "moqt-16";

// R10 defaults. [DEF] engineering defaults pending benchmark; NOT measurements.
/// DEF: owned accept loop refuses (`Incoming::refuse`) beyond this many pending handshakes.
pub const MAX_PENDING_HANDSHAKES: usize = 256;
/// DEF: at/over this many pending handshakes, unvalidated addresses get `Incoming::retry`.
pub const RETRY_THRESHOLD: usize = 64;
/// DEF: quinn `ServerConfig::max_incoming`.
pub const MAX_INCOMING: usize = 256;
/// DEF: quinn `ServerConfig::incoming_buffer_size` (16 KiB).
pub const INCOMING_BUFFER_SIZE: u64 = 16 * 1024;
/// DEF: quinn `ServerConfig::incoming_buffer_size_total` (4 MiB).
pub const INCOMING_BUFFER_SIZE_TOTAL: u64 = 4 * 1024 * 1024;
/// DEF: QUIC + TLS + WebTransport CONNECT deadline.
pub const HANDSHAKE_DEADLINE: Duration = Duration::from_secs(3);
/// DEF: carried in [`AcceptedSession::deadline`] for NF-2 (from `Incoming` to REGISTER).
pub const ADMISSION_DEADLINE: Duration = Duration::from_secs(5);
/// DEF: separate pre-admission session pool.
pub const MAX_PREADMISSION_SESSIONS: usize = 128;
/// DEF: per IPv4 address (and per IPv6 /64) in the pre-admission pool.
pub const MAX_PREADMISSION_PER_SOURCE: usize = 8;
/// DEF: admitted pool (matches `MAX_SUBSCRIBER_SESSIONS`).
pub const MAX_ADMITTED_SESSIONS: usize = 1024;
/// DEF: admitted sessions per IPv4 address / IPv6 /64 (a NAT or one host cannot fill the pool).
pub const MAX_ADMITTED_PER_SOURCE: usize = 64;
/// DEF: admitted sessions per IPv6 /48 (aggregate above the /64).
pub const MAX_ADMITTED_PER_V6_48: usize = 128;
/// DEF: admitted sessions per IPv4 /24 (one network block cannot hold more than a quarter of the
/// default pool, however many addresses it spreads over).
pub const MAX_ADMITTED_PER_V4_24: usize = 256;
/// DEF: share of the admitted pool (per mille) kept for sources that hold NO admitted session yet.
/// 125 = 12.5% (128 of 1024). Once the pool is within this reserve of full, only a first session
/// per source is admitted, so a few heavy sources cannot starve newcomers.
pub const ADMITTED_FIRST_SESSION_RESERVE_PERMILLE: usize = 125;
/// DEF: while the pool is inside the first-session reserve, a newcomer is admitted only if its
/// network block (IPv4 /24, IPv6 /48) holds fewer than this many admitted sessions, so one block
/// cannot supply many "newcomers" (a /48 holds 2^16 /64 sources) and drain the reserve.
pub const ADMITTED_RESERVE_AGGREGATE_CAP: usize = 4;
/// DEF: client connection receive window. The client RECEIVES the media: 8 MiB is about 5 x the
/// bandwidth-delay product of a 40 Mbit/s stream at 300 ms RTT (1.5 MB). Engineering default.
pub const CLIENT_RECEIVE_WINDOW: u32 = 8 * 1024 * 1024;
/// DEF: client per-stream receive window: one MoQ group (a keyframe plus its delta frames) per
/// stream; 2 MiB covers a multi-hundred-KiB AV1 keyframe in flight. Engineering default.
pub const CLIENT_STREAM_RECEIVE_WINDOW: u32 = 2 * 1024 * 1024;
/// DEF: pre-admission concurrent bidirectional streams the peer may open.
pub const PREADMISSION_BIDI_STREAMS: u32 = 4;
/// DEF: pre-admission concurrent unidirectional streams the peer may open.
pub const PREADMISSION_UNI_STREAMS: u32 = 8;
/// quinn default, used when raising limits after admission.
pub const ADMITTED_STREAMS: u32 = 100;
/// DEF: per-stream receive window the SERVER advertises (fixed for the connection's life).
pub const STREAM_RECEIVE_WINDOW: u32 = 64 * 1024;
/// DEF: connection-level receive window the server advertises before admission.
pub const PREADMISSION_RECEIVE_WINDOW: u32 = 256 * 1024;
/// DEF: connection-level receive window after admission ([`SessionCloser::raise_receive_limits`]).
pub const ADMITTED_RECEIVE_WINDOW: u32 = 1024 * 1024;
/// DEF: bytes an unadmitted connection may receive (UDP payload, handshake included) before the
/// server closes it with 0x4146. moq-transport buffers what it reads, so this - not the receive
/// windows - is what bounds pre-admission buffering (see docs/network-foundations/NF-H-TRANSPORT-NOTES.md).
pub const PREADMISSION_RX_BUDGET: u64 = 128 * 1024;
/// How often the pre-admission receive budget is checked.
const RX_WATCHDOG_INTERVAL: Duration = Duration::from_millis(20);
/// DEF: per IPv6 /48 aggregate (hierarchical bucket above the /64).
pub const MAX_PREADMISSION_PER_V6_48: usize = 32;
/// DEF: after `SessionCloser::close`, force-close the QUIC connection after this grace.
pub const CLOSE_GRACE: Duration = Duration::from_millis(50);
/// DEF: client-side bound on QUIC + TLS + CONNECT + exporter.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Connection sequence numbers are unique across every endpoint in the process, so a registry
/// shared by several publications can never see two sessions with the same key.
static GLOBAL_CONN_SEQ: AtomicU64 = AtomicU64::new(0);

#[cfg(all(feature = "dev-tls-keylog", not(debug_assertions)))]
compile_error!(
    "feature `dev-tls-keylog` writes TLS secrets to disk and is only allowed in debug builds"
);

// ------------------------------------------------------------------------------------------
// Errors
// ------------------------------------------------------------------------------------------

/// Transport wrapper errors. Variants carry fixed tokens only, never peer bytes (R14).
#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    #[error("transport configuration error: {0}")]
    Config(&'static str),
    #[error("transport I/O error: {0}")]
    Io(String),
    #[error("QUIC connect failed")]
    Connect,
    #[error("connect did not complete within the connect timeout")]
    ConnectTimeout,
    /// TLS no_application_protocol (alert 120): the peer speaks no MoQ wire version we offer.
    #[error("peer supports none of the offered protocol versions")]
    UnsupportedPeerVersion,
    /// The peer closed with the admission-refused code (0x4144).
    #[error("peer refused admission")]
    AdmissionRefused,
    /// The peer closed with 0x4146 `hm-admission/deadline`.
    #[error("peer closed the session at its handshake deadline")]
    PeerDeadline,
    /// A TLS alert other than no_application_protocol (certificate / pin / handshake rejected).
    /// Sent BY THE PEER (so not a pin failure of ours).
    #[error("TLS handshake rejected by the peer")]
    TlsRejected,
    /// Our verifier rejected the peer's certificate (pin mismatch or invalid handshake
    /// signature). The ONLY variant whose text carries the marker the node crate classifies
    /// identity mismatches by.
    #[error("transport identity mismatch: peer certificate does not match the pinned identity")]
    PinMismatch,
    #[error("TLS exporter unavailable")]
    ExporterUnavailable,
    #[error("unsupported or missing ALPN")]
    Alpn,
    #[error("WebTransport / raw-QUIC session setup failed")]
    Session,
}

/// Startup refusals for binaries (R11).
#[derive(Debug, thiserror::Error)]
pub enum StartupError {
    #[error(
        "{0} is set; refusing to start a release build (TLS secrets would be written to disk)"
    )]
    KeyLogEnvSet(&'static str),
}

/// Map a quinn handshake failure to a typed error. TLS alerts arrive as QUIC crypto errors
/// (`0x100 + alert`), either local (our verifier rejected the peer) or peer-sent.
fn classify_connection_error(e: &quinn::ConnectionError) -> TransportError {
    // (code, sent by the peer?)
    let (code, from_peer) = match e {
        quinn::ConnectionError::TransportError(te) => (u64::from(te.code), false),
        quinn::ConnectionError::ConnectionClosed(cc) => (u64::from(cc.error_code), true),
        _ => return TransportError::Connect,
    };
    if !(0x100..=0x1ff).contains(&code) {
        return TransportError::Connect;
    }
    match (code - 0x100, from_peer) {
        (120, _) => TransportError::UnsupportedPeerVersion,
        // A local TLS failure is our own verifier rejecting the peer: a pin failure.
        (_, false) => TransportError::PinMismatch,
        (_, true) => TransportError::TlsRejected,
    }
}

/// The peer's application close, decoded for both modes (WebTransport maps codes into HTTP/3
/// space; raw QUIC carries them as is).
fn peer_close(conn: &quinn::Connection) -> Option<(u32, Vec<u8>)> {
    match conn.close_reason()? {
        quinn::ConnectionError::ApplicationClosed(ac) => {
            let raw = u64::from(ac.error_code);
            let code = web_transport_quinn::proto::error_from_http3(raw)
                .or_else(|| u32::try_from(raw).ok())?;
            Some((code, ac.reason.to_vec()))
        }
        _ => None,
    }
}

/// The QUIC application close code for `code` in `mode`: WebTransport clients decode close codes
/// from the HTTP/3-mapped space, so a connection-level close in that mode uses the mapped value
/// (exactly what `Session::close` does); raw QUIC carries the code as is.
fn wire_code(mode: Option<TransportMode>, code: u32) -> quinn::VarInt {
    match mode {
        Some(TransportMode::WebTransport) => {
            quinn::VarInt::try_from(web_transport_quinn::proto::error_to_http3(code))
                .unwrap_or(quinn::VarInt::from_u32(0))
        }
        _ => quinn::VarInt::from_u32(code),
    }
}

fn alpn_mode(conn: &quinn::Connection) -> Option<TransportMode> {
    let alpn = conn
        .handshake_data()
        .and_then(|d| d.downcast::<HandshakeData>().ok())
        .and_then(|d| d.protocol)?;
    if alpn == WT_ALPN {
        Some(TransportMode::WebTransport)
    } else if alpn == moq_transport::setup::ALPN {
        Some(TransportMode::RawQuic)
    } else {
        None
    }
}

fn classify_peer_close(conn: &quinn::Connection) -> Option<TransportError> {
    let (code, reason) = peer_close(conn)?;
    if code == crate::admission::ADMISSION_REFUSED_CODE {
        Some(TransportError::AdmissionRefused)
    } else if code == OVERLOAD_CODE && reason == DEADLINE_REASON.as_bytes() {
        Some(TransportError::PeerDeadline)
    } else {
        None
    }
}

/// Refuse to start when `SSLKEYLOGFILE` or `HM_DEV_TLS_KEYLOG_FILE` is set, in every build except
/// the explicit development case (feature `dev-tls-keylog` in a debug build). This module never
/// installs `KeyLogFile` regardless. Binaries call this first thing in `main`.
pub fn refuse_if_sslkeylogfile_set() -> Result<(), StartupError> {
    check_keylog_env(
        std::env::var_os("SSLKEYLOGFILE").as_deref(),
        std::env::var_os("HM_DEV_TLS_KEYLOG_FILE").as_deref(),
        cfg!(all(feature = "dev-tls-keylog", debug_assertions)),
    )
}

fn check_keylog_env(
    sslkeylogfile: Option<&std::ffi::OsStr>,
    dev_keylog: Option<&std::ffi::OsStr>,
    dev_case: bool,
) -> Result<(), StartupError> {
    // Refused in EVERY build except the explicit development case (feature `dev-tls-keylog` in a
    // debug build): the decision does not rest on `debug_assertions` alone.
    if !dev_case {
        if sslkeylogfile.is_some() {
            return Err(StartupError::KeyLogEnvSet("SSLKEYLOGFILE"));
        }
        if dev_keylog.is_some() {
            return Err(StartupError::KeyLogEnvSet("HM_DEV_TLS_KEYLOG_FILE"));
        }
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------
// Client setup phases with distinct error classes (NF-H1)
// ------------------------------------------------------------------------------------------

/// DEF: bound on the MoQ SETUP exchange (after transport + WebTransport CONNECT succeeded).
pub const MOQ_SETUP_TIMEOUT: Duration = Duration::from_secs(5);
/// DEF: `max_request_id` advertised at session creation. This is a LIFETIME budget of request
/// ids for the session, not a limit on outstanding requests: moq-transport 0.16.2 never raises it
/// (no MAX_REQUEST_ID is sent after SETUP), and a peer's request ids advance by 2, so 64 gives a
/// viewer about 32 SUBSCRIBE/PUBLISH_NAMESPACE requests per session (moq-transport's own default
/// is 100). It is the same before and after admission because it cannot be changed later.
pub const SESSION_MAX_REQUEST_ID: u64 = 64;
/// Former name of [`SESSION_MAX_REQUEST_ID`].
pub const PREADMISSION_MAX_REQUEST_ID: u64 = SESSION_MAX_REQUEST_ID;
const SETUP_ABORT_REASON: &str = "hm-setup/aborted";

/// Why client setup failed. Distinct, caller-matchable classes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SetupError {
    /// Could not reach or talk QUIC/WebTransport to the peer (retryable).
    #[error("transport unavailable")]
    TransportUnavailable,
    /// The peer refused us (admission refused, or it rejected the TLS handshake).
    #[error("authentication rejected by the peer")]
    AuthRejected,
    /// Our verifier rejected the peer's certificate. Carries the stable marker the node crate
    /// classifies identity mismatches by.
    #[error("transport identity mismatch: peer certificate does not match the pinned identity")]
    PinMismatch,
    /// A setup phase did not finish in time (connect timeout, SETUP timeout, or peer deadline).
    #[error("admission setup timed out")]
    AdmissionTimeout,
    /// The caller cancelled setup.
    #[error("setup cancelled locally")]
    Cancelled,
    /// The peer speaks no MoQ wire version we offer (ALPN mismatch).
    #[error("unsupported peer version")]
    UnsupportedPeerVersion,
}

impl SetupError {
    pub fn from_transport(e: &TransportError) -> Self {
        match e {
            TransportError::PinMismatch => SetupError::PinMismatch,
            TransportError::TlsRejected | TransportError::AdmissionRefused => {
                SetupError::AuthRejected
            }
            TransportError::ConnectTimeout | TransportError::PeerDeadline => {
                SetupError::AdmissionTimeout
            }
            TransportError::UnsupportedPeerVersion | TransportError::Alpn => {
                SetupError::UnsupportedPeerVersion
            }
            _ => SetupError::TransportUnavailable,
        }
    }
}

/// A client session established through [`establish_moq_client`].
pub struct MoqClientSession {
    pub pinned: PinnedConnection,
    pub session: moq_transport::session::Session,
    pub publisher: moq_transport::session::Publisher,
    pub subscriber: moq_transport::session::Subscriber,
}

/// Transport connect + WebTransport CONNECT + MoQ SETUP, each bounded, cancellable, and failing
/// with a distinct [`SetupError`]. On timeout, cancellation or failure the connection is closed
/// (fixed reason, forced after the close grace) so nothing is left half-open; dropping the
/// returned future before completion also drops every in-flight handshake.
pub async fn establish_moq_client(
    client: &ClientEndpoint,
    url: &Url,
    setup_timeout: Duration,
    cancel: impl std::future::Future<Output = ()>,
) -> Result<MoqClientSession, SetupError> {
    tokio::pin!(cancel);
    let pinned = tokio::select! {
        biased;
        _ = &mut cancel => return Err(SetupError::Cancelled),
        r = client.connect(url) => r.map_err(|e| SetupError::from_transport(&e))?,
    };
    let setup = moq_transport::session::Session::connect(
        pinned.session.clone(),
        None,
        pinned.transport.moq(),
    );
    let result = tokio::select! {
        biased;
        _ = &mut cancel => Err(SetupError::Cancelled),
        r = tokio::time::timeout(setup_timeout, setup) => match r {
            Ok(Ok(parts)) => Ok(parts),
            Ok(Err(_)) => {
                let _ = tokio::time::timeout(Duration::from_millis(100), pinned.closer.conn.closed()).await;
                Err(classify_peer_close(&pinned.closer.conn)
                    .map(|e| SetupError::from_transport(&e))
                    .unwrap_or(SetupError::TransportUnavailable))
            }
            Err(_) => Err(SetupError::AdmissionTimeout),
        },
    };
    match result {
        Ok((session, publisher, subscriber)) => Ok(MoqClientSession {
            pinned,
            session,
            publisher,
            subscriber,
        }),
        Err(e) => {
            pinned.closer.close(0, SETUP_ABORT_REASON);
            Err(e)
        }
    }
}

/// Server-side MoQ setup with a bounded SETUP exchange and a reduced `max_request_id`
/// ([`SESSION_MAX_REQUEST_ID`], a lifetime budget) so an unadmitted peer cannot queue unbounded
/// requests. On timeout the session is closed with `hm-admission/deadline` (0x4146).
pub async fn accept_moq(
    accepted_session: web_transport::Session,
    mode: TransportMode,
    closer: &SessionCloser,
    setup_timeout: Duration,
) -> Result<
    (
        moq_transport::session::Session,
        Option<moq_transport::session::Publisher>,
        Option<moq_transport::session::Subscriber>,
    ),
    SetupError,
> {
    let cfg = moq_session_config();
    bounded_setup(
        moq_transport::session::Session::accept_with_config(
            accepted_session,
            None,
            mode.moq(),
            cfg,
        ),
        closer,
        setup_timeout,
    )
    .await
}

/// Like [`accept_moq`] for the Publisher-only role (`MoqPublishNode`).
pub async fn accept_publisher(
    accepted_session: web_transport::Session,
    mode: TransportMode,
    closer: &SessionCloser,
    setup_timeout: Duration,
) -> Result<
    (
        moq_transport::session::Session,
        moq_transport::session::Publisher,
    ),
    SetupError,
> {
    bounded_setup(
        moq_transport::session::Publisher::accept_with_config(
            accepted_session,
            mode.moq(),
            moq_session_config(),
        ),
        closer,
        setup_timeout,
    )
    .await
}

fn moq_session_config() -> moq_transport::session::SessionConfig {
    moq_transport::session::SessionConfig {
        max_request_id: SESSION_MAX_REQUEST_ID,
    }
}

async fn bounded_setup<T, E>(
    fut: impl std::future::Future<Output = Result<T, E>>,
    closer: &SessionCloser,
    setup_timeout: Duration,
) -> Result<T, SetupError> {
    match tokio::time::timeout(setup_timeout, fut).await {
        Ok(Ok(parts)) => Ok(parts),
        Ok(Err(_)) => {
            closer.close(0, SETUP_ABORT_REASON);
            Err(SetupError::TransportUnavailable)
        }
        Err(_) => {
            closer.close(OVERLOAD_CODE, DEADLINE_REASON);
            Err(SetupError::AdmissionTimeout)
        }
    }
}

// ------------------------------------------------------------------------------------------
// Binding types (R2, R6, R14)
// ------------------------------------------------------------------------------------------

/// Which wire mode a connection runs in (determined by negotiated ALPN).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportMode {
    /// ALPN `h3`, WebTransport CONNECT with protocol `moqt-16`.
    WebTransport,
    /// ALPN `moqt-16`, MoQ directly on QUIC streams.
    RawQuic,
}

impl TransportMode {
    /// The exporter context byte (R2).
    pub fn context_byte(self) -> u8 {
        match self {
            TransportMode::WebTransport => 0x01,
            TransportMode::RawQuic => 0x02,
        }
    }

    /// The matching `moq_transport` transport value.
    pub fn moq(self) -> moq_transport::session::Transport {
        match self {
            TransportMode::WebTransport => moq_transport::session::Transport::WebTransport,
            TransportMode::RawQuic => moq_transport::session::Transport::RawQuic,
        }
    }
}

/// 32 bytes of TLS exporter output. `Debug` is redacted; no `Display`/`Serialize`.
#[derive(Clone, PartialEq, Eq)]
pub struct Exporter([u8; 32]);

impl Exporter {
    /// Crate-internal access to the secret bytes (admission v2 binding derivation).
    pub(crate) fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// TEST ONLY: build an exporter value from fixed bytes (unit tests of the admission
    /// binding; real exporters only come from [`ChannelBinding`]s the wrapper builds).
    #[cfg(any(test, feature = "test-insecure"))]
    pub fn for_tests(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }
}

impl fmt::Debug for Exporter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// Per-connection channel binding: exporter + mode + the certificate fingerprints involved.
/// Built from the same `quinn::Connection` that is wrapped into the session it is returned with.
#[derive(Clone, PartialEq, Eq)]
pub struct ChannelBinding {
    pub(crate) mode: TransportMode,
    pub(crate) exporter: Exporter,
    /// Our own certificate fingerprint (server); `None` for a client without a client certificate.
    pub(crate) local_fp: Option<TransportIdentity>,
    /// The peer's certificate fingerprint as observed on the connection (client: the pinned server).
    pub(crate) peer_fp: Option<TransportIdentity>,
}

impl ChannelBinding {
    /// Validated constructor: exactly one side's certificate fingerprint is known (the server's
    /// certificate is `local_fp` on the server and `peer_fp` on the client; no client certs).
    pub(crate) fn new(
        mode: TransportMode,
        exporter: Exporter,
        local_fp: Option<TransportIdentity>,
        peer_fp: Option<TransportIdentity>,
    ) -> Result<Self, TransportError> {
        if local_fp.is_some() == peer_fp.is_some() {
            return Err(TransportError::Config(
                "a binding needs exactly one certificate fingerprint",
            ));
        }
        Ok(Self {
            mode,
            exporter,
            local_fp,
            peer_fp,
        })
    }

    /// TEST ONLY: unvalidated construction for unit tests of the admission binding.
    #[cfg(any(test, feature = "test-insecure"))]
    pub fn for_tests(
        mode: TransportMode,
        exporter: Exporter,
        local_fp: Option<TransportIdentity>,
        peer_fp: Option<TransportIdentity>,
    ) -> Self {
        Self {
            mode,
            exporter,
            local_fp,
            peer_fp,
        }
    }

    pub fn mode(&self) -> TransportMode {
        self.mode
    }
    /// The exporter value. Its `Debug` is redacted; its bytes are crate-private.
    pub fn exporter(&self) -> &Exporter {
        &self.exporter
    }
    /// Our own certificate fingerprint (server side).
    pub fn local_fp(&self) -> Option<&TransportIdentity> {
        self.local_fp.as_ref()
    }
    /// The peer's certificate fingerprint as observed on the connection (client side).
    pub fn peer_fp(&self) -> Option<&TransportIdentity> {
        self.peer_fp.as_ref()
    }
}

impl fmt::Debug for ChannelBinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChannelBinding")
            .field("mode", &self.mode)
            .field("exporter", &"<redacted>")
            .finish_non_exhaustive()
    }
}

/// Proof that the peer's certificate matched the pinned identity. Only this module can build one.
#[derive(Clone, PartialEq, Eq)]
pub struct VerifiedPeer {
    identity: TransportIdentity,
}

impl VerifiedPeer {
    fn new(identity: TransportIdentity) -> Self {
        Self { identity }
    }
    /// The verified transport identity.
    pub fn identity(&self) -> &TransportIdentity {
        &self.identity
    }
}

impl fmt::Debug for VerifiedPeer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifiedPeer").finish_non_exhaustive()
    }
}

fn export(conn: &quinn::Connection, mode: TransportMode) -> Result<Exporter, TransportError> {
    let mut out = [0u8; 32];
    conn.export_keying_material(&mut out, EXPORTER_LABEL, &[mode.context_byte()])
        .map_err(|_| TransportError::ExporterUnavailable)?;
    Ok(Exporter(out))
}

fn peer_cert_fp(conn: &quinn::Connection) -> Option<TransportIdentity> {
    let id = conn.peer_identity()?;
    let certs = id.downcast::<Vec<CertificateDer<'static>>>().ok()?;
    certs.first().map(|c| fingerprint_of_der_cert(c.as_ref()))
}

// ------------------------------------------------------------------------------------------
// Limits, permits (R10)
// ------------------------------------------------------------------------------------------

/// Bounded pre-admission resources. `Default` = the R10 DEFAULTS (not measurements).
#[derive(Debug, Clone)]
pub struct PreAdmissionLimits {
    pub max_pending_handshakes: usize,
    pub retry_threshold: usize,
    pub max_incoming: usize,
    pub incoming_buffer_size: u64,
    pub incoming_buffer_size_total: u64,
    pub handshake_deadline: Duration,
    pub admission_deadline: Duration,
    pub max_preadmission_sessions: usize,
    pub max_per_source: usize,
    /// Aggregate cap per IPv6 /48 (the /64 bucket is `max_per_source`).
    pub max_per_v6_48: usize,
    pub max_admitted_sessions: usize,
    /// Admitted sessions per IPv4 address / IPv6 /64.
    pub max_admitted_per_source: usize,
    /// Admitted sessions per IPv6 /48.
    pub max_admitted_per_v6_48: usize,
    /// Admitted sessions per IPv4 /24.
    pub max_admitted_per_v4_24: usize,
    /// Per mille of `max_admitted_sessions` reserved for sources with no admitted session.
    pub admitted_first_session_reserve_permille: usize,
    /// Admitted sessions an IPv4 /24 / IPv6 /48 may already hold for a newcomer to use the reserve.
    pub admitted_reserve_aggregate_cap: usize,
    /// Server per-stream receive window (fixed for the connection's life).
    pub stream_receive_window: u32,
    /// Server connection-level receive window before admission.
    pub receive_window: u32,
    /// Connection-level receive window applied by [`SessionCloser::raise_receive_limits`].
    pub admitted_receive_window: u32,
    /// Grace between `SessionCloser::close` and a forced QUIC close.
    pub close_grace: Duration,
    /// Bytes an unadmitted connection may receive before it is closed (see [`PREADMISSION_RX_BUDGET`]).
    pub preadmission_rx_budget: u64,
    pub preadmission_bidi_streams: u32,
    pub preadmission_uni_streams: u32,
}

impl Default for PreAdmissionLimits {
    fn default() -> Self {
        Self {
            max_pending_handshakes: MAX_PENDING_HANDSHAKES,
            retry_threshold: RETRY_THRESHOLD,
            max_incoming: MAX_INCOMING,
            incoming_buffer_size: INCOMING_BUFFER_SIZE,
            incoming_buffer_size_total: INCOMING_BUFFER_SIZE_TOTAL,
            handshake_deadline: HANDSHAKE_DEADLINE,
            admission_deadline: ADMISSION_DEADLINE,
            max_preadmission_sessions: MAX_PREADMISSION_SESSIONS,
            max_per_source: MAX_PREADMISSION_PER_SOURCE,
            max_per_v6_48: MAX_PREADMISSION_PER_V6_48,
            max_admitted_sessions: MAX_ADMITTED_SESSIONS,
            max_admitted_per_source: MAX_ADMITTED_PER_SOURCE,
            max_admitted_per_v6_48: MAX_ADMITTED_PER_V6_48,
            max_admitted_per_v4_24: MAX_ADMITTED_PER_V4_24,
            admitted_first_session_reserve_permille: ADMITTED_FIRST_SESSION_RESERVE_PERMILLE,
            admitted_reserve_aggregate_cap: ADMITTED_RESERVE_AGGREGATE_CAP,
            stream_receive_window: STREAM_RECEIVE_WINDOW,
            receive_window: PREADMISSION_RECEIVE_WINDOW,
            admitted_receive_window: ADMITTED_RECEIVE_WINDOW,
            close_grace: CLOSE_GRACE,
            preadmission_rx_budget: PREADMISSION_RX_BUDGET,
            preadmission_bidi_streams: PREADMISSION_BIDI_STREAMS,
            preadmission_uni_streams: PREADMISSION_UNI_STREAMS,
        }
    }
}

/// Source bucket: one IPv4 address or one IPv6 /64 (IPv4-mapped IPv6 counts as IPv4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum SourceKey {
    V4([u8; 4]),
    V6Prefix64([u8; 8]),
}

/// Coarser IPv6 aggregate (/48).
type Prefix48 = [u8; 6];

impl SourceKey {
    pub(crate) fn of(ip: IpAddr) -> Self {
        match ip {
            IpAddr::V4(v4) => SourceKey::V4(v4.octets()),
            IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
                Some(v4) => SourceKey::V4(v4.octets()),
                None => {
                    let o = v6.octets();
                    SourceKey::V6Prefix64([o[0], o[1], o[2], o[3], o[4], o[5], o[6], o[7]])
                }
            },
        }
    }

    fn prefix24(self) -> Option<[u8; 3]> {
        match self {
            SourceKey::V4(o) => Some([o[0], o[1], o[2]]),
            SourceKey::V6Prefix64(_) => None,
        }
    }

    fn prefix48(self) -> Option<Prefix48> {
        match self {
            SourceKey::V4(_) => None,
            SourceKey::V6Prefix64(o) => Some([o[0], o[1], o[2], o[3], o[4], o[5]]),
        }
    }
}

#[derive(Default)]
struct LimiterState {
    pending: usize,
    pre: usize,
    admitted: usize,
    pre_by_source: HashMap<SourceKey, usize>,
    pre_by_v6_48: HashMap<Prefix48, usize>,
    admitted_by_source: HashMap<SourceKey, usize>,
    admitted_by_v6_48: HashMap<Prefix48, usize>,
    admitted_by_v4_24: HashMap<[u8; 3], usize>,
    /// Renewals admitted INSIDE the first-session reserve, per source (M2): each is exempt from the
    /// reserve only while it replaces an open same-source session, at most
    /// [`RESERVE_RENEWALS_PER_SOURCE`] at once, and they count against the aggregate cap per block.
    /// Each mark is an OUTSTANDING overlap: released when any same-source permit drops (the old
    /// connection went away). There is NO time-based release (it would turn "at most K at once" into
    /// "K per period"); marks are bounded by the maximum admission age, never held for the whole
    /// lifetime of the renewed connection.
    reserve_renewals_by_source: HashMap<SourceKey, Vec<u64>>,
    next_mark: u64,
}

/// Most renewal admissions one source may hold inside the first-session reserve at once.
pub const RESERVE_RENEWALS_PER_SOURCE: usize = 2;

/// A cloneable owned view of an endpoint's [`TransportCounters`].
#[derive(Clone)]
pub struct TransportCountersHandle(Arc<Limiter>);

impl TransportCountersHandle {
    pub fn get(&self) -> &TransportCounters {
        &self.0.counters
    }
}

/// Observable counters (no peer data). One counter per refusal reason.
#[derive(Debug, Default)]
pub struct TransportCounters {
    pub accepted: AtomicU64,
    pub refused_pending_cap: AtomicU64,
    /// Aggregate pre-admission pool exhausted.
    pub refused_pool: AtomicU64,
    /// Per-IPv4 / per-IPv6-/64 cap.
    pub refused_per_source: AtomicU64,
    /// Per-IPv6-/48 aggregate cap.
    pub refused_per_prefix: AtomicU64,
    /// All Retries sent (pressure + busy source).
    pub retries_sent: AtomicU64,
    /// Retries forced because the (unvalidated) source already holds slots.
    pub retries_source_busy: AtomicU64,
    pub handshake_deadline_closes: AtomicU64,
    pub handshake_failures: AtomicU64,
    /// Admission refused because the source already holds its share of ADMITTED sessions.
    pub refused_admitted_per_source: AtomicU64,
    /// Same, for the IPv6 /48 aggregate.
    pub refused_admitted_per_prefix: AtomicU64,
    /// Same, for the IPv4 /24 aggregate.
    pub refused_admitted_per_v4_24: AtomicU64,
    /// Admission refused because the pool is within its first-session reserve and the source
    /// already holds an admitted session.
    pub refused_admitted_reserve: AtomicU64,
    /// Accepted sessions nobody took before their admission deadline (closed 0x4146).
    pub accept_queue_deadline_closes: AtomicU64,
    /// Unadmitted connections closed for exceeding the pre-admission receive budget.
    pub preadmission_rx_budget_closes: AtomicU64,
}

/// Why a pre-admission slot was not granted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PreRefusal {
    Pool,
    PerSource,
    PerPrefix,
}

/// What the accept loop does with one `Incoming`.
pub(crate) enum Decision {
    /// Send a Retry (never charges any slot).
    Retry,
    Refuse(PreRefusal),
    RefusePending,
    Accept(PendingGuard, PreAdmissionPermit),
}

/// Aggregate, per-source and pending counters for one endpoint.
pub(crate) struct Limiter {
    limits: PreAdmissionLimits,
    state: Mutex<LimiterState>,
    pub(crate) counters: TransportCounters,
}

impl Limiter {
    pub(crate) fn new(limits: PreAdmissionLimits) -> Arc<Self> {
        Arc::new(Self {
            limits,
            state: Mutex::new(LimiterState::default()),
            counters: TransportCounters::default(),
        })
    }

    /// True when no pending, pre-admission, admitted or per-source slot is held.
    #[cfg(test)]
    pub(crate) fn is_idle(&self) -> bool {
        let s = self.state.lock().unwrap();
        s.pending == 0
            && s.pre == 0
            && s.admitted == 0
            && s.pre_by_source.is_empty()
            && s.pre_by_v6_48.is_empty()
            && s.admitted_by_source.is_empty()
            && s.admitted_by_v6_48.is_empty()
            && s.admitted_by_v4_24.is_empty()
    }

    pub(crate) fn pending_now(&self) -> usize {
        self.state.lock().unwrap().pending
    }
    #[cfg(test)]
    pub(crate) fn pre_now(&self) -> usize {
        self.state.lock().unwrap().pre
    }
    #[cfg(test)]
    pub(crate) fn admitted_now(&self) -> usize {
        self.state.lock().unwrap().admitted
    }

    pub(crate) fn try_pending(self: &Arc<Self>) -> Option<PendingGuard> {
        let mut s = self.state.lock().unwrap();
        if s.pending >= self.limits.max_pending_handshakes {
            return None;
        }
        s.pending += 1;
        Some(PendingGuard(self.clone()))
    }

    /// True when this source (its /64 or IPv4, or its IPv6 /48) already holds any slot.
    pub(crate) fn source_busy(&self, ip: IpAddr) -> bool {
        let key = SourceKey::of(ip);
        let s = self.state.lock().unwrap();
        s.pre_by_source.contains_key(&key)
            || key
                .prefix48()
                .is_some_and(|p| s.pre_by_v6_48.contains_key(&p))
    }

    /// Take a slot in the pre-admission pool (aggregate, per-source, per-/48).
    pub(crate) fn try_pre(self: &Arc<Self>, ip: IpAddr) -> Result<PreAdmissionPermit, PreRefusal> {
        let key = SourceKey::of(ip);
        let p48 = key.prefix48();
        let mut s = self.state.lock().unwrap();
        if s.pre >= self.limits.max_preadmission_sessions {
            return Err(PreRefusal::Pool);
        }
        let per = s.pre_by_source.get(&key).copied().unwrap_or(0);
        if per >= self.limits.max_per_source {
            return Err(PreRefusal::PerSource);
        }
        if let Some(p) = p48 {
            if s.pre_by_v6_48.get(&p).copied().unwrap_or(0) >= self.limits.max_per_v6_48 {
                return Err(PreRefusal::PerPrefix);
            }
            *s.pre_by_v6_48.entry(p).or_insert(0) += 1;
        }
        s.pre += 1;
        s.pre_by_source.insert(key, per + 1);
        Ok(PreAdmissionPermit {
            limiter: self.clone(),
            key,
            done: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        })
    }

    /// Decide what to do with an `Incoming`. Per-source slots are only ever charged to a
    /// VALIDATED address, except that an unvalidated source whose buckets are empty may take one
    /// slot; every further unvalidated Initial from a busy source gets a Retry instead, so spoofed
    /// Initials cannot fill the victim's buckets (a spoofer never completes the Retry).
    pub(crate) fn decide(self: &Arc<Self>, validated: bool, ip: IpAddr) -> Decision {
        let c = &self.counters;
        if !validated {
            if self.pending_now() >= self.limits.retry_threshold {
                c.retries_sent.fetch_add(1, Ordering::Relaxed);
                return Decision::Retry;
            }
            if self.source_busy(ip) {
                c.retries_sent.fetch_add(1, Ordering::Relaxed);
                c.retries_source_busy.fetch_add(1, Ordering::Relaxed);
                return Decision::Retry;
            }
        }
        let Some(pending) = self.try_pending() else {
            c.refused_pending_cap.fetch_add(1, Ordering::Relaxed);
            return Decision::RefusePending;
        };
        match self.try_pre(ip) {
            Ok(permit) => Decision::Accept(pending, permit),
            Err(why) => {
                let counter = match why {
                    PreRefusal::Pool => &c.refused_pool,
                    PreRefusal::PerSource => &c.refused_per_source,
                    PreRefusal::PerPrefix => &c.refused_per_prefix,
                };
                counter.fetch_add(1, Ordering::Relaxed);
                Decision::Refuse(why)
            }
        }
    }
}

/// RAII slot counted from `Incoming` until the handshake finishes.
pub(crate) struct PendingGuard(Arc<Limiter>);
impl Drop for PendingGuard {
    fn drop(&mut self) {
        let mut s = self.0.state.lock().unwrap();
        s.pending = s.pending.saturating_sub(1);
    }
}

/// RAII slot in the pre-admission pool (aggregate + per-source). Dropping releases it.
pub struct PreAdmissionPermit {
    limiter: Arc<Limiter>,
    key: SourceKey,
    /// Set when this permit is admitted or dropped; stops the receive-budget watchdog.
    done: Arc<std::sync::atomic::AtomicBool>,
}

/// The admitted pool is exhausted. Callers close the connection with
/// `(OVERLOAD_CODE, OVERLOAD_REASON)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Overload;

impl PreAdmissionPermit {
    /// Convert to an admitted slot (releases the pre-admission slot in all cases).
    pub fn admit(self) -> Result<AdmittedPermit, Overload> {
        self.admit_inner(false)
    }

    /// [`admit`](Self::admit) for a RENEWAL replacement of a session from the SAME source that is
    /// still admitted (make-before-break): it is exempt from the first-session reserve (the source
    /// already holds the predecessor and is not a newcomer), but not from any other cap.
    pub fn admit_renewal(self) -> Result<AdmittedPermit, Overload> {
        self.admit_inner(true)
    }

    fn admit_inner(self, renewal: bool) -> Result<AdmittedPermit, Overload> {
        self.done.store(true, Ordering::SeqCst);
        let limiter = self.limiter.clone();
        let key = self.key;
        let p48 = key.prefix48();
        let mut s = limiter.state.lock().unwrap();
        if s.admitted >= limiter.limits.max_admitted_sessions {
            // `self` drops below, releasing the pre-admission slot.
            return Err(Overload);
        }
        // First-session reserve: near-full, only NEWCOMERS get in - sources with no admitted
        // session whose network block (/24, /48) is not already well represented. A renewal of a
        // same-source session is not a newcomer.
        let reserve = limiter.limits.max_admitted_sessions
            * limiter.limits.admitted_first_session_reserve_permille
            / 1000;
        let mut reserve_renewal: Option<u64> = None;
        if s.admitted >= limiter.limits.max_admitted_sessions.saturating_sub(reserve) {
            if renewal {
                // A renewal is exempt from the reserve only while it replaces an OPEN session of
                // the same source, at most K per source, and within the aggregate cap per block.
                let block_renewals: usize = s
                    .reserve_renewals_by_source
                    .iter()
                    .filter(|(k, _)| {
                        (key.prefix24().is_some() && k.prefix24() == key.prefix24())
                            || (key.prefix24().is_none() && p48.is_some() && k.prefix48() == p48)
                    })
                    .map(|(_, m)| m.len())
                    .sum();
                if !s.admitted_by_source.contains_key(&key)
                    || s.reserve_renewals_by_source
                        .get(&key)
                        .map_or(0, |m| m.len())
                        >= RESERVE_RENEWALS_PER_SOURCE
                    || block_renewals >= limiter.limits.admitted_reserve_aggregate_cap
                {
                    limiter
                        .counters
                        .refused_admitted_reserve
                        .fetch_add(1, Ordering::Relaxed);
                    return Err(Overload);
                }
                let id = s.next_mark;
                s.next_mark += 1;
                reserve_renewal = Some(id);
            } else {
                let aggregate = match (key.prefix24(), p48) {
                    (Some(p), _) => s.admitted_by_v4_24.get(&p).copied().unwrap_or(0),
                    (None, Some(p)) => s.admitted_by_v6_48.get(&p).copied().unwrap_or(0),
                    (None, None) => 0,
                };
                if s.admitted_by_source.contains_key(&key)
                    || aggregate >= limiter.limits.admitted_reserve_aggregate_cap
                {
                    limiter
                        .counters
                        .refused_admitted_reserve
                        .fetch_add(1, Ordering::Relaxed);
                    return Err(Overload);
                }
            }
        }
        if let Some(p) = key.prefix24() {
            if s.admitted_by_v4_24.get(&p).copied().unwrap_or(0)
                >= limiter.limits.max_admitted_per_v4_24
            {
                limiter
                    .counters
                    .refused_admitted_per_v4_24
                    .fetch_add(1, Ordering::Relaxed);
                return Err(Overload);
            }
        }
        // The per-source cap applies to ADMITTED sessions too: a host cannot fill the pool.
        if s.admitted_by_source.get(&key).copied().unwrap_or(0)
            >= limiter.limits.max_admitted_per_source
        {
            limiter
                .counters
                .refused_admitted_per_source
                .fetch_add(1, Ordering::Relaxed);
            return Err(Overload);
        }
        if let Some(p) = p48 {
            if s.admitted_by_v6_48.get(&p).copied().unwrap_or(0)
                >= limiter.limits.max_admitted_per_v6_48
            {
                limiter
                    .counters
                    .refused_admitted_per_prefix
                    .fetch_add(1, Ordering::Relaxed);
                return Err(Overload);
            }
            *s.admitted_by_v6_48.entry(p).or_insert(0) += 1;
        }
        if let Some(p) = key.prefix24() {
            *s.admitted_by_v4_24.entry(p).or_insert(0) += 1;
        }
        s.admitted += 1;
        *s.admitted_by_source.entry(key).or_insert(0) += 1;
        if let Some(id) = reserve_renewal {
            s.reserve_renewals_by_source
                .entry(key)
                .or_default()
                .push(id);
        }
        drop(s);
        Ok(AdmittedPermit {
            limiter,
            key,
            reserve_renewal,
        })
    }
}

impl Drop for PreAdmissionPermit {
    fn drop(&mut self) {
        self.done.store(true, Ordering::SeqCst);
        let mut s = self.limiter.state.lock().unwrap();
        s.pre = s.pre.saturating_sub(1);
        if let Some(n) = s.pre_by_source.get_mut(&self.key) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                s.pre_by_source.remove(&self.key);
            }
        }
        if let Some(p) = self.key.prefix48() {
            if let Some(n) = s.pre_by_v6_48.get_mut(&p) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    s.pre_by_v6_48.remove(&p);
                }
            }
        }
    }
}

/// RAII slot in the admitted pool (separate from the pre-admission pool).
pub struct AdmittedPermit {
    limiter: Arc<Limiter>,
    key: SourceKey,
    reserve_renewal: Option<u64>,
}
impl Drop for AdmittedPermit {
    fn drop(&mut self) {
        let mut s = self.limiter.state.lock().unwrap();
        s.admitted = s.admitted.saturating_sub(1);
        // The overlap ends when a same-source permit drops: release this permit's own mark, else
        // the oldest outstanding one of the source.
        if let Some(marks) = s.reserve_renewals_by_source.get_mut(&self.key) {
            let at = self
                .reserve_renewal
                .and_then(|id| marks.iter().position(|m| *m == id))
                .unwrap_or(0);
            if !marks.is_empty() {
                marks.remove(at);
            }
            if marks.is_empty() {
                s.reserve_renewals_by_source.remove(&self.key);
            }
        }
        if let Some(n) = s.admitted_by_source.get_mut(&self.key) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                s.admitted_by_source.remove(&self.key);
            }
        }
        if let Some(p) = self.key.prefix24() {
            if let Some(n) = s.admitted_by_v4_24.get_mut(&p) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    s.admitted_by_v4_24.remove(&p);
                }
            }
        }
        if let Some(p) = self.key.prefix48() {
            if let Some(n) = s.admitted_by_v6_48.get_mut(&p) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    s.admitted_by_v6_48.remove(&p);
                }
            }
        }
    }
}

impl fmt::Debug for PreAdmissionPermit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PreAdmissionPermit")
    }
}
impl fmt::Debug for AdmittedPermit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AdmittedPermit")
    }
}

// ------------------------------------------------------------------------------------------
// Session closer
// ------------------------------------------------------------------------------------------

/// Cloneable handle that can close the connection with an application code and a FIXED reason.
///
/// `close` signals cancellation immediately (see [`SessionCloser::cancelled`]) and force-closes the
/// QUIC connection after a short grace, so a peer that never reacts to the WebTransport close
/// capsule cannot keep receiving media.
#[derive(Clone)]
pub struct SessionCloser {
    session: web_transport::Session,
    conn: quinn::Connection,
    mode: TransportMode,
    grace: Duration,
    admitted_receive_window: u32,
    cancel: Arc<tokio::sync::watch::Sender<bool>>,
}

impl SessionCloser {
    fn new(
        session: web_transport::Session,
        conn: quinn::Connection,
        mode: TransportMode,
        grace: Duration,
        admitted_receive_window: u32,
    ) -> Self {
        Self {
            session,
            conn,
            mode,
            grace,
            admitted_receive_window,
            cancel: Arc::new(tokio::sync::watch::channel(false).0),
        }
    }

    /// Close with an application code. `reason` is `'static` so only fixed tokens can be sent (R14).
    /// Signals [`cancelled`](Self::cancelled) at once; the WebTransport capsule is sent, and the
    /// connection is force-closed after the configured grace if the peer has not gone away.
    pub fn close(&self, code: u32, reason: &'static str) {
        self.cancel.send_replace(true);
        self.session.close(code, reason);
        if self.mode == TransportMode::RawQuic {
            // `Session::close` already closed the QUIC connection in raw mode.
            return;
        }
        let wire = wire_code(Some(self.mode), code);
        let conn = self.conn.clone();
        let grace = self.grace;
        match tokio::runtime::Handle::try_current() {
            Ok(h) => {
                h.spawn(async move {
                    tokio::time::sleep(grace).await;
                    conn.close(wire, reason.as_bytes());
                });
            }
            Err(_) => conn.close(wire, reason.as_bytes()),
        }
    }

    /// Resolves once `close` has been called on any clone, or the QUIC connection is gone. Per
    /// session tasks `select!` on this to stop serving media immediately.
    pub async fn cancelled(&self) {
        let mut rx = self.cancel.subscribe();
        tokio::select! {
            _ = rx.wait_for(|v| *v) => {}
            _ = self.conn.closed() => {}
        }
    }

    /// True once `close` was called or the connection has closed.
    pub fn is_closing(&self) -> bool {
        *self.cancel.borrow() || self.conn.close_reason().is_some()
    }

    /// Raise the peer-opened stream limits after admission (pre-admission limits are small).
    pub fn raise_stream_limits(&self, bidi: u32, uni: u32) {
        self.conn
            .set_max_concurrent_bi_streams(quinn::VarInt::from_u32(bidi));
        self.conn
            .set_max_concurrent_uni_streams(quinn::VarInt::from_u32(uni));
    }

    /// Raise the connection-level receive window from the small pre-admission value to the
    /// admitted value (`PreAdmissionLimits::admitted_receive_window`, default 1 MiB). The
    /// per-stream window stays at its fixed 64 KiB (quinn cannot change it per connection).
    pub fn raise_receive_limits(&self) {
        self.conn
            .set_receive_window(quinn::VarInt::from_u32(self.admitted_receive_window));
    }
}

impl fmt::Debug for SessionCloser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionCloser")
    }
}

// ------------------------------------------------------------------------------------------
// Shared TLS / transport configuration
// ------------------------------------------------------------------------------------------

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Bytes one connection may have written but not yet acknowledged. quinn keeps a copy of them for
/// EACH viewer, and its default allows 10 MB. 1 MiB still carries 80 Mbit/s at 100 ms round trip.
pub const SERVER_SEND_WINDOW: u64 = 1024 * 1024;

/// Server transport config: pre-admission stream limits, EXPLICIT receive windows (quinn's
/// defaults are 1.25 MB per stream and an unbounded connection window) and send window.
pub(crate) fn server_transport_config(limits: &PreAdmissionLimits) -> quinn::TransportConfig {
    let mut t = transport_config();
    t.max_concurrent_bidi_streams(quinn::VarInt::from_u32(limits.preadmission_bidi_streams));
    t.max_concurrent_uni_streams(quinn::VarInt::from_u32(limits.preadmission_uni_streams));
    t.stream_receive_window(quinn::VarInt::from_u32(limits.stream_receive_window));
    t.receive_window(quinn::VarInt::from_u32(limits.receive_window));
    t.send_window(SERVER_SEND_WINDOW);
    t
}

/// Client transport config: explicit receive windows sized for media (the client receives it).
pub(crate) fn client_transport_config() -> quinn::TransportConfig {
    let mut t = transport_config();
    t.stream_receive_window(quinn::VarInt::from_u32(CLIENT_STREAM_RECEIVE_WINDOW));
    t.receive_window(quinn::VarInt::from_u32(CLIENT_RECEIVE_WINDOW));
    t
}

fn transport_config() -> quinn::TransportConfig {
    // Same values moq-native-ietf's private `build_transport_config` uses.
    let mut t = quinn::TransportConfig::default();
    t.max_idle_timeout(Some(Duration::from_secs(10).try_into().unwrap()));
    t.keep_alive_interval(Some(Duration::from_secs(4)));
    t.congestion_controller_factory(Arc::new(quinn::congestion::BbrConfig::default()));
    t.mtu_discovery_config(None);
    t
}

#[cfg(feature = "dev-tls-keylog")]
mod dev_keylog {
    use std::io::Write;
    use std::sync::Mutex;

    /// Development-only NSS key log, enabled ONLY by the `dev-tls-keylog` feature plus the env var
    /// `HM_DEV_TLS_KEYLOG_FILE`. Never reads `SSLKEYLOGFILE`.
    #[derive(Debug)]
    pub(super) struct DevKeyLog(Mutex<std::fs::File>);

    impl DevKeyLog {
        pub(super) fn from_env() -> Option<Self> {
            let path = std::env::var_os("HM_DEV_TLS_KEYLOG_FILE")?;
            let f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .ok()?;
            Some(Self(Mutex::new(f)))
        }
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    impl rustls::KeyLog for DevKeyLog {
        fn log(&self, label: &str, client_random: &[u8], secret: &[u8]) {
            if let Ok(mut f) = self.0.lock() {
                let _ = writeln!(f, "{label} {} {}", hex(client_random), hex(secret));
            }
        }
    }
}

#[cfg(feature = "dev-tls-keylog")]
fn apply_dev_keylog(key_log: &mut Arc<dyn rustls::KeyLog>) {
    if let Some(k) = dev_keylog::DevKeyLog::from_env() {
        *key_log = Arc::new(k);
    }
}
#[cfg(not(feature = "dev-tls-keylog"))]
fn apply_dev_keylog(_key_log: &mut Arc<dyn rustls::KeyLog>) {}

pub(crate) fn server_tls_config(
    chain: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
) -> Result<rustls::ServerConfig, TransportError> {
    let mut cfg = rustls::ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|_| TransportError::Config("TLS 1.3 unavailable"))?
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .map_err(|_| TransportError::Config("certificate/key rejected"))?;
    cfg.max_early_data_size = 0;
    cfg.send_tls13_tickets = 0;
    cfg.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
    cfg.alpn_protocols = vec![WT_ALPN.to_vec(), moq_transport::setup::ALPN.to_vec()];
    apply_dev_keylog(&mut cfg.key_log);
    Ok(cfg)
}

pub(crate) fn client_tls_config(
    verifier: Arc<dyn ServerCertVerifier>,
) -> Result<rustls::ClientConfig, TransportError> {
    let mut cfg = rustls::ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|_| TransportError::Config("TLS 1.3 unavailable"))?
        .with_root_certificates(rustls::RootCertStore::empty())
        .with_no_client_auth();
    cfg.dangerous().set_certificate_verifier(verifier);
    cfg.enable_early_data = false;
    cfg.resumption = Resumption::disabled();
    apply_dev_keylog(&mut cfg.key_log);
    Ok(cfg)
}

fn load_pem(
    cert: &Path,
    key: &Path,
) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>), TransportError> {
    let chain: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(cert)
        .map_err(|_| TransportError::Config("cannot read certificate file"))?
        .collect::<Result<_, _>>()
        .map_err(|_| TransportError::Config("invalid certificate PEM"))?;
    if chain.is_empty() {
        return Err(TransportError::Config("no certificate found"));
    }
    let key = PrivateKeyDer::from_pem_file(key)
        .map_err(|_| TransportError::Config("cannot read private key"))?;
    Ok((chain, key))
}

// ------------------------------------------------------------------------------------------
// Server
// ------------------------------------------------------------------------------------------

/// A fully handshaken inbound connection: exactly one session, its binding, and the limits state.
pub struct AcceptedSession {
    pub session: web_transport::Session,
    pub transport: TransportMode,
    pub binding: ChannelBinding,
    pub remote: SocketAddr,
    /// Connection sequence number, unique across every endpoint in this process.
    pub conn_seq: u64,
    /// Admission deadline for NF-2 (`Incoming` time + `admission_deadline`).
    pub deadline: Instant,
    pub closer: SessionCloser,
    /// Pre-admission slot; convert with [`PreAdmissionPermit::admit`] at admission.
    pub permit: PreAdmissionPermit,
}

impl fmt::Debug for AcceptedSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AcceptedSession")
            .field("transport", &self.transport)
            .field("conn_seq", &self.conn_seq)
            .finish_non_exhaustive()
    }
}

struct ServerShared {
    limiter: Arc<Limiter>,
    limits: PreAdmissionLimits,
    identity: TransportIdentity,
}

/// Owned QUIC server endpoint (both ALPNs) with bounded pre-admission resources.
pub struct ServerEndpoint {
    endpoint: quinn::Endpoint,
    local_addr: SocketAddr,
    shared: Arc<ServerShared>,
    queue: Arc<AcceptQueue>,
    task: JoinHandle<()>,
    /// The same configuration with room for no new connection; installed when this handle drops.
    closed_config: quinn::ServerConfig,
}

impl ServerEndpoint {
    /// Bind and start the owned accept loop. Must be called inside a tokio runtime.
    pub fn bind(
        addr: SocketAddr,
        cert: &Path,
        key: &Path,
        limits: PreAdmissionLimits,
    ) -> Result<Self, TransportError> {
        let (chain, key) = load_pem(cert, key)?;
        let identity = fingerprint_of_der_cert(chain[0].as_ref());
        let tls = server_tls_config(chain, key)?;
        let quic_tls = QuicServerConfig::try_from(tls)
            .map_err(|_| TransportError::Config("TLS config unusable for QUIC"))?;

        let transport = server_transport_config(&limits);
        let mut server_config = quinn::ServerConfig::with_crypto(Arc::new(quic_tls));
        server_config.transport_config(Arc::new(transport));
        server_config.max_incoming(limits.max_incoming);
        server_config.incoming_buffer_size(limits.incoming_buffer_size);
        server_config.incoming_buffer_size_total(limits.incoming_buffer_size_total);

        let mut closed_config = server_config.clone();
        closed_config.max_incoming(0);
        let endpoint = quinn::Endpoint::server(server_config, addr)
            .map_err(|e| TransportError::Io(e.kind().to_string()))?;
        let local_addr = endpoint
            .local_addr()
            .map_err(|e| TransportError::Io(e.kind().to_string()))?;

        let shared = Arc::new(ServerShared {
            limiter: Limiter::new(limits.clone()),
            limits,
            identity,
        });
        let queue = Arc::new(AcceptQueue::default());
        let task = tokio::spawn(accept_loop(endpoint.clone(), shared.clone(), queue.clone()));
        Ok(Self {
            endpoint,
            local_addr,
            shared,
            queue,
            task,
            closed_config,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// The fingerprint of the certificate this endpoint presents.
    pub fn identity(&self) -> &TransportIdentity {
        &self.shared.identity
    }

    /// Next fully handshaken connection (QUIC + TLS + WebTransport CONNECT / raw QUIC), or `None`
    /// once the endpoint has shut down.
    ///
    /// A connection nobody takes before its admission deadline is closed with 0x4146
    /// `hm-admission/deadline` and its pool slots are released; it is never returned.
    pub async fn accept(&mut self) -> Option<AcceptedSession> {
        loop {
            let notified = self.queue.notify.notified();
            tokio::pin!(notified);
            // Register interest before checking, so a push between check and await is not missed.
            notified.as_mut().enable();
            let slot = self.queue.items.lock().unwrap().pop_front();
            match slot {
                Some(slot) => {
                    if let Some(accepted) = slot.take() {
                        return Some(accepted);
                    }
                    // Expired (already closed): look at the next one.
                }
                None => {
                    if self.queue.closed.load(Ordering::SeqCst) {
                        return None;
                    }
                    notified.await;
                }
            }
        }
    }

    /// An owned handle on the counters (outlives the endpoint handle; for stats views).
    pub fn counters_handle(&self) -> TransportCountersHandle {
        TransportCountersHandle(self.shared.limiter.clone())
    }

    /// Counters for refusals / retries / deadline closes.
    pub fn counters(&self) -> &TransportCounters {
        &self.shared.limiter.counters
    }

    /// Open QUIC connections on this endpoint (quinn's own count; 0 once every peer is gone).
    pub fn open_connections(&self) -> usize {
        self.endpoint.open_connections()
    }

    /// Handshakes currently in flight (counted from `Incoming`).
    pub fn pending_handshakes(&self) -> usize {
        self.shared.limiter.pending_now()
    }
}

impl Drop for ServerEndpoint {
    fn drop(&mut self) {
        // Stop accepting and abort in-flight handshakes. Established connections keep running
        // (they hold their own endpoint reference), exactly like dropping moq-native's `Server`.
        self.task.abort();
        // New dials are refused (`CONNECTION_REFUSED`, retryable). The config is replaced, never
        // removed: quinn-proto 0.11 panics on a datagram for a connection that nobody accepted yet
        // if there is none, and that panic takes the whole process down.
        self.endpoint
            .set_server_config(Some(self.closed_config.clone()));
    }
}

/// Accepted sessions waiting for `ServerEndpoint::accept`, each with its own deadline timer.
#[derive(Default)]
struct AcceptQueue {
    items: Mutex<std::collections::VecDeque<Arc<QueuedSession>>>,
    notify: Notify,
    closed: std::sync::atomic::AtomicBool,
}

impl AcceptQueue {
    fn push(&self, slot: Arc<QueuedSession>) {
        let mut q = self.items.lock().unwrap();
        // Drop entries that already expired so the queue stays bounded by live permits.
        q.retain(|s| s.is_live());
        q.push_back(slot);
        drop(q);
        self.notify.notify_one();
    }
}

/// One queued session: whoever takes it first (the acceptor or the deadline timer) wins.
struct QueuedSession {
    inner: Mutex<Option<AcceptedSession>>,
    /// Signalled when the session is taken (by the acceptor or the timer), so its deadline timer
    /// ends at once instead of sleeping until the deadline.
    gone: Notify,
}

impl QueuedSession {
    fn take(&self) -> Option<AcceptedSession> {
        let taken = self.inner.lock().unwrap().take();
        if taken.is_some() {
            self.gone.notify_one();
        }
        taken
    }
    fn is_live(&self) -> bool {
        self.inner.lock().unwrap().is_some()
    }
}

/// Marks the queue closed when the accept loop ends, so `accept()` returns `None`.
struct CloseQueueOnDrop(Arc<AcceptQueue>);
impl Drop for CloseQueueOnDrop {
    fn drop(&mut self) {
        self.0.closed.store(true, Ordering::SeqCst);
        self.0.notify.notify_waiters();
        self.0.notify.notify_one();
    }
}

async fn accept_loop(
    endpoint: quinn::Endpoint,
    shared: Arc<ServerShared>,
    queue: Arc<AcceptQueue>,
) {
    let _close = CloseQueueOnDrop(queue.clone());
    let mut tasks: JoinSet<()> = JoinSet::new();
    loop {
        tokio::select! {
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else { break };
                on_incoming(incoming, &shared, &queue, &mut tasks);
            }
            Some(_) = tasks.join_next(), if !tasks.is_empty() => {}
        }
    }
}

fn on_incoming(
    incoming: quinn::Incoming,
    shared: &Arc<ServerShared>,
    queue: &Arc<AcceptQueue>,
    tasks: &mut JoinSet<()>,
) {
    let started = Instant::now();
    let limiter = &shared.limiter;
    let remote = incoming.remote_address();

    let (pending, permit) = match limiter.decide(incoming.remote_address_validated(), remote.ip()) {
        Decision::Retry => {
            if let Err(e) = incoming.retry() {
                e.into_incoming().refuse();
            }
            return;
        }
        Decision::Refuse(why) => {
            tracing::debug!(?why, "refusing incoming connection");
            incoming.refuse();
            return;
        }
        Decision::RefusePending => {
            incoming.refuse();
            return;
        }
        Decision::Accept(pending, permit) => (pending, permit),
    };
    let Ok(connecting) = incoming.accept() else {
        return;
    };

    let shared = shared.clone();
    let queue = queue.clone();
    tasks.spawn(async move {
        let deadline = started + shared.limits.handshake_deadline;
        let outcome = server_handshake(connecting, deadline, &shared).await;
        drop(pending);
        match outcome {
            Ok(h) => {
                shared
                    .limiter
                    .counters
                    .accepted
                    .fetch_add(1, Ordering::Relaxed);
                spawn_rx_watchdog(h.conn.clone(), permit.done.clone(), shared.clone());
                let accepted = AcceptedSession {
                    closer: SessionCloser::new(
                        h.session.clone(),
                        h.conn,
                        h.binding.mode,
                        shared.limits.close_grace,
                        shared.limits.admitted_receive_window,
                    ),
                    session: h.session,
                    transport: h.binding.mode,
                    binding: h.binding,
                    remote,
                    conn_seq: GLOBAL_CONN_SEQ.fetch_add(1, Ordering::Relaxed),
                    deadline: started + shared.limits.admission_deadline,
                    permit,
                };
                let deadline = accepted.deadline;
                let closer = accepted.closer.clone();
                let slot = Arc::new(QueuedSession {
                    inner: Mutex::new(Some(accepted)),
                    gone: Notify::new(),
                });
                queue.push(slot.clone());
                // Nobody may take it in time (a publisher busy with another peer): the deadline
                // timer closes it and releases its pool slots instead of leaving it queued.
                let timer_shared = shared.clone();
                // The timer must not outlive the session: it ends when the session is taken, when
                // the connection goes away (the untaken session is then dropped, freeing its
                // permit), or at the deadline.
                tokio::spawn(async move {
                    tokio::select! {
                        _ = slot.gone.notified() => {}
                        _ = closer.cancelled() => {
                            drop(slot.take());
                        }
                        _ = tokio::time::sleep_until(deadline) => {
                            if let Some(expired) = slot.take() {
                                timer_shared
                                    .limiter
                                    .counters
                                    .accept_queue_deadline_closes
                                    .fetch_add(1, Ordering::Relaxed);
                                expired.closer.close(OVERLOAD_CODE, DEADLINE_REASON);
                            }
                        }
                    }
                });
            }
            Err(()) => drop(permit),
        }
    });
}

/// Closes an unadmitted connection that has received more than `preadmission_rx_budget` bytes.
/// Polled, so the overshoot is the link rate times (the 20 ms interval plus any timer or scheduling
/// delay), not zero and not "one window"; it ends as soon as the permit is admitted or dropped.
fn spawn_rx_watchdog(
    conn: quinn::Connection,
    done: Arc<std::sync::atomic::AtomicBool>,
    shared: Arc<ServerShared>,
) {
    let budget = shared.limits.preadmission_rx_budget;
    let mode = alpn_mode(&conn);
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = tokio::time::sleep(RX_WATCHDOG_INTERVAL) => {}
                _ = conn.closed() => return,
            }
            if done.load(Ordering::SeqCst) {
                return;
            }
            if conn.stats().udp_rx.bytes > budget {
                shared
                    .limiter
                    .counters
                    .preadmission_rx_budget_closes
                    .fetch_add(1, Ordering::Relaxed);
                conn.close(wire_code(mode, OVERLOAD_CODE), OVERLOAD_REASON.as_bytes());
                return;
            }
        }
    });
}

struct Handshaken {
    session: web_transport::Session,
    conn: quinn::Connection,
    binding: ChannelBinding,
}

async fn server_handshake(
    connecting: quinn::Connecting,
    deadline: Instant,
    shared: &ServerShared,
) -> Result<Handshaken, ()> {
    let counters = &shared.limiter.counters;
    let conn = match tokio::time::timeout_at(deadline, connecting).await {
        Ok(Ok(c)) => c,
        Ok(Err(_)) => {
            counters.handshake_failures.fetch_add(1, Ordering::Relaxed);
            return Err(());
        }
        Err(_) => {
            // No connection object exists to close; dropping `connecting` abandons it.
            counters
                .handshake_deadline_closes
                .fetch_add(1, Ordering::Relaxed);
            return Err(());
        }
    };
    let setup = tokio::time::timeout_at(deadline, server_session(&conn, &shared.identity)).await;
    match setup {
        Ok(Ok((session, binding))) => Ok(Handshaken {
            session,
            conn,
            binding,
        }),
        Ok(Err(_)) => {
            counters.handshake_failures.fetch_add(1, Ordering::Relaxed);
            conn.close(
                wire_code(alpn_mode(&conn), 0),
                HANDSHAKE_FAILED_REASON.as_bytes(),
            );
            Err(())
        }
        Err(_) => {
            counters
                .handshake_deadline_closes
                .fetch_add(1, Ordering::Relaxed);
            conn.close(
                wire_code(alpn_mode(&conn), OVERLOAD_CODE),
                DEADLINE_REASON.as_bytes(),
            );
            Err(())
        }
    }
}

/// Runs `Request::accept`/`respond` (or the raw path) EXACTLY ONCE for this connection.
async fn server_session(
    conn: &quinn::Connection,
    local: &TransportIdentity,
) -> Result<(web_transport::Session, ChannelBinding), TransportError> {
    let alpn = conn
        .handshake_data()
        .and_then(|d| d.downcast::<HandshakeData>().ok())
        .and_then(|d| d.protocol)
        .ok_or(TransportError::Alpn)?;
    let (session, mode) = if alpn == WT_ALPN {
        let request = web_transport_quinn::Request::accept(conn.clone())
            .await
            .map_err(|_| TransportError::Session)?;
        let response = if request
            .protocols
            .iter()
            .any(|p| p.as_str() == MOQT_PROTOCOL)
        {
            web_transport_quinn::proto::ConnectResponse::OK.with_protocol(MOQT_PROTOCOL)
        } else {
            web_transport_quinn::proto::ConnectResponse::OK
        };
        let s = request
            .respond(response)
            .await
            .map_err(|_| TransportError::Session)?;
        (s, TransportMode::WebTransport)
    } else if alpn == moq_transport::setup::ALPN {
        let url = Url::parse("moqt://localhost").map_err(|_| TransportError::Session)?;
        let s = web_transport_quinn::Session::raw(
            conn.clone(),
            url,
            web_transport_quinn::proto::ConnectResponse::default(),
        );
        (s, TransportMode::RawQuic)
    } else {
        return Err(TransportError::Alpn);
    };
    // Handshake is complete: read the exporter from the SAME connection the session wraps.
    let binding = ChannelBinding::new(mode, export(conn, mode)?, Some(*local), None)?;
    Ok((web_transport::Session::from(session), binding))
}

// ------------------------------------------------------------------------------------------
// Client
// ------------------------------------------------------------------------------------------

/// A connected, pinned client session.
pub struct PinnedConnection {
    pub(crate) session: web_transport::Session,
    pub(crate) transport: TransportMode,
    pub(crate) binding: ChannelBinding,
    pub(crate) verified_peer: VerifiedPeer,
    pub(crate) closer: SessionCloser,
}

impl PinnedConnection {
    /// Validated constructor (only the client `connect` path calls it): the binding must be a
    /// client-side binding in the same mode, naming exactly the verified peer.
    fn new(
        session: web_transport::Session,
        binding: ChannelBinding,
        verified_peer: VerifiedPeer,
        closer: SessionCloser,
    ) -> Result<Self, TransportError> {
        if binding.peer_fp != Some(verified_peer.identity) || binding.local_fp.is_some() {
            return Err(TransportError::PinMismatch);
        }
        Ok(Self {
            session,
            transport: binding.mode,
            binding,
            verified_peer,
            closer,
        })
    }

    pub fn session(&self) -> &web_transport::Session {
        &self.session
    }
    pub fn transport(&self) -> TransportMode {
        self.transport
    }
    pub fn binding(&self) -> &ChannelBinding {
        &self.binding
    }
    pub fn verified_peer(&self) -> &VerifiedPeer {
        &self.verified_peer
    }
    pub fn closer(&self) -> &SessionCloser {
        &self.closer
    }
}

impl fmt::Debug for PinnedConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PinnedConnection")
            .field("transport", &self.transport)
            .finish_non_exhaustive()
    }
}

/// Owned QUIC client endpoint. Every connection is verified against the pinned certificate
/// fingerprint; resumption is disabled so that holds for every connection.
pub struct ClientEndpoint {
    endpoint: quinn::Endpoint,
    tls: Arc<rustls::ClientConfig>,
    transport: Arc<quinn::TransportConfig>,
    ipv6: bool,
    connect_timeout: Duration,
    /// `Some` for pinned endpoints. `None` only for the test-only unpinned constructor.
    expected: Option<TransportIdentity>,
}

impl ClientEndpoint {
    /// The only production constructor: connections succeed only for `expected`.
    pub fn new_pinned(expected: TransportIdentity) -> Result<Self, TransportError> {
        let verifier = Arc::new(PinnedFingerprintVerifier::new(expected, provider()));
        Self::build(verifier, Some(expected))
    }

    /// Pinned client that sends from a specific local address (multi-homed hosts; also how the
    /// tests present several distinct sources on loopback).
    pub fn new_pinned_bound(
        expected: TransportIdentity,
        local: SocketAddr,
    ) -> Result<Self, TransportError> {
        let verifier = Arc::new(PinnedFingerprintVerifier::new(expected, provider()));
        Self::build_with(verifier, Some(expected), Some(local))
    }

    /// TEST ONLY: blanket-trust any certificate. Not compiled into production builds.
    #[cfg(any(test, feature = "test-insecure"))]
    pub fn new_unpinned_for_tests() -> Result<Self, TransportError> {
        Self::build(Arc::new(insecure::AcceptAnyCert(provider())), None)
    }

    fn build(
        verifier: Arc<dyn ServerCertVerifier>,
        expected: Option<TransportIdentity>,
    ) -> Result<Self, TransportError> {
        Self::build_with(verifier, expected, None)
    }

    fn build_with(
        verifier: Arc<dyn ServerCertVerifier>,
        expected: Option<TransportIdentity>,
        local: Option<SocketAddr>,
    ) -> Result<Self, TransportError> {
        let tls = client_tls_config(verifier)?;
        if let Some(local) = local {
            let endpoint = quinn::Endpoint::client(local)
                .map_err(|e| TransportError::Io(e.kind().to_string()))?;
            return Ok(Self {
                endpoint,
                tls: Arc::new(tls),
                transport: Arc::new(client_transport_config()),
                ipv6: local.is_ipv6(),
                connect_timeout: CONNECT_TIMEOUT,
                expected,
            });
        }
        // Prefer IPv6 (dual-stack), fall back to IPv4-only sandboxes (as the old client did).
        let (endpoint, ipv6) = match quinn::Endpoint::client("[::]:0".parse().unwrap()) {
            Ok(e) => (e, true),
            Err(_) => (
                quinn::Endpoint::client("0.0.0.0:0".parse().unwrap())
                    .map_err(|e| TransportError::Io(e.kind().to_string()))?,
                false,
            ),
        };
        Ok(Self {
            endpoint,
            tls: Arc::new(tls),
            transport: Arc::new(client_transport_config()),
            ipv6,
            connect_timeout: CONNECT_TIMEOUT,
            expected,
        })
    }

    /// Bound QUIC + TLS + CONNECT + exporter (default [`CONNECT_TIMEOUT`], an engineering default).
    pub fn with_connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout;
        self
    }

    /// Connect to `url` (`https://` = WebTransport/h3, `moqt://` = raw QUIC).
    pub async fn connect(&self, url: &Url) -> Result<PinnedConnection, TransportError> {
        match tokio::time::timeout(self.connect_timeout, self.connect_inner(url)).await {
            Ok(r) => r,
            Err(_) => Err(TransportError::ConnectTimeout),
        }
    }

    async fn connect_inner(&self, url: &Url) -> Result<PinnedConnection, TransportError> {
        let (alpn, mode) = match url.scheme() {
            "https" => (WT_ALPN.to_vec(), TransportMode::WebTransport),
            "moqt" => (moq_transport::setup::ALPN.to_vec(), TransportMode::RawQuic),
            _ => return Err(TransportError::Config("url scheme must be https or moqt")),
        };
        let host = match url.host().ok_or(TransportError::Config("missing host"))? {
            url::Host::Domain(d) => d.to_string(),
            url::Host::Ipv4(ip) => ip.to_string(),
            url::Host::Ipv6(ip) => ip.to_string(),
        };
        let port = url.port().unwrap_or(443);
        let addr = self.resolve(&host, port).await?;

        let mut tls = (*self.tls).clone();
        tls.alpn_protocols = vec![alpn];
        let quic_tls = QuicClientConfig::try_from(tls)
            .map_err(|_| TransportError::Config("TLS config unusable for QUIC"))?;
        let mut config = quinn::ClientConfig::new(Arc::new(quic_tls));
        config.transport_config(self.transport.clone());

        let conn = self
            .endpoint
            .connect_with(config, addr, &host)
            .map_err(|_| TransportError::Connect)?
            .await
            .map_err(|e| classify_connection_error(&e))?;
        // Defence in depth: the verifier already pinned this; re-check on the live connection.
        let observed = peer_cert_fp(&conn).ok_or(TransportError::PinMismatch)?;
        if let Some(expected) = &self.expected {
            if &observed != expected {
                conn.close(0u32.into(), b"hm-transport/pin");
                return Err(TransportError::PinMismatch);
            }
        }

        let session = match mode {
            TransportMode::WebTransport => {
                let request = web_transport_quinn::proto::ConnectRequest::new(url.clone())
                    .with_protocol(MOQT_PROTOCOL);
                match web_transport_quinn::Session::connect(conn.clone(), request).await {
                    Ok(s) => s,
                    Err(_) => {
                        // Give a peer's close code a moment to land, then classify it.
                        let _ =
                            tokio::time::timeout(Duration::from_millis(100), conn.closed()).await;
                        return Err(classify_peer_close(&conn).unwrap_or(TransportError::Session));
                    }
                }
            }
            TransportMode::RawQuic => web_transport_quinn::Session::raw(
                conn.clone(),
                url.clone(),
                web_transport_quinn::proto::ConnectResponse::default(),
            ),
        };
        let binding = ChannelBinding::new(mode, export(&conn, mode)?, None, Some(observed))?;
        let session = web_transport::Session::from(session);
        let closer = SessionCloser::new(
            session.clone(),
            conn,
            mode,
            CLOSE_GRACE,
            ADMITTED_RECEIVE_WINDOW,
        );
        PinnedConnection::new(session, binding, VerifiedPeer::new(observed), closer)
    }

    async fn resolve(&self, host: &str, port: u16) -> Result<SocketAddr, TransportError> {
        if let Ok(ip) = host.parse::<IpAddr>() {
            return Ok(SocketAddr::new(ip, port));
        }
        let mut addrs = tokio::net::lookup_host((host, port))
            .await
            .map_err(|_| TransportError::Connect)?;
        addrs
            .find(|a| self.ipv6 || a.is_ipv4())
            .ok_or(TransportError::Connect)
    }
}

#[cfg(any(test, feature = "test-insecure"))]
mod insecure {
    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::crypto::CryptoProvider;
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    use rustls::{DigitallySignedStruct, SignatureScheme};
    use std::sync::Arc;

    /// TEST ONLY blanket-trust verifier (the old `disable_verify` behaviour).
    #[derive(Debug)]
    pub(super) struct AcceptAnyCert(pub(super) Arc<CryptoProvider>);

    impl ServerCertVerifier for AcceptAnyCert {
        fn verify_server_cert(
            &self,
            _: &CertificateDer<'_>,
            _: &[CertificateDer<'_>],
            _: &ServerName<'_>,
            _: &[u8],
            _: UnixTime,
        ) -> Result<ServerCertVerified, rustls::Error> {
            Ok(ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(
            &self,
            m: &[u8],
            c: &CertificateDer<'_>,
            d: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls12_signature(
                m,
                c,
                d,
                &self.0.signature_verification_algorithms,
            )
        }
        fn verify_tls13_signature(
            &self,
            m: &[u8],
            c: &CertificateDer<'_>,
            d: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls13_signature(
                m,
                c,
                d,
                &self.0.signature_verification_algorithms,
            )
        }
        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.0.signature_verification_algorithms.supported_schemes()
        }
    }
}

// ------------------------------------------------------------------------------------------
// Unit tests (real loopback QUIC with the pinned stack)
// ------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::certs;
    use rustls::client::danger::ServerCertVerifier;

    fn loopback() -> SocketAddr {
        "127.0.0.1:0".parse().unwrap()
    }

    fn fixture(tag: &str) -> (std::path::PathBuf, std::path::PathBuf, TransportIdentity) {
        let dir = std::env::temp_dir().join(format!("nf1-unit-{tag}-{}", std::process::id()));
        certs::generate_localhost_cert_with_identity(&dir).unwrap()
    }

    fn url(addr: SocketAddr, scheme: &str) -> Url {
        Url::parse(&format!("{scheme}://127.0.0.1:{}", addr.port())).unwrap()
    }

    async fn pair(tag: &str, scheme: &str) -> (PinnedConnection, AcceptedSession, ServerEndpoint) {
        let (c, k, id) = fixture(tag);
        let mut server = ServerEndpoint::bind(loopback(), &c, &k, Default::default()).unwrap();
        let client = ClientEndpoint::new_pinned(id).unwrap();
        let u = url(server.local_addr(), scheme);
        let (pc, acc) = tokio::join!(client.connect(&u), server.accept());
        (pc.unwrap(), acc.unwrap(), server)
    }

    #[test]
    fn debug_is_redacted() {
        let e = Exporter([0xAB; 32]);
        assert_eq!(format!("{e:?}"), "<redacted>");
        let b = ChannelBinding {
            mode: TransportMode::RawQuic,
            exporter: e,
            local_fp: None,
            peer_fp: None,
        };
        let s = format!("{b:?}");
        assert!(
            !s.contains("171") && !s.to_lowercase().contains("ab"),
            "{s}"
        );
        assert!(s.contains("<redacted>"));
    }

    #[test]
    fn sslkeylogfile_release_refusal() {
        use std::ffi::OsStr;
        let x = Some(OsStr::new("/x"));
        // `true` = the explicit dev-tls-keylog debug case: nothing is refused there.
        assert!(check_keylog_env(None, None, false).is_ok());
        assert!(check_keylog_env(x, x, true).is_ok());
        for (a, b, name) in [
            (x, None, "SSLKEYLOGFILE"),
            (None, x, "HM_DEV_TLS_KEYLOG_FILE"),
            (x, x, "SSLKEYLOGFILE"),
        ] {
            let err = check_keylog_env(a, b, false).unwrap_err();
            assert!(matches!(err, StartupError::KeyLogEnvSet(n) if n == name));
            assert!(err.to_string().starts_with(name), "{err}");
        }
    }

    #[cfg(not(feature = "dev-tls-keylog"))]
    #[test]
    fn tls_configs_never_log_keys_and_disable_resumption() {
        let (c, k, id) = fixture("cfg");
        let (chain, key) = load_pem(&c, &k).unwrap();
        let s = server_tls_config(chain, key).unwrap();
        assert!(!s.key_log.will_log("CLIENT_RANDOM"));
        assert_eq!(s.max_early_data_size, 0);
        assert_eq!(s.send_tls13_tickets, 0);
        assert!(!s.session_storage.can_cache());
        assert!(!s.ticketer.enabled());
        let cl =
            client_tls_config(Arc::new(PinnedFingerprintVerifier::new(id, provider()))).unwrap();
        assert!(!cl.key_log.will_log("CLIENT_RANDOM"));
        assert!(!cl.enable_early_data);
    }

    #[test]
    fn source_keys_group_v6_64_and_mapped_v4() {
        let a = SourceKey::of("2001:db8:1:2::1".parse().unwrap());
        let b = SourceKey::of("2001:db8:1:2:ffff::9".parse().unwrap());
        let c = SourceKey::of("2001:db8:1:3::1".parse().unwrap());
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(
            SourceKey::of("::ffff:10.0.0.1".parse().unwrap()),
            SourceKey::of("10.0.0.1".parse().unwrap())
        );
    }

    #[test]
    fn per_source_cap_and_pool_isolation() {
        let limits = PreAdmissionLimits {
            max_per_source: 2,
            max_preadmission_sessions: 3,
            max_admitted_sessions: 1,
            ..Default::default()
        };
        let l = Limiter::new(limits);
        let a: IpAddr = "10.0.0.1".parse().unwrap();
        let b: IpAddr = "10.0.0.2".parse().unwrap();
        let p1 = l.try_pre(a).ok().unwrap();
        let p2 = l.try_pre(a).ok().unwrap();
        assert!(l.try_pre(a).is_err(), "per-IPv4 cap");
        let p3 = l.try_pre(b).ok().unwrap();
        assert!(l.try_pre(b).is_err(), "aggregate pre-admission cap");
        // Admitting moves a slot out of the pre pool without consuming another pre slot.
        let adm = p1.admit().unwrap();
        assert_eq!(l.pre_now(), 2);
        assert_eq!(l.admitted_now(), 1);
        // A full admitted pool does not consume or block pre-admission accounting beyond the permit.
        assert!(p2.admit().is_err(), "admitted pool exhausted -> Overload");
        assert_eq!(l.pre_now(), 1, "failed admit released its pre slot");
        let _p4 = l.try_pre(a).ok().unwrap();
        drop(adm);
        assert_eq!(l.admitted_now(), 0);
        drop(p3);
        // v6 /64 cap
        let v6a: IpAddr = "2001:db8::1".parse().unwrap();
        let v6b: IpAddr = "2001:db8::2".parse().unwrap();
        let l2 = Limiter::new(PreAdmissionLimits {
            max_per_source: 1,
            ..Default::default()
        });
        let _x = l2.try_pre(v6a).ok().unwrap();
        assert!(l2.try_pre(v6b).is_err(), "same /64 shares one bucket");
    }

    #[test]
    fn pending_cap_counter() {
        let l = Limiter::new(PreAdmissionLimits {
            max_pending_handshakes: 2,
            ..Default::default()
        });
        let g1 = l.try_pending().unwrap();
        let _g2 = l.try_pending().unwrap();
        assert!(l.try_pending().is_none());
        drop(g1);
        assert_eq!(l.pending_now(), 1);
        assert!(l.try_pending().is_some());
    }

    #[tokio::test]
    async fn exporter_matches_both_modes_and_differs_across_connections() {
        for scheme in ["https", "moqt"] {
            let (pc, acc, _srv) = pair(scheme, scheme).await;
            assert_eq!(pc.binding.exporter, acc.binding.exporter, "{scheme}");
            assert_eq!(pc.binding.mode, acc.binding.mode);
            assert_eq!(
                pc.verified_peer.identity(),
                acc.binding.local_fp.as_ref().unwrap()
            );
        }
        // Two connections to one server differ.
        let (c, k, id) = fixture("two");
        let mut server = ServerEndpoint::bind(loopback(), &c, &k, Default::default()).unwrap();
        let client = ClientEndpoint::new_pinned(id).unwrap();
        let u = url(server.local_addr(), "https");
        let (p1, a1) = tokio::join!(client.connect(&u), server.accept());
        let (p2, a2) = tokio::join!(client.connect(&u), server.accept());
        let (p1, a1, p2, a2) = (p1.unwrap(), a1.unwrap(), p2.unwrap(), a2.unwrap());
        assert_ne!(p1.binding.exporter, p2.binding.exporter);
        assert_ne!(a1.binding.exporter, a2.binding.exporter);
        assert_ne!(a1.conn_seq, a2.conn_seq);
    }

    #[tokio::test]
    async fn mode_changes_the_exporter() {
        // Same connection, other context byte => different output (mode mismatch fails closed).
        let (pc, _acc, _srv) = pair("mode", "https").await;
        let mut other = [0u8; 32];
        pc.closer
            .conn
            .export_keying_material(
                &mut other,
                EXPORTER_LABEL,
                &[TransportMode::RawQuic.context_byte()],
            )
            .unwrap();
        assert_ne!(&other, pc.binding.exporter.as_bytes());
    }

    // ---- raw quinn helpers (built from this module's own TLS config) ----

    #[derive(Debug)]
    struct CountingVerifier {
        inner: PinnedFingerprintVerifier,
        calls: Arc<std::sync::atomic::AtomicUsize>,
    }
    impl ServerCertVerifier for CountingVerifier {
        fn verify_server_cert(
            &self,
            e: &CertificateDer<'_>,
            i: &[CertificateDer<'_>],
            n: &rustls::pki_types::ServerName<'_>,
            o: &[u8],
            t: rustls::pki_types::UnixTime,
        ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.inner.verify_server_cert(e, i, n, o, t)
        }
        fn verify_tls12_signature(
            &self,
            m: &[u8],
            c: &CertificateDer<'_>,
            d: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            self.inner.verify_tls12_signature(m, c, d)
        }
        fn verify_tls13_signature(
            &self,
            m: &[u8],
            c: &CertificateDer<'_>,
            d: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            self.inner.verify_tls13_signature(m, c, d)
        }
        fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
            self.inner.supported_verify_schemes()
        }
    }

    fn raw_cfg(verifier: Arc<dyn ServerCertVerifier>, alpn: &[u8]) -> quinn::ClientConfig {
        let mut tls = client_tls_config(verifier).unwrap();
        tls.alpn_protocols = vec![alpn.to_vec()];
        quinn::ClientConfig::new(Arc::new(QuicClientConfig::try_from(tls).unwrap()))
    }

    async fn stalled_client(addr: SocketAddr) -> Result<(quinn::Endpoint, quinn::Connection), ()> {
        raw_client(addr, WT_ALPN).await
    }

    async fn raw_client(
        addr: SocketAddr,
        alpn: &[u8],
    ) -> Result<(quinn::Endpoint, quinn::Connection), ()> {
        let cfg = raw_cfg(Arc::new(insecure::AcceptAnyCert(provider())), alpn);
        let ep = quinn::Endpoint::client(loopback()).unwrap();
        let c = ep
            .connect_with(cfg, addr, "127.0.0.1")
            .map_err(|_| ())?
            .await
            .map_err(|_| ())?;
        Ok((ep, c))
    }

    #[tokio::test]
    async fn pin_verified_on_every_connection_no_resumption_no_0rtt() {
        let (c1, k1, id1) = fixture("pin1");
        let (c2, k2, _id2) = fixture("pin2");
        let s1 = ServerEndpoint::bind(loopback(), &c1, &k1, Default::default()).unwrap();
        let s2 = ServerEndpoint::bind(loopback(), &c2, &k2, Default::default()).unwrap();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let verifier = Arc::new(CountingVerifier {
            inner: PinnedFingerprintVerifier::new(id1, provider()),
            calls: calls.clone(),
        });
        // One quinn ClientConfig (=> one rustls config => one session store) reused for every dial.
        let cfg = raw_cfg(verifier, WT_ALPN);
        let ep = quinn::Endpoint::client(loopback()).unwrap();
        for n in 1..=2usize {
            let conn = ep
                .connect_with(cfg.clone(), s1.local_addr(), "127.0.0.1")
                .unwrap()
                .await
                .unwrap();
            assert_eq!(
                calls.load(Ordering::SeqCst),
                n,
                "verifier ran on connection {n}"
            );
            conn.close(0u32.into(), b"done");
        }
        // Same server name, different server certificate than the pin: refused.
        let res = ep
            .connect_with(cfg.clone(), s2.local_addr(), "127.0.0.1")
            .unwrap()
            .await;
        assert!(
            res.is_err(),
            "second server with a different cert must be refused"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        // No 0-RTT: a fresh connection cannot be turned into a 0-RTT connection.
        let connecting = ep.connect_with(cfg, s1.local_addr(), "127.0.0.1").unwrap();
        match connecting.into_0rtt() {
            Ok(_) => panic!("0-RTT must never be available"),
            Err(connecting) => {
                let _ = connecting.await;
            }
        }
    }

    #[tokio::test]
    async fn second_connect_on_one_connection_is_ignored() {
        let (c, k, _id) = fixture("second");
        let mut server = ServerEndpoint::bind(loopback(), &c, &k, Default::default()).unwrap();
        let cfg = raw_cfg(Arc::new(insecure::AcceptAnyCert(provider())), WT_ALPN);
        let ep = quinn::Endpoint::client(loopback()).unwrap();
        let conn = ep
            .connect_with(cfg, server.local_addr(), "127.0.0.1")
            .unwrap()
            .await
            .unwrap();
        let u = url(server.local_addr(), "https");
        let req = |p: &str| {
            web_transport_quinn::proto::ConnectRequest::new(u.join(p).unwrap())
                .with_protocol(MOQT_PROTOCOL)
        };
        let (first, accepted) = tokio::join!(
            web_transport_quinn::Session::connect(conn.clone(), req("/a")),
            server.accept()
        );
        let _first = first.unwrap();
        let accepted = accepted.unwrap();
        // A second CONNECT on the same QUIC connection never yields a second session.
        let second = tokio::time::timeout(
            Duration::from_millis(700),
            web_transport_quinn::Session::connect(conn.clone(), req("/b")),
        )
        .await;
        assert!(
            !matches!(second, Ok(Ok(_))),
            "a second CONNECT must not be answered"
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(300), server.accept())
                .await
                .is_err(),
            "no second AcceptedSession for the same connection"
        );
        assert_eq!(server.counters().accepted.load(Ordering::Relaxed), 1);
        drop(accepted);
    }

    #[tokio::test]
    async fn handshake_deadline_closes_a_stalled_client() {
        let (c, k, _id) = fixture("deadline");
        let limits = PreAdmissionLimits {
            handshake_deadline: Duration::from_millis(400),
            ..Default::default()
        };
        let server = ServerEndpoint::bind(loopback(), &c, &k, limits).unwrap();
        let t0 = Instant::now();
        // QUIC + TLS complete, but no WebTransport CONNECT is ever sent.
        let (_ep, conn) = stalled_client(server.local_addr()).await.unwrap();
        let err = tokio::time::timeout(Duration::from_secs(3), conn.closed())
            .await
            .expect("server must close the stalled connection");
        let elapsed = t0.elapsed();
        // h3 ALPN: the code is in the HTTP/3-mapped space, exactly as `Session::close` sends it.
        assert!(
            matches!(err, quinn::ConnectionError::ApplicationClosed(_)),
            "{err:?}"
        );
        let (code, reason) = peer_close(&conn).expect("application close");
        assert_eq!(code, OVERLOAD_CODE);
        assert_eq!(reason, DEADLINE_REASON.as_bytes());
        assert!(
            elapsed < Duration::from_millis(2500),
            "closed within the deadline window: {elapsed:?}"
        );
        assert_eq!(
            server
                .counters()
                .handshake_deadline_closes
                .load(Ordering::Relaxed),
            1
        );
        // Slots are released.
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(server.pending_handshakes(), 0);
        assert_eq!(server.shared.limiter.pre_now(), 0);
    }

    #[tokio::test]
    async fn pending_cap_and_retry_under_a_real_flood() {
        let (c, k, _id) = fixture("flood");
        let limits = PreAdmissionLimits {
            max_pending_handshakes: 2,
            retry_threshold: 1,
            handshake_deadline: Duration::from_millis(1500),
            ..Default::default()
        };
        let server = ServerEndpoint::bind(loopback(), &c, &k, limits).unwrap();
        let addr = server.local_addr();
        let mut joins = Vec::new();
        for _ in 0..6 {
            joins.push(tokio::spawn(async move {
                tokio::time::timeout(Duration::from_secs(4), stalled_client(addr))
                    .await
                    .ok()
                    .and_then(|r| r.ok())
            }));
        }
        let mut held = Vec::new();
        for j in joins {
            if let Some(x) = j.await.unwrap() {
                held.push(x);
            }
        }
        let c = server.counters();
        assert!(
            c.retries_sent.load(Ordering::Relaxed) >= 1,
            "Retry used under pressure"
        );
        assert!(
            c.refused_pending_cap.load(Ordering::Relaxed) >= 1,
            "pending cap enforced"
        );
        assert!(
            held.len() <= 2,
            "at most max_pending handshakes were in flight: {}",
            held.len()
        );
        assert!(server.pending_handshakes() <= 2);
    }

    fn wt_request(addr: SocketAddr) -> web_transport_quinn::proto::ConnectRequest {
        web_transport_quinn::proto::ConnectRequest::new(url(addr, "https"))
            .with_protocol(MOQT_PROTOCOL)
    }

    #[test]
    fn receive_windows_are_configured() {
        let l = PreAdmissionLimits::default();
        assert_eq!(l.stream_receive_window, 64 * 1024);
        assert_eq!(l.receive_window, 256 * 1024);
        assert_eq!(l.admitted_receive_window, 1024 * 1024);
        let dbg = format!("{:?}", server_transport_config(&l));
        assert!(dbg.contains("stream_receive_window: 65536,"), "{dbg}");
        assert!(dbg.contains(" receive_window: 262144,"), "{dbg}");
        // The client keeps quinn's media-friendly defaults (it receives the media).
        let cdbg = format!("{:?}", transport_config());
        assert!(!cdbg.contains(" receive_window: 262144,"), "{cdbg}");
    }

    /// A viewer that offers huge windows and then stops acknowledging: what the publisher copies
    /// into the send buffer for it stays within [`SERVER_SEND_WINDOW`].
    #[tokio::test]
    async fn a_silent_viewer_cannot_fill_more_than_the_send_window() {
        let (c, k, _id) = fixture("swnd");
        let mut server =
            ServerEndpoint::bind(loopback(), &c, &k, PreAdmissionLimits::default()).unwrap();
        // UDP forwarder that can stop carrying the client's packets.
        let front = Arc::new(tokio::net::UdpSocket::bind(loopback()).await.unwrap());
        let back = Arc::new(tokio::net::UdpSocket::bind(loopback()).await.unwrap());
        back.connect(server.local_addr()).await.unwrap();
        let via = front.local_addr().unwrap();
        let mute = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let m = mute.clone();
        tokio::spawn(async move {
            let (mut up, mut down) = (vec![0u8; 65536], vec![0u8; 65536]);
            let mut client = None;
            loop {
                tokio::select! {
                    Ok((n, from)) = front.recv_from(&mut up) => {
                        client = Some(from);
                        if !m.load(Ordering::SeqCst) {
                            let _ = back.send(&up[..n]).await;
                        }
                    }
                    Ok(n) = back.recv(&mut down) => {
                        if let Some(to) = client {
                            let _ = front.send_to(&down[..n], to).await;
                        }
                    }
                }
            }
        });
        let mut cfg = raw_cfg(
            Arc::new(insecure::AcceptAnyCert(provider())),
            moq_transport::setup::ALPN,
        );
        let mut t = transport_config();
        t.stream_receive_window(quinn::VarInt::from_u32(1 << 28));
        t.receive_window(quinn::VarInt::from_u32(1 << 28));
        cfg.transport_config(Arc::new(t));
        let ep = quinn::Endpoint::client(loopback()).unwrap();
        let (conn, acc) = tokio::join!(
            ep.connect_with(cfg, via, "127.0.0.1").unwrap(),
            server.accept()
        );
        let (_conn, acc) = (conn.unwrap(), acc.unwrap());

        let session = acc.session.clone();
        let mut stream = session.open_uni().await.unwrap();
        mute.store(true, Ordering::SeqCst);
        let chunk = [0u8; 16 * 1024];
        let mut written = 0u64;
        while let Ok(res) =
            tokio::time::timeout(Duration::from_millis(500), stream.write(&chunk)).await
        {
            written += res.unwrap() as u64;
            assert!(written <= 2 * SERVER_SEND_WINDOW, "{written} bytes buffered");
        }
        assert!(written >= SERVER_SEND_WINDOW / 2, "{written} bytes buffered");
    }

    #[tokio::test]
    async fn unadmitted_peer_is_flow_controlled_until_receive_window_raised() {
        let (c, k, _id) = fixture("rwnd");
        let limits = PreAdmissionLimits {
            // Isolate flow control from the byte-budget watchdog.
            preadmission_rx_budget: u64::MAX,
            handshake_deadline: Duration::from_secs(30),
            ..Default::default()
        };
        let mut server = ServerEndpoint::bind(loopback(), &c, &k, limits).unwrap();
        let (_ep, conn) = raw_client(server.local_addr(), WT_ALPN).await.unwrap();
        let (ws, acc) = tokio::join!(
            web_transport_quinn::Session::connect(conn.clone(), wt_request(server.local_addr())),
            server.accept()
        );
        let _ws = ws.unwrap();
        let acc = acc.unwrap();

        // One stream the server never reads: the write blocks near the 64 KiB stream window.
        let mut one = conn.open_uni().await.unwrap();
        let mut written = 0usize;
        let chunk = vec![0u8; 8 * 1024];
        while written < 1024 * 1024 {
            match tokio::time::timeout(Duration::from_millis(300), one.write(&chunk)).await {
                Ok(Ok(n)) => written += n,
                _ => break,
            }
        }
        assert!(
            written >= 32 * 1024 && written <= STREAM_RECEIVE_WINDOW as usize + 16 * 1024,
            "a single unread stream must stall near the stream window, wrote {written}"
        );

        // Many streams: bounded by the 256 KiB connection window until it is raised.
        acc.closer
            .raise_stream_limits(ADMITTED_STREAMS, ADMITTED_STREAMS);
        let total = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        for _ in 0..10 {
            let mut s = conn.open_uni().await.unwrap();
            let total = total.clone();
            tokio::spawn(async move {
                let chunk = vec![0u8; 8 * 1024];
                while let Ok(n) = s.write(&chunk).await {
                    total.fetch_add(n, Ordering::SeqCst);
                }
            });
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        let before = total.load(Ordering::SeqCst) + written;
        assert!(
            before <= PREADMISSION_RECEIVE_WINDOW as usize + 32 * 1024,
            "pre-admission connection window exceeded: {before}"
        );
        acc.closer.raise_receive_limits();
        tokio::time::sleep(Duration::from_millis(500)).await;
        let after = total.load(Ordering::SeqCst) + written;
        assert!(
            after > before + 128 * 1024 && after <= 11 * STREAM_RECEIVE_WINDOW as usize + 64 * 1024,
            "raising the window must admit more data (bounded by per-stream windows): {before} -> {after}"
        );
    }

    #[test]
    fn spoofed_initials_do_not_lock_out_source() {
        let l = Limiter::new(PreAdmissionLimits {
            max_per_source: 2,
            retry_threshold: 1000,
            ..Default::default()
        });
        let victim: IpAddr = "203.0.113.7".parse().unwrap();
        let mut held = Vec::new();
        let mut retries = 0;
        // 50 spoofed (never-validated) Initials claiming to come from the victim.
        for _ in 0..50 {
            match l.decide(false, victim) {
                Decision::Accept(p, m) => held.push((p, m)),
                Decision::Retry => retries += 1,
                _ => panic!("unexpected refusal for an unvalidated source"),
            }
        }
        assert_eq!(held.len(), 1, "spoofing charges at most one slot");
        assert_eq!(retries, 49);
        assert_eq!(l.counters.retries_source_busy.load(Ordering::Relaxed), 49);
        // The victim's real, Retry-validated connection still gets in.
        assert!(matches!(l.decide(true, victim), Decision::Accept(..)));
    }

    #[test]
    fn ipv6_48_aggregation_and_per_reason_counters() {
        let l = Limiter::new(PreAdmissionLimits {
            max_per_source: 2,
            max_per_v6_48: 3,
            max_preadmission_sessions: 7,
            ..Default::default()
        });
        let a1: IpAddr = "2001:db8:1:1::1".parse().unwrap();
        let a2: IpAddr = "2001:db8:1:1::2".parse().unwrap();
        let b: IpAddr = "2001:db8:1:2::1".parse().unwrap();
        let c: IpAddr = "2001:db8:1:3::1".parse().unwrap();
        let other48: IpAddr = "2001:db8:2:1::1".parse().unwrap();
        let _p1 = l.try_pre(a1).ok().unwrap();
        let _p2 = l.try_pre(a2).ok().unwrap(); // same /64 as a1
        assert_eq!(l.try_pre(a1).err(), Some(PreRefusal::PerSource));
        let _p3 = l.try_pre(b).ok().unwrap(); // third slot in the /48
        assert_eq!(
            l.try_pre(c).err(),
            Some(PreRefusal::PerPrefix),
            "/48 aggregate"
        );
        let _p4 = l.try_pre(other48).ok().unwrap(); // another /48 is unaffected
        let _p5 = l.try_pre("10.0.0.1".parse().unwrap()).ok().unwrap();
        // Per-reason counters through `decide`.
        assert!(matches!(
            l.decide(true, a1),
            Decision::Refuse(PreRefusal::PerSource)
        ));
        assert!(matches!(
            l.decide(true, c),
            Decision::Refuse(PreRefusal::PerPrefix)
        ));
        let _p6 = l.try_pre("10.0.0.2".parse().unwrap()).ok().unwrap();
        let _p7 = l.try_pre("10.0.0.4".parse().unwrap()).ok().unwrap();
        assert_eq!(
            l.try_pre("10.0.0.5".parse().unwrap()).err(),
            Some(PreRefusal::Pool)
        );
        assert!(matches!(
            l.decide(true, "10.0.0.3".parse().unwrap()),
            Decision::Refuse(PreRefusal::Pool)
        ));
        let n = &l.counters;
        assert_eq!(n.refused_per_source.load(Ordering::Relaxed), 1);
        assert_eq!(n.refused_per_prefix.load(Ordering::Relaxed), 1);
        assert_eq!(n.refused_pool.load(Ordering::Relaxed), 1);
        // IPv4-mapped IPv6 shares the IPv4 bucket and has no /48.
        assert_eq!(
            SourceKey::of("::ffff:10.0.0.1".parse().unwrap()).prefix48(),
            None
        );
    }

    #[tokio::test]
    async fn busy_source_gets_a_real_retry_then_connects() {
        let (c, k, _id) = fixture("busy");
        let server = ServerEndpoint::bind(loopback(), &c, &k, Default::default()).unwrap();
        let first = stalled_client(server.local_addr()).await.unwrap();
        // Same source IP, bucket non-empty: the second (unvalidated) Initial is answered with Retry,
        // the client returns validated, and the connection then succeeds.
        let second = stalled_client(server.local_addr()).await;
        assert!(second.is_ok(), "Retry must be transparent to a real client");
        assert!(
            server
                .counters()
                .retries_source_busy
                .load(Ordering::Relaxed)
                >= 1
        );
        drop(first);
    }

    #[tokio::test]
    async fn conn_seq_is_unique_across_endpoints() {
        let (c1, k1, id1) = fixture("seq1");
        let (c2, k2, id2) = fixture("seq2");
        let mut s1 = ServerEndpoint::bind(loopback(), &c1, &k1, Default::default()).unwrap();
        let mut s2 = ServerEndpoint::bind(loopback(), &c2, &k2, Default::default()).unwrap();
        let (u1, u2) = (url(s1.local_addr(), "https"), url(s2.local_addr(), "https"));
        let (cl1, cl2) = (
            ClientEndpoint::new_pinned(id1).unwrap(),
            ClientEndpoint::new_pinned(id2).unwrap(),
        );
        let (_p1, a1) = tokio::join!(cl1.connect(&u1), s1.accept());
        let (_p2, a2) = tokio::join!(cl2.connect(&u2), s2.accept());
        assert_ne!(a1.unwrap().conn_seq, a2.unwrap().conn_seq);
    }

    #[tokio::test]
    async fn client_connect_times_out_when_server_never_answers_connect() {
        let (c, k, id) = fixture("ctimeout");
        let (chain, key) = load_pem(&c, &k).unwrap();
        let tls = server_tls_config(chain, key).unwrap();
        let sc =
            quinn::ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(tls).unwrap()));
        let ep = quinn::Endpoint::server(sc, loopback()).unwrap();
        let addr = ep.local_addr().unwrap();
        // Completes TLS, then never speaks HTTP/3.
        let held = tokio::spawn(async move {
            let mut keep = Vec::new();
            while let Some(inc) = ep.accept().await {
                if let Ok(c) = inc.await {
                    keep.push(c);
                }
            }
        });
        let client = ClientEndpoint::new_pinned(id)
            .unwrap()
            .with_connect_timeout(Duration::from_millis(500));
        let t0 = Instant::now();
        let err = client.connect(&url(addr, "https")).await.unwrap_err();
        assert!(matches!(err, TransportError::ConnectTimeout), "{err:?}");
        assert!(t0.elapsed() < Duration::from_secs(3));
        held.abort();
    }

    /// A viewer that dials exactly while the publisher shuts down: its first datagram is already
    /// waiting in quinn when the server stops, and it then retransmits. quinn-proto 0.11.14 unwraps
    /// the server config for that second datagram, so removing the config panicked its driver and
    /// aborted the process.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_dial_that_is_still_waiting_when_the_server_stops_does_not_kill_the_endpoint() {
        let (c, k, id) = fixture("stop-incoming");
        let server = ServerEndpoint::bind(loopback(), &c, &k, Default::default()).unwrap();
        let addr = server.local_addr();
        // Nobody takes the connection: it stays an unaccepted `Incoming` inside quinn.
        server.task.abort();
        tokio::time::sleep(Duration::from_millis(50)).await;
        let dial = |id| async move {
            let client = ClientEndpoint::new_pinned(id).unwrap();
            client.connect(&url(addr, "moqt")).await.err()
        };
        let waiting = tokio::spawn(dial(id));
        tokio::time::sleep(Duration::from_millis(300)).await;

        // Another handle keeps the driver running, as an open viewer connection would.
        let endpoint = server.endpoint.clone();
        drop(server);
        tokio::time::sleep(Duration::from_millis(3000)).await; // at least one retransmission
        assert_eq!(endpoint.open_connections(), 0, "the endpoint still works");

        // A new dial is told at once instead of running into its timeout, and may be retried.
        let refused = tokio::time::timeout(Duration::from_secs(3), dial(id))
            .await
            .expect("refused at once");
        assert!(
            matches!(refused, Some(TransportError::Connect)),
            "{refused:?}"
        );
        waiting.abort();
    }

    #[tokio::test]
    async fn preadmission_overload_surfaces_as_a_connect_error() {
        let (c, k, id) = fixture("overload");
        let limits = PreAdmissionLimits {
            max_preadmission_sessions: 1,
            handshake_deadline: Duration::from_secs(30),
            ..Default::default()
        };
        let server = ServerEndpoint::bind(loopback(), &c, &k, limits).unwrap();
        let _holder = stalled_client(server.local_addr()).await.unwrap();
        let client = ClientEndpoint::new_pinned(id).unwrap();
        let err = client
            .connect(&url(server.local_addr(), "https"))
            .await
            .unwrap_err();
        // quinn reports a refused handshake only as a connection failure: typed as `Connect`,
        // which callers treat as transport loss (retryable).
        assert!(matches!(err, TransportError::Connect), "{err:?}");
        assert!(server.counters().refused_pool.load(Ordering::Relaxed) >= 1);
    }

    #[tokio::test]
    async fn ipv6_loopback_works_when_available() {
        let (c, k, id) = fixture("v6");
        let addr: SocketAddr = "[::1]:0".parse().unwrap();
        let mut server = match ServerEndpoint::bind(addr, &c, &k, Default::default()) {
            Ok(s) => s,
            Err(_) => {
                eprintln!("skipping: no IPv6 loopback in this sandbox");
                return;
            }
        };
        let client = ClientEndpoint::new_pinned(id).unwrap();
        let u = Url::parse(&format!("https://[::1]:{}", server.local_addr().port())).unwrap();
        let (pc, acc) = tokio::join!(client.connect(&u), server.accept());
        let (pc, acc) = (pc.unwrap(), acc.unwrap());
        assert_eq!(pc.binding.exporter, acc.binding.exporter);
        assert!(acc.remote.is_ipv6());
    }

    #[tokio::test]
    async fn client_resumption_disabled_even_if_server_offers_tickets() {
        let (c, k, id) = fixture("tickets");
        let (chain, key) = load_pem(&c, &k).unwrap();
        let mut tls = server_tls_config(chain, key).unwrap();
        tls.send_tls13_tickets = 2;
        tls.session_storage = rustls::server::ServerSessionMemoryCache::new(32);
        let sc =
            quinn::ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(tls).unwrap()));
        let ep = quinn::Endpoint::server(sc, loopback()).unwrap();
        let addr = ep.local_addr().unwrap();
        let acceptor = tokio::spawn(async move {
            let mut keep = Vec::new();
            while let Some(inc) = ep.accept().await {
                if let Ok(c) = inc.await {
                    keep.push(c);
                }
            }
        });
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let verifier = Arc::new(CountingVerifier {
            inner: PinnedFingerprintVerifier::new(id, provider()),
            calls: calls.clone(),
        });
        let cfg = raw_cfg(verifier, WT_ALPN);
        let cep = quinn::Endpoint::client(loopback()).unwrap();
        for n in 1..=3usize {
            let conn = cep
                .connect_with(cfg.clone(), addr, "127.0.0.1")
                .unwrap()
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await; // let tickets arrive
            assert_eq!(
                calls.load(Ordering::SeqCst),
                n,
                "verifier must run every time"
            );
            conn.close(0u32.into(), b"done");
        }
        acceptor.abort();
    }

    async fn revoke_case(scheme: &str) {
        let (c, k, _id) = fixture(&format!("revoke-{scheme}"));
        let limits = PreAdmissionLimits {
            close_grace: Duration::from_millis(10),
            ..Default::default()
        };
        let mut server = ServerEndpoint::bind(loopback(), &c, &k, limits).unwrap();
        let alpn: &[u8] = if scheme == "https" {
            WT_ALPN
        } else {
            moq_transport::setup::ALPN
        };
        // A raw client that never reads, never reacts to the close capsule.
        let (_ep, conn) = raw_client(server.local_addr(), alpn).await.unwrap();
        let (_ws, acc) = if scheme == "https" {
            let (ws, acc) = tokio::join!(
                web_transport_quinn::Session::connect(
                    conn.clone(),
                    wt_request(server.local_addr())
                ),
                server.accept()
            );
            (Some(ws.unwrap()), acc.unwrap())
        } else {
            (None, server.accept().await.unwrap())
        };
        assert!(!acc.closer.is_closing());
        let t0 = Instant::now();
        acc.closer.close(0x4147, "hm-admission/policy-changed");
        tokio::time::timeout(Duration::from_millis(100), acc.closer.cancelled())
            .await
            .expect("cancellation is signalled at once");
        assert!(acc.closer.is_closing());
        tokio::time::timeout(Duration::from_secs(2), acc.session.closed())
            .await
            .expect("connection is force-closed after the grace");
        assert!(
            t0.elapsed() < Duration::from_millis(600),
            "{scheme}: closed after {:?}",
            t0.elapsed()
        );
    }

    #[tokio::test]
    async fn revoke_noncooperative_viewer_webtransport() {
        revoke_case("https").await;
    }

    #[tokio::test]
    async fn revoke_noncooperative_viewer_raw_quic() {
        revoke_case("moqt").await;
    }

    // ---- key logging: child-process tests (no in-process env mutation) ----

    #[tokio::test]
    async fn keylog_child_conn() {
        if std::env::var_os("NF1_UNIT_CHILD").is_none() {
            return;
        }
        let (_pc, _acc, _srv) = pair("keylog-child", "https").await;
        println!("NF1_UNIT_CHILD_DONE");
    }

    fn run_child(envs: &[(&str, &std::path::Path)]) {
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.args([
            "--exact",
            "quic_transport::tests::keylog_child_conn",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("NF1_UNIT_CHILD", "1");
        for (k, v) in envs {
            cmd.env(k, v);
        }
        let out = cmd.output().unwrap();
        let so = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && so.contains("NF1_UNIT_CHILD_DONE"),
            "{so}"
        );
    }

    #[cfg(feature = "dev-tls-keylog")]
    #[test]
    fn dev_keylog_writes_only_with_its_own_env_var() {
        let dir = std::env::temp_dir();
        let with = dir.join(format!("nf1-devkl-with-{}.txt", std::process::id()));
        let ssl = dir.join(format!("nf1-devkl-ssl-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&with);
        let _ = std::fs::remove_file(&ssl);
        run_child(&[("HM_DEV_TLS_KEYLOG_FILE", &with)]);
        assert!(
            std::fs::metadata(&with)
                .map(|m| m.len() > 0)
                .unwrap_or(false),
            "feature + HM_DEV_TLS_KEYLOG_FILE must write a key log"
        );
        run_child(&[("SSLKEYLOGFILE", &ssl)]);
        assert!(
            !ssl.exists(),
            "SSLKEYLOGFILE is never honoured, even with the feature"
        );
    }

    #[cfg(not(feature = "dev-tls-keylog"))]
    #[test]
    fn dev_keylog_env_is_ignored_without_the_feature() {
        let dir = std::env::temp_dir();
        let with = dir.join(format!("nf1-devkl-off-{}.txt", std::process::id()));
        let ssl = dir.join(format!("nf1-devkl-off-ssl-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&with);
        let _ = std::fs::remove_file(&ssl);
        run_child(&[("HM_DEV_TLS_KEYLOG_FILE", &with), ("SSLKEYLOGFILE", &ssl)]);
        assert!(!with.exists() && !ssl.exists());
    }

    #[tokio::test]
    async fn alpn_mismatch_is_unsupported_peer_version() {
        let (c, k, id) = fixture("alpn-mismatch");
        let (chain, key) = load_pem(&c, &k).unwrap();
        let mut tls = server_tls_config(chain, key).unwrap();
        tls.alpn_protocols = vec![b"moqt-15".to_vec()];
        let sc =
            quinn::ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(tls).unwrap()));
        let ep = quinn::Endpoint::server(sc, loopback()).unwrap();
        let addr = ep.local_addr().unwrap();
        let acceptor = tokio::spawn(async move {
            while let Some(inc) = ep.accept().await {
                let _ = inc.await;
            }
        });
        let client = ClientEndpoint::new_pinned(id).unwrap();
        for scheme in ["https", "moqt"] {
            let err = client.connect(&url(addr, scheme)).await.unwrap_err();
            assert!(
                matches!(err, TransportError::UnsupportedPeerVersion),
                "{scheme}: {err:?}"
            );
            assert_eq!(
                SetupError::from_transport(&err),
                SetupError::UnsupportedPeerVersion
            );
        }
        acceptor.abort();
    }

    #[tokio::test]
    async fn unadmitted_connection_over_the_rx_budget_is_closed() {
        let (c, k, _id) = fixture("rxbudget");
        let limits = PreAdmissionLimits {
            preadmission_rx_budget: 24 * 1024,
            handshake_deadline: Duration::from_secs(30),
            ..Default::default()
        };
        let mut server = ServerEndpoint::bind(loopback(), &c, &k, limits).unwrap();
        // Raw QUIC: no client-side WebTransport task racing to close the connection locally.
        let (_ep, conn) = raw_client(server.local_addr(), moq_transport::setup::ALPN)
            .await
            .unwrap();
        let acc = server.accept().await.unwrap();
        // Unread stream data: flow control lets 64 KiB in, well over the 24 KiB budget.
        let mut s = conn.open_uni().await.unwrap();
        let chunk = vec![0u8; 8 * 1024];
        let writer = tokio::spawn(async move { while s.write(&chunk).await.is_ok() {} });
        let err = tokio::time::timeout(Duration::from_secs(3), conn.closed())
            .await
            .expect("budget overrun must close the connection");
        match err {
            quinn::ConnectionError::ApplicationClosed(ac) => {
                assert_eq!(u64::from(ac.error_code), u64::from(OVERLOAD_CODE));
                assert_eq!(ac.reason.as_ref(), OVERLOAD_REASON.as_bytes());
            }
            other => panic!("unexpected close: {other:?}"),
        }
        assert_eq!(
            server
                .counters()
                .preadmission_rx_budget_closes
                .load(Ordering::Relaxed),
            1
        );
        writer.abort();
        drop(acc);
    }

    #[tokio::test]
    async fn admitted_connection_is_not_subject_to_the_rx_budget() {
        let (c, k, _id) = fixture("rxbudget-admitted");
        let limits = PreAdmissionLimits {
            preadmission_rx_budget: 24 * 1024,
            handshake_deadline: Duration::from_secs(30),
            ..Default::default()
        };
        let mut server = ServerEndpoint::bind(loopback(), &c, &k, limits).unwrap();
        let (_ep, conn) = raw_client(server.local_addr(), WT_ALPN).await.unwrap();
        let (ws, acc) = tokio::join!(
            web_transport_quinn::Session::connect(conn.clone(), wt_request(server.local_addr())),
            server.accept()
        );
        let _ws = ws.unwrap();
        let acc = acc.unwrap();
        let _admitted = acc.permit.admit().ok().unwrap();
        let mut s = conn.open_uni().await.unwrap();
        let chunk = vec![0u8; 8 * 1024];
        for _ in 0..7 {
            s.write_all(&chunk).await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            conn.close_reason().is_none(),
            "admitted peers are not budgeted"
        );
        assert_eq!(
            server
                .counters()
                .preadmission_rx_budget_closes
                .load(Ordering::Relaxed),
            0
        );
    }

    /// Regression for the NF-H6 "RSS does not recover" finding. The growth was allocator retention
    /// (see docs/network-foundations/NF-H-TRANSPORT-NOTES.md), not live objects; this asserts the
    /// deterministic part: after held-then-closed unauthenticated connections everything is gone.
    #[tokio::test]
    async fn held_then_closed_connections_leave_no_live_objects() {
        let (c, k, _id) = fixture("noleak");
        let limits = PreAdmissionLimits {
            handshake_deadline: Duration::from_millis(300),
            // Long: a task that only ends at the admission deadline must show up as a leak here.
            admission_deadline: Duration::from_secs(60),
            max_per_source: 64,
            ..Default::default()
        };
        let mut server = ServerEndpoint::bind(loopback(), &c, &k, limits).unwrap();
        let addr = server.local_addr();
        let alive = || {
            tokio::runtime::Handle::current()
                .metrics()
                .num_alive_tasks()
        };
        tokio::time::sleep(Duration::from_millis(100)).await;
        let baseline_tasks = alive();
        for _wave in 0..3 {
            let mut clients = Vec::new();
            for _ in 0..16 {
                // QUIC + TLS complete, then silence: the 300 ms deadline closes each one.
                clients.push(raw_client(addr, WT_ALPN).await.unwrap());
            }
            for (_, conn) in &clients {
                tokio::time::timeout(Duration::from_secs(3), conn.closed())
                    .await
                    .expect("deadline must close a held connection");
            }
            drop(clients);
        }
        // An admitted-then-dropped session leaves nothing behind either.
        let (_ep, conn) = raw_client(addr, moq_transport::setup::ALPN).await.unwrap();
        let acc = server.accept().await.unwrap();
        drop(acc.permit.admit().ok());
        acc.closer.close(0, "hm-test/done");
        let _ = tokio::time::timeout(Duration::from_secs(2), conn.closed()).await;
        drop(acc.closer);
        drop(acc.session);
        drop(conn);
        drop(_ep);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let idle = server.open_connections() == 0
                && server.pending_handshakes() == 0
                && server.shared.limiter.is_idle()
                && alive() <= baseline_tasks;
            if idle {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "leftover objects: connections={} pending={} idle_limiter={} tasks={} (baseline {})",
                server.open_connections(),
                server.pending_handshakes(),
                server.shared.limiter.is_idle(),
                alive(),
                baseline_tasks
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    #[test]
    fn admitted_sessions_are_capped_per_source_and_per_prefix() {
        let l = Limiter::new(PreAdmissionLimits {
            max_admitted_per_source: 3,
            max_admitted_per_v6_48: 4,
            max_per_source: 100,
            max_per_v6_48: 100,
            max_preadmission_sessions: 100,
            ..Default::default()
        });
        let a: IpAddr = "203.0.113.1".parse().unwrap();
        let b: IpAddr = "203.0.113.2".parse().unwrap();
        let mut held = Vec::new();
        for _ in 0..3 {
            held.push(l.try_pre(a).ok().unwrap().admit().ok().unwrap());
        }
        // A fourth admission from the same source is refused (and frees its pre-admission slot)...
        let pre = l.try_pre(a).ok().unwrap();
        assert!(pre.admit().is_err());
        assert_eq!(
            l.counters
                .refused_admitted_per_source
                .load(Ordering::Relaxed),
            1
        );
        assert_eq!(l.pre_now(), 0);
        // ...while a second source is still admitted.
        held.push(l.try_pre(b).ok().unwrap().admit().ok().unwrap());
        // Releasing one slot lets the first source in again.
        held.remove(0);
        held.push(l.try_pre(a).ok().unwrap().admit().ok().unwrap());
        drop(held);
        assert!(l.is_idle());
        // IPv6: /64 shares the per-source cap, the /48 aggregate caps across /64s.
        let v: Vec<IpAddr> = ["2001:db8:1:1::1", "2001:db8:1:2::1", "2001:db8:1:3::1"]
            .iter()
            .map(|x| x.parse().unwrap())
            .collect();
        let mut h = Vec::new();
        for ip in [v[0], v[0], v[1], v[2]] {
            h.push(l.try_pre(ip).ok().unwrap().admit().ok().unwrap());
        }
        assert!(
            l.try_pre(v[1]).ok().unwrap().admit().is_err(),
            "/48 aggregate"
        );
        assert_eq!(
            l.counters
                .refused_admitted_per_prefix
                .load(Ordering::Relaxed),
            1
        );
    }

    #[test]
    fn client_windows_are_explicit_and_server_windows_unchanged() {
        let c = format!("{:?}", client_transport_config());
        assert!(c.contains(" receive_window: 8388608,"), "{c}");
        assert!(c.contains("stream_receive_window: 2097152,"), "{c}");
        let sv = format!(
            "{:?}",
            server_transport_config(&PreAdmissionLimits::default())
        );
        assert!(sv.contains(" receive_window: 262144,"), "{sv}");
    }

    #[test]
    fn only_a_real_pin_failure_carries_the_identity_mismatch_marker() {
        const MARKER: &str = "transport identity mismatch";
        assert!(TransportError::PinMismatch.to_string().contains(MARKER));
        assert!(SetupError::PinMismatch.to_string().contains(MARKER));
        for e in [
            TransportError::TlsRejected,
            TransportError::AdmissionRefused,
            TransportError::PeerDeadline,
            TransportError::Connect,
            TransportError::UnsupportedPeerVersion,
        ] {
            assert!(!e.to_string().contains(MARKER), "{e}");
            assert!(
                !SetupError::from_transport(&e).to_string().contains(MARKER),
                "{e}"
            );
        }
        assert_eq!(
            SetupError::from_transport(&TransportError::PinMismatch),
            SetupError::PinMismatch
        );
        assert_eq!(
            SetupError::from_transport(&TransportError::TlsRejected),
            SetupError::AuthRejected
        );
    }

    #[test]
    fn webtransport_close_codes_are_http3_mapped() {
        let wt = wire_code(Some(TransportMode::WebTransport), OVERLOAD_CODE);
        assert_eq!(
            u64::from(wt),
            web_transport_quinn::proto::error_to_http3(OVERLOAD_CODE)
        );
        assert_eq!(
            u64::from(wire_code(Some(TransportMode::RawQuic), OVERLOAD_CODE)),
            u64::from(OVERLOAD_CODE)
        );
    }

    #[tokio::test]
    async fn a_queued_session_nobody_takes_is_closed_at_its_deadline() {
        let (c, k, id) = fixture("queue-deadline");
        let limits = PreAdmissionLimits {
            admission_deadline: Duration::from_millis(400),
            ..Default::default()
        };
        let mut server = ServerEndpoint::bind(loopback(), &c, &k, limits).unwrap();
        let client = ClientEndpoint::new_pinned(id).unwrap();
        // The connection completes, but the application never calls `accept()`.
        let pc = client
            .connect(&url(server.local_addr(), "moqt"))
            .await
            .unwrap();
        let t0 = Instant::now();
        tokio::time::timeout(Duration::from_secs(3), pc.session().closed())
            .await
            .expect("an untaken session must be closed at its admission deadline");
        assert!(t0.elapsed() < Duration::from_millis(2500));
        let (code, reason) = peer_close(&pc.closer().conn).expect("application close");
        assert_eq!(code, OVERLOAD_CODE);
        assert_eq!(reason, DEADLINE_REASON.as_bytes());
        assert_eq!(
            server
                .counters()
                .accept_queue_deadline_closes
                .load(Ordering::Relaxed),
            1
        );
        assert_eq!(
            server.shared.limiter.pre_now(),
            0,
            "its pool slot is released"
        );
        // The expired session is never handed out afterwards.
        assert!(
            tokio::time::timeout(Duration::from_millis(300), server.accept())
                .await
                .is_err()
        );
        // A session accepted in time is still delivered.
        let u2 = url(server.local_addr(), "moqt");
        let (pc2, acc) = tokio::join!(client.connect(&u2), server.accept());
        pc2.unwrap();
        assert!(acc.is_some());
    }

    /// Regression for the app-web soak failure ("tasks grow by ~1 per refused viewer"): per-connection
    /// helper tasks (the accept-queue deadline timer, the rx watchdog, closer grace tasks) must end
    /// when the connection is closed / taken / admitted, NOT at their deadline. The admission
    /// deadline is 60 s here, so any task that waits for it is still alive when we look.
    /// The earlier `held_then_closed...` test missed it because its loop waited up to the (default
    /// 5 s) deadline for the count to settle.
    #[tokio::test]
    async fn per_connection_tasks_end_on_close_without_waiting_for_deadlines() {
        let (c, k, id) = fixture("tasks-prompt");
        let limits = PreAdmissionLimits {
            admission_deadline: Duration::from_secs(60),
            handshake_deadline: Duration::from_secs(60),
            max_per_source: 1000,
            max_preadmission_sessions: 1000,
            ..Default::default()
        };
        let mut server = ServerEndpoint::bind(loopback(), &c, &k, limits).unwrap();
        let addr = server.local_addr();
        let client = ClientEndpoint::new_pinned(id).unwrap();
        let alive = || {
            tokio::runtime::Handle::current()
                .metrics()
                .num_alive_tasks()
        };
        tokio::time::sleep(Duration::from_millis(100)).await;
        let baseline = alive();
        for scheme in ["https", "moqt"] {
            let u = url(addr, scheme);
            for round in 0..25 {
                let (pc, acc) = tokio::join!(client.connect(&u), server.accept());
                let (pc, acc) = (pc.unwrap(), acc.unwrap());
                match round % 3 {
                    // refused: the server closes it with an application code
                    0 => acc.closer.close(OVERLOAD_CODE, OVERLOAD_REASON),
                    // admitted, then the peer goes away
                    1 => {
                        let _adm = acc.permit.admit().ok();
                        pc.closer().close(0, "hm-test/done");
                    }
                    // taken and simply dropped by both sides
                    _ => drop(acc),
                }
                drop(pc);
            }
        }
        // A session accepted by the endpoint but never taken, whose peer disappears.
        let u = url(addr, "moqt");
        for _ in 0..10 {
            let pc = client.connect(&u).await.unwrap();
            pc.closer().close(0, "hm-test/gone");
        }
        // Everything must settle far inside the 60 s deadlines.
        let t0 = Instant::now();
        loop {
            if alive() <= baseline + 2 && server.open_connections() == 0 {
                break;
            }
            assert!(
                t0.elapsed() < Duration::from_secs(3),
                "tasks still alive long before any deadline: {} (baseline {baseline}), connections {}",
                alive(),
                server.open_connections()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // Drain what was queued but never taken, then everything is gone too.
        while let Ok(Some(_)) =
            tokio::time::timeout(Duration::from_millis(50), server.accept()).await
        {}
        assert!(server.shared.limiter.is_idle());
    }

    fn alias(a: u8, b: u8) -> SocketAddr {
        format!("127.0.{a}.{b}:0").parse().unwrap()
    }

    async fn raw_client_from(
        local: SocketAddr,
        addr: SocketAddr,
        alpn: &[u8],
    ) -> Result<(quinn::Endpoint, quinn::Connection), ()> {
        let cfg = raw_cfg(Arc::new(insecure::AcceptAnyCert(provider())), alpn);
        let ep = quinn::Endpoint::client(local).map_err(|_| ())?;
        let c = ep
            .connect_with(cfg, addr, "127.0.0.1")
            .map_err(|_| ())?
            .await
            .map_err(|_| ())?;
        Ok((ep, c))
    }

    fn reserve_limiter(per_v4_24: usize, per_v6_48: usize) -> Arc<Limiter> {
        Limiter::new(PreAdmissionLimits {
            max_admitted_sessions: 32, // reserve = 32 * 125 / 1000 = 4, heavy line at 28
            max_admitted_per_source: 100,
            max_admitted_per_v4_24: per_v4_24,
            max_admitted_per_v6_48: per_v6_48,
            admitted_reserve_aggregate_cap: 1,
            max_per_source: 100,
            max_per_v6_48: 100,
            max_preadmission_sessions: 200,
            ..Default::default()
        })
    }

    /// EXPECTED: an attacker who fills the non-reserved part of the pool from 4 IPv4 /24 blocks
    /// (7 + 7 + 7 + 7 = 28 sessions) cannot use the 4 reserve slots through fresh ADDRESSES in
    /// those same blocks (each block already holds >= the aggregate cap), while newcomers from
    /// other blocks still fit exactly in the reserve.
    #[test]
    fn r1_reserve_is_not_drained_by_fresh_addresses_in_four_v4_24_blocks() {
        let l = reserve_limiter(100, 100);
        let admit = |a: &str| l.try_pre(a.parse().unwrap()).ok().unwrap().admit();
        let mut held = Vec::new();
        for block in 1..=4 {
            for host in 1..=7 {
                held.push(admit(&format!("10.0.{block}.{host}")).ok().unwrap());
            }
        }
        assert_eq!(held.len(), 28);
        for block in 1..=4 {
            for host in 100..104 {
                assert!(
                    admit(&format!("10.0.{block}.{host}")).is_err(),
                    "a fresh address in an already-represented /24 is refused inside the reserve"
                );
            }
        }
        assert_eq!(
            l.counters.refused_admitted_reserve.load(Ordering::Relaxed),
            16
        );
        // Four newcomers from four DIFFERENT blocks fill the reserve; then the pool is full.
        for block in 11..=14 {
            held.push(admit(&format!("10.0.{block}.1")).ok().unwrap());
        }
        assert!(admit("10.0.15.1").is_err(), "pool genuinely full");
    }

    /// EXPECTED (IPv6): 7 /48 blocks x 4 sessions fill the heavy part; a /48 holds 65 536 /64
    /// sources, but each fresh /64 in a represented /48 is refused inside the reserve, so 8
    /// attacker /48s do not drain it. Newcomers from other /48s do.
    #[test]
    fn r1_reserve_is_not_drained_by_fresh_64s_in_eight_v6_48_blocks() {
        let l = reserve_limiter(100, 100);
        let admit = |a: &str| l.try_pre(a.parse().unwrap()).ok().unwrap().admit();
        let mut held = Vec::new();
        for block in 1..=7u16 {
            for host in 1..=4u16 {
                // distinct /64 inside the block's /48
                held.push(
                    admit(&format!("2001:db8:{block:x}:{host:x}::1"))
                        .ok()
                        .unwrap(),
                );
            }
        }
        assert_eq!(held.len(), 28);
        // 8 attacker /48s (the 7 above plus one more that already holds a session) try fresh /64s.
        for block in 1..=7u16 {
            for host in 0x100..0x104u16 {
                assert!(admit(&format!("2001:db8:{block:x}:{host:x}::1")).is_err());
            }
        }
        assert_eq!(
            l.counters.refused_admitted_reserve.load(Ordering::Relaxed),
            28
        );
        for block in 0x20..0x24u16 {
            held.push(admit(&format!("2001:db8:{block:x}::1")).ok().unwrap());
        }
        assert!(admit("2001:db8:30::1").is_err(), "pool genuinely full");
    }

    /// M2: inside the reserve, one source's renewals are limited to K at once, need an open
    /// same-source session, and a newcomer from another /24 is still admitted.
    #[test]
    fn m2_reserve_renewals_are_capped_per_source_and_need_an_open_session() {
        let l = Limiter::new(PreAdmissionLimits {
            max_admitted_sessions: 32,
            max_admitted_per_source: 100,
            max_admitted_per_v4_24: 100,
            admitted_reserve_aggregate_cap: 4,
            max_per_source: 100,
            max_preadmission_sessions: 200,
            ..Default::default()
        });
        let ip: IpAddr = "10.9.9.9".parse().unwrap();
        let mut held = Vec::new();
        for _ in 0..28 {
            held.push(l.try_pre(ip).ok().unwrap().admit().ok().unwrap());
        }
        let mut renewed = 0;
        for _ in 0..10 {
            if let Ok(Ok(p)) = l.try_pre(ip).map(|p| p.admit_renewal()) {
                held.push(p);
                renewed += 1;
            }
        }
        assert_eq!(
            renewed, RESERVE_RENEWALS_PER_SOURCE,
            "K reserve renewals per source"
        );
        // A renewal from a source with NO open session is no exemption at all.
        let stranger: IpAddr = "10.6.6.6".parse().unwrap();
        assert!(l.try_pre(stranger).ok().unwrap().admit_renewal().is_err());
        // A newcomer from another /24 is still admitted.
        let newcomer: IpAddr = "10.7.7.7".parse().unwrap();
        assert!(l.try_pre(newcomer).ok().unwrap().admit().is_ok());
    }

    /// M4: only OUTSTANDING overlaps count. A source with 4 connections at the reserve line renews
    /// all 4, one after another (new permit, then the old one drops), over 3 cycles.
    #[test]
    fn m4_a_source_renews_all_its_connections_over_many_cycles_at_the_reserve_line() {
        let l = Limiter::new(PreAdmissionLimits {
            max_admitted_sessions: 32,
            max_admitted_per_source: 100,
            max_admitted_per_v4_24: 100,
            admitted_reserve_aggregate_cap: 4,
            max_per_source: 100,
            max_preadmission_sessions: 200,
            ..Default::default()
        });
        let ip: IpAddr = "10.9.9.9".parse().unwrap();
        let mut others = Vec::new();
        for i in 0..24u8 {
            let o: IpAddr = format!("10.{}.0.1", 20 + i).parse().unwrap();
            others.push(l.try_pre(o).ok().unwrap().admit().ok().unwrap());
        }
        let mut mine: Vec<AdmittedPermit> = (0..4)
            .map(|_| l.try_pre(ip).ok().unwrap().admit().ok().unwrap())
            .collect(); // 28 admitted: at the reserve line
        for cycle in 0..3 {
            for i in 0..4 {
                let new = l
                    .try_pre(ip)
                    .ok()
                    .unwrap()
                    .admit_renewal()
                    .unwrap_or_else(|_| panic!("cycle {cycle} connection {i} refused"));
                let old = std::mem::replace(&mut mine[i], new);
                drop(old); // the overlap ends
            }
        }
        assert!(l
            .state
            .lock()
            .unwrap()
            .reserve_renewals_by_source
            .is_empty());
    }

    /// F1 acceptance: with the pool at the reserve line and every predecessor HELD, no amount of
    /// elapsed time releases a mark (there is no time rule): the source still has at most K
    /// reserve renewals, and the /24 aggregate holds.
    #[test]
    fn f1_held_predecessors_keep_marks_outstanding_however_long_it_takes() {
        let l = Limiter::new(PreAdmissionLimits {
            max_admitted_sessions: 32,
            max_admitted_per_source: 100,
            max_admitted_per_v4_24: 100,
            admitted_reserve_aggregate_cap: 4,
            max_per_source: 100,
            max_preadmission_sessions: 200,
            ..Default::default()
        });
        let ip: IpAddr = "10.9.9.9".parse().unwrap();
        let mut held = Vec::new();
        for i in 0..25u8 {
            let o: IpAddr = format!("10.{}.0.1", 20 + i).parse().unwrap();
            held.push(l.try_pre(o).ok().unwrap().admit().ok().unwrap());
        }
        for _ in 0..3 {
            held.push(l.try_pre(ip).ok().unwrap().admit().ok().unwrap()); // 28: the line
        }
        let mut renewals = Vec::new();
        for round in 0..3 {
            // Real time passes between rounds (a time rule, if one existed, would release marks).
            std::thread::sleep(std::time::Duration::from_millis(60));
            for _ in 0..5 {
                if let Ok(Ok(p)) = l.try_pre(ip).map(|p| p.admit_renewal()) {
                    renewals.push(p);
                }
            }
            assert_eq!(renewals.len(), RESERVE_RENEWALS_PER_SOURCE, "round {round}");
            assert_eq!(
                l.state.lock().unwrap().reserve_renewals_by_source[&SourceKey::of(ip)].len(),
                RESERVE_RENEWALS_PER_SOURCE
            );
        }
    }

    /// M4: three sources of ONE /24 renew at once: the block cap (4) is hit. With K = 2 per
    /// source, A:2 + B:2 reach the block cap, so C is refused BY THE BLOCK CAP (C itself holds no
    /// mark, so the per-source K cannot be what refuses it).
    #[test]
    fn m4_three_sources_in_one_block_hit_the_block_cap() {
        let l = Limiter::new(PreAdmissionLimits {
            max_admitted_sessions: 40,
            admitted_first_session_reserve_permille: 300, // line at 28
            max_admitted_per_source: 100,
            max_admitted_per_v4_24: 100,
            admitted_reserve_aggregate_cap: 4,
            max_per_source: 100,
            max_preadmission_sessions: 200,
            ..Default::default()
        });
        let mut held = Vec::new();
        for i in 0..25u8 {
            let o: IpAddr = format!("10.{}.0.1", 50 + i).parse().unwrap();
            held.push(l.try_pre(o).ok().unwrap().admit().ok().unwrap());
        }
        let srcs: Vec<IpAddr> = (1..=3)
            .map(|i| format!("10.7.7.{i}").parse().unwrap())
            .collect();
        for ip in &srcs {
            held.push(l.try_pre(*ip).ok().unwrap().admit().ok().unwrap()); // below 4 per block
        }
        // This source A: 2, B: 2 outstanding (4 = block cap); C's first renewal is refused.
        let mut renewals = Vec::new();
        for ip in &srcs[..2] {
            for _ in 0..2 {
                renewals.push(l.try_pre(*ip).ok().unwrap().admit_renewal().ok().unwrap());
            }
        }
        assert!(
            l.try_pre(srcs[2]).ok().unwrap().admit_renewal().is_err(),
            "block cap of 4"
        );
    }

    #[test]
    fn r1_renewal_of_a_same_source_session_is_exempt_from_the_reserve_but_not_from_other_caps() {
        let l = reserve_limiter(100, 100);
        let ip: IpAddr = "10.9.9.9".parse().unwrap();
        let mut held = Vec::new();
        for _ in 0..28 {
            held.push(l.try_pre(ip).ok().unwrap().admit().ok().unwrap());
        }
        // Inside the reserve: a plain second session from the same source is refused ...
        assert!(l.try_pre(ip).ok().unwrap().admit().is_err());
        // ... but the replacement of one of its sessions (renewal) is admitted.
        held.push(l.try_pre(ip).ok().unwrap().admit_renewal().ok().unwrap());
        // The per-source cap still applies to renewals.
        let capped = Limiter::new(PreAdmissionLimits {
            max_admitted_per_source: 1,
            max_per_source: 100,
            ..Default::default()
        });
        let _a = capped.try_pre(ip).ok().unwrap().admit().ok().unwrap();
        assert!(capped.try_pre(ip).ok().unwrap().admit_renewal().is_err());
    }

    #[test]
    fn r1_reserve_keeps_room_for_new_sources_and_v4_24_caps_a_block() {
        // Pool of 16 with a 12.5% reserve (2): heavy sources can take 14, the last 2 are for
        // sources with no session yet.
        let l = Limiter::new(PreAdmissionLimits {
            max_admitted_sessions: 16,
            max_admitted_per_source: 100,
            max_admitted_per_v4_24: 100,
            max_per_source: 100,
            max_preadmission_sessions: 100,
            ..Default::default()
        });
        let ip = |s: &str| -> IpAddr { s.parse().unwrap() };
        let admit = |l: &Arc<Limiter>, a: &str| l.try_pre(ip(a)).ok().unwrap().admit();
        let mut held = Vec::new();
        for _ in 0..14 {
            held.push(admit(&l, "10.1.0.1").ok().unwrap()); // one heavy source
        }
        assert!(
            admit(&l, "10.1.0.1").is_err(),
            "heavy source stopped at the reserve"
        );
        assert_eq!(
            l.counters.refused_admitted_reserve.load(Ordering::Relaxed),
            1
        );
        held.push(admit(&l, "10.2.0.1").ok().unwrap()); // newcomer fits in the reserve
        held.push(admit(&l, "10.3.0.1").ok().unwrap()); // another newcomer
        assert!(admit(&l, "10.4.0.1").is_err(), "pool genuinely full");
        // Shared NAT: below the reserve line a NAT with many users is unaffected.
        drop(held);
        let mut nat = Vec::new();
        for _ in 0..14 {
            nat.push(admit(&l, "203.0.113.5").ok().unwrap());
        }
        assert_eq!(
            nat.len(),
            14,
            "a shared NAT below the reserve line keeps all its users"
        );
        // /24 aggregate: 4 per block, spread over many addresses.
        let l = Limiter::new(PreAdmissionLimits {
            max_admitted_per_v4_24: 4,
            max_admitted_per_source: 100,
            max_per_source: 100,
            max_preadmission_sessions: 100,
            ..Default::default()
        });
        let mut h = Vec::new();
        for i in 1..=4 {
            h.push(admit(&l, &format!("198.51.100.{i}")).ok().unwrap());
        }
        assert!(
            admit(&l, "198.51.100.5").is_err(),
            "5th address in the same /24"
        );
        assert_eq!(
            l.counters
                .refused_admitted_per_v4_24
                .load(Ordering::Relaxed),
            1
        );
        assert!(
            admit(&l, "198.51.101.1").is_ok(),
            "another /24 is unaffected"
        );
        drop(h);
        assert!(admit(&l, "198.51.100.5").is_ok(), "slots are released");
    }

    /// R1 over real QUIC with distinct loopback source addresses (127.0.N.M), no root needed.
    #[tokio::test]
    async fn r1_distinct_loopback_sources_over_real_quic() {
        let (c, k, id) = fixture("r1-real");
        let limits = PreAdmissionLimits {
            max_admitted_sessions: 8, // reserve = 8 * 125 / 1000 = 1
            max_admitted_per_source: 100,
            max_per_source: 100,
            max_preadmission_sessions: 100,
            handshake_deadline: Duration::from_secs(30),
            admission_deadline: Duration::from_secs(60),
            ..Default::default()
        };
        let mut server = ServerEndpoint::bind(loopback(), &c, &k, limits).unwrap();
        let u = url(server.local_addr(), "moqt");
        let mut admitted = Vec::new();
        let mut keep = Vec::new();
        // Source 127.0.1.2 takes everything up to the reserve line (7 of 8).
        let heavy = ClientEndpoint::new_pinned_bound(id, alias(1, 2)).unwrap();
        for i in 0..8 {
            let (pc, acc) = tokio::join!(heavy.connect(&u), server.accept());
            let (pc, acc) = (pc.unwrap(), acc.unwrap());
            assert_eq!(acc.remote.ip().to_string(), "127.0.1.2");
            match acc.permit.admit() {
                Ok(p) => admitted.push(p),
                Err(Overload) => assert_eq!(i, 7, "only the 8th (inside the reserve) is refused"),
            }
            keep.push((pc, acc.closer));
        }
        assert_eq!(admitted.len(), 7);
        // A second source in ANOTHER /24 still gets in (reserve; a newcomer from the heavy source's own
        // /24 would be refused by the aggregate cap), a third finds the pool full.
        let second = ClientEndpoint::new_pinned_bound(id, alias(3, 3)).unwrap();
        let (pc, acc) = tokio::join!(second.connect(&u), server.accept());
        let (pc, acc) = (pc.unwrap(), acc.unwrap());
        assert_eq!(acc.remote.ip().to_string(), "127.0.3.3");
        admitted.push(
            acc.permit
                .admit()
                .ok()
                .expect("first session of a new source fits"),
        );
        keep.push((pc, acc.closer));
        let third = ClientEndpoint::new_pinned_bound(id, alias(4, 4)).unwrap();
        let (pc, acc) = tokio::join!(third.connect(&u), server.accept());
        let (_pc, acc) = (pc.unwrap(), acc.unwrap());
        assert!(acc.permit.admit().is_err(), "pool is full for everyone");
        assert_eq!(admitted.len(), 8);
        drop(keep);
    }

    /// P1: pre-admission pool pressure from many distinct sources, MEASURED on loopback with the
    /// DEFAULT limits, except a longer handshake deadline: at the default 3 s a busy host can still
    /// be filling the pool when the first slots expire, and a later source then takes a freed slot.
    /// Prints `P1 MEASURED ...` lines (run with --nocapture).
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn p1_distinct_source_pool_pressure_and_recovery() {
        let (c, k, _id) = fixture("p1");
        let limits = PreAdmissionLimits {
            handshake_deadline: Duration::from_secs(12), // longer than any client below waits
            ..Default::default()
        };
        let pool = limits.max_preadmission_sessions;
        let hs = limits.handshake_deadline;
        let server = ServerEndpoint::bind(loopback(), &c, &k, limits).unwrap();
        let addr = server.local_addr();
        let n_sources = pool + 40;
        // One stalled (TLS done, no CONNECT) connection per DISTINCT source address.
        let t_fill = Instant::now();
        let mut tasks = Vec::new();
        for i in 0..n_sources {
            let local = alias(2, (i + 1) as u8);
            tasks.push(tokio::spawn(async move {
                tokio::time::timeout(
                    Duration::from_secs(10),
                    raw_client_from(local, addr, WT_ALPN),
                )
                .await
                .ok()
                .and_then(|r| r.ok())
            }));
        }
        let mut held = Vec::new();
        for t in tasks {
            if let Some(h) = t.await.unwrap() {
                held.push(h);
            }
        }
        let fill_ms = t_fill.elapsed().as_millis();
        let cn = server.counters();
        let refused = cn.refused_pool.load(Ordering::Relaxed);
        eprintln!(
            "P1 MEASURED sources={n_sources} held={} refused_pool={refused} pending_peak_now={} fill_ms={fill_ms}",
            held.len(),
            server.pending_handshakes()
        );
        assert!(held.len() <= pool, "never more than the pool");
        // The MEASURED figures of the notes: all 128 pool slots held, the other 40 refused.
        assert_eq!(held.len(), pool, "the pool was exactly filled");
        assert_eq!(
            refused as usize,
            n_sources - pool,
            "the rest refused with `refused_pool`"
        );
        // A legitimate viewer from a fresh address is refused while the pool is full ...
        let fresh = alias(3, 1);
        let probe = tokio::time::timeout(
            Duration::from_secs(2),
            raw_client_from(fresh, addr, WT_ALPN),
        )
        .await;
        let refused_while_full = !matches!(probe, Ok(Ok(_)));
        eprintln!("P1 MEASURED legit_viewer_refused_while_pool_full={refused_while_full}");
        // ... and gets in once the stalled handshakes hit the handshake deadline.
        let t0 = Instant::now();
        let mut recovered_ms = None;
        while t0.elapsed() < hs + Duration::from_secs(4) {
            if raw_client_from(fresh, addr, WT_ALPN).await.is_ok() {
                recovered_ms = Some(t0.elapsed().as_millis());
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        eprintln!(
            "P1 MEASURED recovery_ms_after_fill={recovered_ms:?} (handshake deadline {} ms) pool_deadline_closes={}",
            hs.as_millis(),
            cn.handshake_deadline_closes.load(Ordering::Relaxed)
        );
        assert!(refused_while_full, "the pool was exhausted for newcomers");
        assert!(
            recovered_ms.is_some(),
            "the pool must free itself at the deadline"
        );
    }
}
