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
//! * `PinnedConnection` and `AcceptedSession` carry `legacy_conn_id` (INTERIM, v1 admission only;
//!   NF-2 deletes it): the initial destination connection id string, i.e. the value
//!   moq-native exposed as `ConnInfo.id` (server) / the connect() tuple's second element (client).
//! * `ServerEndpoint::accept` is `&mut self -> Option<AcceptedSession>`; handshakes run in
//!   internal tasks so one stalled client never blocks `accept`.
//! * Pre-admission stream limits (bidi 4 / uni 8) are applied through the quinn `ServerConfig`
//!   transport config and raised with [`SessionCloser::raise_stream_limits`].
//! * Receive windows keep the quinn defaults (the R10 values ARE the defaults).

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
use tokio::sync::mpsc;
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
/// DEF: pre-admission concurrent bidirectional streams the peer may open.
pub const PREADMISSION_BIDI_STREAMS: u32 = 4;
/// DEF: pre-admission concurrent unidirectional streams the peer may open.
pub const PREADMISSION_UNI_STREAMS: u32 = 8;
/// quinn default, used when raising limits after admission.
pub const ADMITTED_STREAMS: u32 = 100;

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
    #[error("peer certificate does not match the pinned transport identity")]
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
    #[error("SSLKEYLOGFILE is set; refusing to start a release build (TLS secrets would be written to disk)")]
    SslKeyLogFileSet,
}

/// Release builds refuse to start when `SSLKEYLOGFILE` is set. Debug builds accept it (this module
/// never installs `KeyLogFile` regardless). Binaries call this first thing in `main`.
pub fn refuse_if_sslkeylogfile_set() -> Result<(), StartupError> {
    check_sslkeylogfile(
        std::env::var_os("SSLKEYLOGFILE").as_deref(),
        !cfg!(debug_assertions),
    )
}

fn check_sslkeylogfile(value: Option<&std::ffi::OsStr>, release: bool) -> Result<(), StartupError> {
    match value {
        Some(_) if release => Err(StartupError::SslKeyLogFileSet),
        _ => Ok(()),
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
    /// Crate-internal access to the secret bytes (for NF-2 binding derivation).
    #[allow(dead_code)]
    pub(crate) fn as_bytes(&self) -> &[u8; 32] {
        &self.0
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
    pub mode: TransportMode,
    pub exporter: Exporter,
    /// Our own certificate fingerprint (server); `None` for a client without a client certificate.
    pub local_fp: Option<TransportIdentity>,
    /// The peer's certificate fingerprint as observed on the connection (client: the pinned server).
    pub peer_fp: Option<TransportIdentity>,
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
    pub max_admitted_sessions: usize,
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
            max_admitted_sessions: MAX_ADMITTED_SESSIONS,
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
}

#[derive(Default)]
struct LimiterState {
    pending: usize,
    pre: usize,
    admitted: usize,
    pre_by_source: HashMap<SourceKey, usize>,
}

/// Observable counters (no peer data).
#[derive(Debug, Default)]
pub struct TransportCounters {
    pub accepted: AtomicU64,
    pub refused_pending_cap: AtomicU64,
    pub refused_pool: AtomicU64,
    pub retries_sent: AtomicU64,
    pub handshake_deadline_closes: AtomicU64,
    pub handshake_failures: AtomicU64,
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

    /// Take a slot in the pre-admission pool (aggregate and per-source).
    pub(crate) fn try_pre(self: &Arc<Self>, ip: IpAddr) -> Option<PreAdmissionPermit> {
        let key = SourceKey::of(ip);
        let mut s = self.state.lock().unwrap();
        if s.pre >= self.limits.max_preadmission_sessions {
            return None;
        }
        let per = s.pre_by_source.get(&key).copied().unwrap_or(0);
        if per >= self.limits.max_per_source {
            return None;
        }
        s.pre += 1;
        s.pre_by_source.insert(key, per + 1);
        Some(PreAdmissionPermit {
            limiter: self.clone(),
            key,
        })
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
}

/// The admitted pool is exhausted. Callers close the connection with
/// `(OVERLOAD_CODE, OVERLOAD_REASON)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Overload;

impl PreAdmissionPermit {
    /// Convert to an admitted slot (releases the pre-admission slot in all cases).
    pub fn admit(self) -> Result<AdmittedPermit, Overload> {
        let limiter = self.limiter.clone();
        let mut s = limiter.state.lock().unwrap();
        if s.admitted >= limiter.limits.max_admitted_sessions {
            // `self` drops below, releasing the pre-admission slot.
            return Err(Overload);
        }
        s.admitted += 1;
        drop(s);
        Ok(AdmittedPermit { limiter })
    }
}

impl Drop for PreAdmissionPermit {
    fn drop(&mut self) {
        let mut s = self.limiter.state.lock().unwrap();
        s.pre = s.pre.saturating_sub(1);
        if let Some(n) = s.pre_by_source.get_mut(&self.key) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                s.pre_by_source.remove(&self.key);
            }
        }
    }
}

/// RAII slot in the admitted pool (separate from the pre-admission pool).
pub struct AdmittedPermit {
    limiter: Arc<Limiter>,
}
impl Drop for AdmittedPermit {
    fn drop(&mut self) {
        let mut s = self.limiter.state.lock().unwrap();
        s.admitted = s.admitted.saturating_sub(1);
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
#[derive(Clone)]
pub struct SessionCloser {
    session: web_transport::Session,
    conn: quinn::Connection,
}

impl SessionCloser {
    /// Close with an application code. `reason` is `'static` so only fixed tokens can be sent (R14).
    pub fn close(&self, code: u32, reason: &'static str) {
        self.session.close(code, reason);
    }

    /// Raise the peer-opened stream limits after admission (pre-admission limits are small).
    pub fn raise_stream_limits(&self, bidi: u32, uni: u32) {
        self.conn
            .set_max_concurrent_bi_streams(quinn::VarInt::from_u32(bidi));
        self.conn
            .set_max_concurrent_uni_streams(quinn::VarInt::from_u32(uni));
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
    /// Monotonic per-endpoint connection sequence number.
    pub conn_seq: u64,
    /// Admission deadline for NF-2 (`Incoming` time + `admission_deadline`).
    pub deadline: Instant,
    pub closer: SessionCloser,
    /// Pre-admission slot; convert with [`PreAdmissionPermit::admit`] at admission.
    pub permit: PreAdmissionPermit,
    /// INTERIM (v1 admission only; NF-2 deletes this): initial destination connection id string,
    /// identical to moq-native's `ConnInfo.id`.
    pub legacy_conn_id: String,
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
    seq: AtomicU64,
}

/// Owned QUIC server endpoint (both ALPNs) with bounded pre-admission resources.
pub struct ServerEndpoint {
    endpoint: quinn::Endpoint,
    local_addr: SocketAddr,
    shared: Arc<ServerShared>,
    rx: mpsc::Receiver<AcceptedSession>,
    task: JoinHandle<()>,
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

        let mut transport = transport_config();
        transport
            .max_concurrent_bidi_streams(quinn::VarInt::from_u32(limits.preadmission_bidi_streams));
        transport
            .max_concurrent_uni_streams(quinn::VarInt::from_u32(limits.preadmission_uni_streams));
        let mut server_config = quinn::ServerConfig::with_crypto(Arc::new(quic_tls));
        server_config.transport_config(Arc::new(transport));
        server_config.max_incoming(limits.max_incoming);
        server_config.incoming_buffer_size(limits.incoming_buffer_size);
        server_config.incoming_buffer_size_total(limits.incoming_buffer_size_total);

        let endpoint = quinn::Endpoint::server(server_config, addr)
            .map_err(|e| TransportError::Io(e.kind().to_string()))?;
        let local_addr = endpoint
            .local_addr()
            .map_err(|e| TransportError::Io(e.kind().to_string()))?;

        let shared = Arc::new(ServerShared {
            limiter: Limiter::new(limits.clone()),
            limits,
            identity,
            seq: AtomicU64::new(0),
        });
        let (tx, rx) = mpsc::channel(shared.limits.max_preadmission_sessions.max(1));
        let task = tokio::spawn(accept_loop(endpoint.clone(), shared.clone(), tx));
        Ok(Self {
            endpoint,
            local_addr,
            shared,
            rx,
            task,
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
    pub async fn accept(&mut self) -> Option<AcceptedSession> {
        self.rx.recv().await
    }

    /// Counters for refusals / retries / deadline closes.
    pub fn counters(&self) -> &TransportCounters {
        &self.shared.limiter.counters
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
        self.endpoint.set_server_config(None);
    }
}

async fn accept_loop(
    endpoint: quinn::Endpoint,
    shared: Arc<ServerShared>,
    tx: mpsc::Sender<AcceptedSession>,
) {
    let mut tasks: JoinSet<()> = JoinSet::new();
    loop {
        tokio::select! {
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else { break };
                on_incoming(incoming, &shared, &tx, &mut tasks);
            }
            Some(_) = tasks.join_next(), if !tasks.is_empty() => {}
        }
    }
}

fn on_incoming(
    incoming: quinn::Incoming,
    shared: &Arc<ServerShared>,
    tx: &mpsc::Sender<AcceptedSession>,
    tasks: &mut JoinSet<()>,
) {
    let started = Instant::now();
    let limiter = &shared.limiter;
    let remote = incoming.remote_address();

    // Retry before spending any per-connection state, when under handshake pressure.
    if !incoming.remote_address_validated()
        && limiter.pending_now() >= shared.limits.retry_threshold
    {
        match incoming.retry() {
            Ok(()) => {
                limiter
                    .counters
                    .retries_sent
                    .fetch_add(1, Ordering::Relaxed);
            }
            Err(e) => e.into_incoming().refuse(),
        }
        return;
    }
    let Some(pending) = limiter.try_pending() else {
        limiter
            .counters
            .refused_pending_cap
            .fetch_add(1, Ordering::Relaxed);
        incoming.refuse();
        return;
    };
    let Some(permit) = limiter.try_pre(remote.ip()) else {
        limiter
            .counters
            .refused_pool
            .fetch_add(1, Ordering::Relaxed);
        incoming.refuse();
        return;
    };
    let legacy_conn_id = incoming.orig_dst_cid().to_string();
    let Ok(connecting) = incoming.accept() else {
        return;
    };

    let shared = shared.clone();
    let tx = tx.clone();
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
                let accepted = AcceptedSession {
                    closer: SessionCloser {
                        session: h.session.clone(),
                        conn: h.conn,
                    },
                    session: h.session,
                    transport: h.binding.mode,
                    binding: h.binding,
                    remote,
                    conn_seq: shared.seq.fetch_add(1, Ordering::Relaxed),
                    deadline: started + shared.limits.admission_deadline,
                    permit,
                    legacy_conn_id,
                };
                let _ = tx.send(accepted).await;
            }
            Err(()) => drop(permit),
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
            conn.close(0u32.into(), HANDSHAKE_FAILED_REASON.as_bytes());
            Err(())
        }
        Err(_) => {
            counters
                .handshake_deadline_closes
                .fetch_add(1, Ordering::Relaxed);
            conn.close(OVERLOAD_CODE.into(), DEADLINE_REASON.as_bytes());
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
    let binding = ChannelBinding {
        mode,
        exporter: export(conn, mode)?,
        local_fp: Some(*local),
        peer_fp: None,
    };
    Ok((web_transport::Session::from(session), binding))
}

// ------------------------------------------------------------------------------------------
// Client
// ------------------------------------------------------------------------------------------

/// A connected, pinned client session.
pub struct PinnedConnection {
    pub session: web_transport::Session,
    pub transport: TransportMode,
    pub binding: ChannelBinding,
    pub verified_peer: VerifiedPeer,
    pub closer: SessionCloser,
    /// INTERIM (v1 admission only; NF-2 deletes this): the initial destination connection id the
    /// client chose, equal to the server's [`AcceptedSession::legacy_conn_id`].
    pub legacy_conn_id: String,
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
    /// `Some` for pinned endpoints. `None` only for the test-only unpinned constructor.
    expected: Option<TransportIdentity>,
}

impl ClientEndpoint {
    /// The only production constructor: connections succeed only for `expected`.
    pub fn new_pinned(expected: TransportIdentity) -> Result<Self, TransportError> {
        let verifier = Arc::new(PinnedFingerprintVerifier::new(expected, provider()));
        Self::build(verifier, Some(expected))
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
        let tls = client_tls_config(verifier)?;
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
            transport: Arc::new(transport_config()),
            ipv6,
            expected,
        })
    }

    /// Connect to `url` (`https://` = WebTransport/h3, `moqt://` = raw QUIC).
    pub async fn connect(&self, url: &Url) -> Result<PinnedConnection, TransportError> {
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

        // Capture the initial destination CID (INTERIM legacy_conn_id), as moq-native did.
        let captured: Arc<Mutex<Option<quinn::ConnectionId>>> = Arc::new(Mutex::new(None));
        let cap = captured.clone();
        config.initial_dst_cid_provider(Arc::new(move || {
            let mut b = [0u8; 16];
            let _ = provider().secure_random.fill(&mut b);
            let cid = quinn::ConnectionId::new(&b);
            *cap.lock().unwrap() = Some(cid);
            cid
        }));

        let conn = self
            .endpoint
            .connect_with(config, addr, &host)
            .map_err(|_| TransportError::Connect)?
            .await
            .map_err(|_| TransportError::Connect)?;
        let legacy_conn_id = captured
            .lock()
            .unwrap()
            .as_ref()
            .map(|c| c.to_string())
            .ok_or(TransportError::Connect)?;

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
                web_transport_quinn::Session::connect(conn.clone(), request)
                    .await
                    .map_err(|_| TransportError::Session)?
            }
            TransportMode::RawQuic => web_transport_quinn::Session::raw(
                conn.clone(),
                url.clone(),
                web_transport_quinn::proto::ConnectResponse::default(),
            ),
        };
        let binding = ChannelBinding {
            mode,
            exporter: export(&conn, mode)?,
            local_fp: None,
            peer_fp: Some(observed),
        };
        let session = web_transport::Session::from(session);
        Ok(PinnedConnection {
            closer: SessionCloser {
                session: session.clone(),
                conn,
            },
            session,
            transport: mode,
            binding,
            verified_peer: VerifiedPeer::new(observed),
            legacy_conn_id,
        })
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
        assert!(check_sslkeylogfile(None, true).is_ok());
        assert!(check_sslkeylogfile(Some(OsStr::new("/x")), false).is_ok());
        assert!(matches!(
            check_sslkeylogfile(Some(OsStr::new("/x")), true),
            Err(StartupError::SslKeyLogFileSet)
        ));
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
        let p1 = l.try_pre(a).unwrap();
        let p2 = l.try_pre(a).unwrap();
        assert!(l.try_pre(a).is_none(), "per-IPv4 cap");
        let p3 = l.try_pre(b).unwrap();
        assert!(l.try_pre(b).is_none(), "aggregate pre-admission cap");
        // Admitting moves a slot out of the pre pool without consuming another pre slot.
        let adm = p1.admit().unwrap();
        assert_eq!(l.pre_now(), 2);
        assert_eq!(l.admitted_now(), 1);
        // A full admitted pool does not consume or block pre-admission accounting beyond the permit.
        assert!(p2.admit().is_err(), "admitted pool exhausted -> Overload");
        assert_eq!(l.pre_now(), 1, "failed admit released its pre slot");
        let _p4 = l.try_pre(a).unwrap();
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
        let _x = l2.try_pre(v6a).unwrap();
        assert!(l2.try_pre(v6b).is_none(), "same /64 shares one bucket");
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
            assert_eq!(pc.legacy_conn_id, acc.legacy_conn_id, "{scheme}");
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
        let cfg = raw_cfg(Arc::new(insecure::AcceptAnyCert(provider())), WT_ALPN);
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
        match err {
            quinn::ConnectionError::ApplicationClosed(ac) => {
                assert_eq!(u64::from(ac.error_code), u64::from(OVERLOAD_CODE));
                assert_eq!(ac.reason.as_ref(), DEADLINE_REASON.as_bytes());
            }
            other => panic!("unexpected close: {other:?}"),
        }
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
}
