//! [`ReconnectingSubscriber`]: a subscription that recovers from a failed MoQ
//! session by establishing a **new** one.
//!
//! **Reconnection always establishes a new MoQ/QUIC session. The failed
//! transport connection is never resumed** - the dead session is dropped and a
//! fresh QUIC connection, TLS handshake (against the *currently discovered*
//! `TransportIdentity`) and MoQ subscription are made from scratch.
//!
//! ```text
//! connected ──objects──▶ ...
//!     │ recv -> Err(TransportLost)          (holochain_moq_realtime, 8A-1)
//!     ▼
//! Reconnecting{attempt} ── discover endpoint (PeerDirectory) ─▶ connect ─▶ subscribe
//!     │ ok                                   │ all attempts failed
//!     ▼                                      ▼
//! Connected (Event::Reconnected)           Failed (Err(Exhausted))
//! ```
//!
//! Discovery (the control plane) happens **only while establishing a session**,
//! at the start and on each reconnect attempt, so a restarted peer that
//! republished its endpoint is found. It never happens while objects are being
//! received: `next` reads the subscription and touches the directory only after
//! that subscription has failed.
//!
//! How a session ends is not ambiguous (see `holochain_moq_realtime::TransportLost`):
//!
//! | ending | result |
//! |---|---|
//! | publisher finished the track | `Event::Completed`, state `Completed` - never reconnected |
//! | transport/session failure (`TransportLost`) | reconnect, then `Event::Reconnected` |
//! | the publisher offers another namespace (`NamespaceNotOffered`) | one more try with freshly discovered endpoints, then terminal `Err(Subscription)`, state `Failed` |
//! | any other subscription error | terminal `Err(Subscription)`, state `Failed` |
//! | caller called [`ReconnectingSubscriber::shutdown`] | state `ShutDown`, `next` -> `Err(ShutDown)`; nothing is reconnected |
//! | all attempts failed | terminal `Err(Exhausted)`, state `Failed` |
//!
//! Out of scope: NAT traversal, relays, session resumption, and any reconnect
//! state in the control plane.

use crate::{directory::PeerDirectory, error::NodeError, node::AdmissionProof, node::RealtimeNode};
use bytes::Bytes;
use holochain_moq_protocol::{AgentPubKeyB64, Stream};
use holochain_moq_realtime::{
    is_admission_refused, is_namespace_not_offered, is_transport_lost, quic_transport::SetupError,
    retryable_admission_code, signer_budget_peek, signer_budget_wait, transport::Subscription,
    MoqSubscribeNode, MoqSubscription, SubscriptionStats, TransportPath, ADMISSION_EXPIRED_CODE,
};
use std::{sync::Arc, time::Duration};
use thiserror::Error;
use tokio::sync::watch;

/// How many times, and how patiently, a session is (re)established. Injectable
/// so tests are deterministic (`Duration::ZERO` delays).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Attempts per (re)connection, at least 1.
    pub max_attempts: u32,
    /// Delay before the 2nd attempt; it doubles for each later one.
    pub initial_delay: Duration,
    /// Upper bound for the delay.
    pub max_delay: Duration,
}

impl Default for RetryPolicy {
    /// 3 attempts, 100 ms then 200 ms between them.
    fn default() -> Self {
        Self {
            max_attempts: 3,
            initial_delay: Duration::from_millis(100),
            max_delay: Duration::from_secs(2),
        }
    }
}

impl RetryPolicy {
    /// Bounded live-watch recovery policy tuned for real network interruptions:
    /// 12 attempts, 250 ms initial delay doubling up to 2 s (~17.75 s backoff
    /// budget). Recovers automatically from 5 s and 10 s interruptions while
    /// starting no attempt after about 24 s, so dead sessions never poll indefinitely (one
    /// attempt may itself take up to `ATTEMPT_LIMIT` if a conductor call hangs).
    pub const fn live_recovery() -> Self {
        Self {
            max_attempts: 12,
            initial_delay: Duration::from_millis(250),
            max_delay: Duration::from_secs(2),
        }
    }

    /// The wait before `attempt` (1-based): none before the first, then
    /// `initial_delay`, doubling, capped at `max_delay`.
    pub fn delay_before(&self, attempt: u32) -> Duration {
        if attempt <= 1 {
            return Duration::ZERO;
        }
        let doublings = (attempt - 2).min(31);
        self.initial_delay
            .saturating_mul(1u32 << doublings)
            .min(self.max_delay)
    }

    /// [`Self::delay_before`] with equal-spread jitter: `unit` in `[0, 1)` scales the delay to
    /// between 75% and 100% of it, so many viewers that lost the same publisher do not retry in
    /// lockstep. It never exceeds `delay_before`, so the total backoff budget is unchanged.
    pub fn jittered_delay_before(&self, attempt: u32, unit: f64) -> Duration {
        let base = self.delay_before(attempt);
        let unit = if unit.is_finite() {
            unit.clamp(0.0, 1.0)
        } else {
            0.0
        };
        base.mul_f64(0.75 + 0.25 * (1.0 - unit))
    }
}

/// A uniformly distributed value in `[0, 1)` from std's per-process randomised hasher (no extra
/// dependency); used only to spread reconnect attempts, never for anything security relevant.
fn random_unit() -> f64 {
    use std::hash::{BuildHasher, Hasher};
    let bits = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish();
    (bits >> 11) as f64 / (1u64 << 53) as f64
}

/// What [`ReconnectingSubscriber::on_session_lost`] decided.
#[derive(Debug, PartialEq, Eq)]
enum SessionLoss {
    /// The signer budget was exhausted (the signer was not called): wait this long, then redial.
    /// NOT a failed admission: the backoff gate is untouched and nothing is counted.
    Wait(Duration),
    /// Redial after this delay (counts a signature).
    Gated(Duration),
    /// Do not redial (an age expiry that recurs within seconds).
    GiveUp,
    /// Not a signature-amplifying loss: the ordinary reconnect policy applies.
    Ungated,
}

/// Whether a failed connection setup can become successful by trying a fresh endpoint/session.
/// This is deliberately based on typed transport causes: display strings are not a retry API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SetupDisposition {
    Retry,
    RetryPinMismatchOnce,
    Terminal,
}

fn setup_error(err: &NodeError) -> Option<SetupError> {
    let source = match err {
        NodeError::ConnectionFailed { source, .. }
        | NodeError::SubscriptionFailed { source, .. } => source,
        _ => return None,
    };
    source
        .chain()
        .find_map(|cause| cause.downcast_ref::<SetupError>().copied())
}

fn setup_disposition(err: &NodeError) -> Option<SetupDisposition> {
    // A definitive refusal by the peer, kept in step with `node::is_terminal_direct_error`.
    if let NodeError::ConnectionFailed { source, .. }
    | NodeError::SubscriptionFailed { source, .. } = err
    {
        if is_admission_refused(source) {
            return Some(SetupDisposition::Terminal);
        }
    }
    setup_error(err).map(|cause| match cause {
        SetupError::TransportUnavailable | SetupError::AdmissionTimeout => SetupDisposition::Retry,
        SetupError::PinMismatch => SetupDisposition::RetryPinMismatchOnce,
        SetupError::AuthRejected | SetupError::Cancelled | SetupError::UnsupportedPeerVersion => {
            SetupDisposition::Terminal
        }
    })
}

/// Pause before reconnecting after the FIRST admission-coded close (jittered 75-100%).
pub const ADMISSION_CLOSE_MIN_DELAY: Duration = Duration::from_secs(1);
/// Cap of the exponential backoff between reconnects after repeated admission-coded closes of
/// sessions that did not live long (`0x4146` overload / deadline, `0x4147` policy changed): 1, 2, 4,
/// ... up to this. Never terminal: an overloaded publisher recovers, and so does the viewer.
pub const ADMISSION_CLOSE_MAX_DELAY: Duration = Duration::from_secs(60);
/// A session that lived at least this long counts as healthy and resets the backoff.
pub const HEALTHY_SESSION: Duration = Duration::from_secs(10);

/// Longest wait before redialling when only ONE path's signer window (its certificate, or the relay
/// fallback share) is exhausted while the session still has budget: the direct path may be back.
const PATH_BUDGET_RETRY: Duration = Duration::from_secs(15);

/// Pause before the single retry after a publisher that offers another namespace: its newest
/// endpoint advertisement may not have reached us yet.
const NAMESPACE_RETRY_DELAY: Duration = Duration::from_secs(1);

/// Limit for one connection attempt (admission check, discovery, direct dial, relay dial). Above the
/// two dials it may contain (10 s connect and 5 s setup each); it stops a directory call that never
/// answers.
const ATTEMPT_LIMIT: Duration = Duration::from_secs(40);
/// An age-expiry close (`0x4145`) is retried with a fresh proof; but if the NEW session is expired
/// again within this long, the publisher's age is not workable for this viewer and it is terminal
/// ("retryable once in quick succession"). A normal expiry (a long-lived session) never is.
pub const EXPIRY_RETRY_FLOOR: Duration = Duration::from_secs(5);

/// Backoff and recurrence gate for admission-coded closes. Every retry costs a signature (an
/// application-side zome call).
///
/// THE BOUND on signer calls is NOT this gate: it is the signer budget inside
/// `holochain_moq_realtime::admission::present_proof` (three sliding windows that must all have
/// room: per session id 8 per 60 s and 240 per hour, of which a relay fallback may use 6 and 180;
/// per (publisher certificate, session) 8 and 120; process-wide 64 and 960), covering `establish` retries, reconnects and renewals. A publisher
/// that rotates its certificate gets no fresh budget (the session window does not depend on it).
/// When exhausted `present_proof` returns a typed retryable `SignerBudgetExhausted { retry_after }`
/// WITHOUT calling the signer; `on_session_lost` answers `SessionLoss::Wait`: wait (visible through
/// `budget_throttle()`), redial, gate untouched, no failed admission counted. A wait longer than
/// `max_budget_wait` (default 90 s) ends in `ReconnectError::Subscription(SignerBudgetExhausted)`
/// and the `Failed` state. The session-level budget is also checked BEFORE dialling; the per-pin
/// and relay-fallback windows are only known after the dial; a refusal by one of those alone waits at
/// most [`PATH_BUDGET_RETRY`], so a direct path that has recovered is used soon. (Direct is always
/// dialled first: an exhausted DIRECT pin is therefore met again until `max_budget_wait`.)
///
/// This gate only spaces redials after admission-coded closes. Per-minute figures below are
/// UNMEASURED ESTIMATES of the gate alone (no test asserts them; the budget makes them moot).
/// * kill every session at once: about 7 in the first minute, then about one per minute (ESTIMATE);
/// * hold each session 10 s then close plainly: about 5-6 per minute (ESTIMATE).
///
/// MEASURED (`crates/realtime/tests/nf_36c_signer_budget.rs`): against a hostile publisher that
/// ends every session right after the proof (each close code, a dropped connection, and a NEW
/// certificate per connection) the signer ran exactly 8 times in 30 attempts. The 100 ms spacing
/// in `present_proof` is a burst smoother, not a bound.
#[derive(Debug, Default)]
pub struct AdmissionCloseGate {
    consecutive: u32,
    session_started: Option<tokio::time::Instant>,
}

impl AdmissionCloseGate {
    /// Forget the backoff (a healthy proof session ended).
    pub fn reset(&mut self) {
        self.consecutive = 0;
    }

    pub fn session_started(&mut self, at: tokio::time::Instant) {
        self.session_started = Some(at);
    }

    /// How long the current session has lived (zero when none was recorded).
    pub fn lived(&self, now: tokio::time::Instant) -> Duration {
        self.session_started
            .map_or(Duration::ZERO, |t| now.saturating_duration_since(t))
    }

    /// `Ok(delay)`: reconnect after `delay`. `Err(())`: do not retry (only an age expiry that
    /// recurs within [`EXPIRY_RETRY_FLOOR`] of the new session starting).
    pub fn on_close(&mut self, code: u32, now: tokio::time::Instant) -> Result<Duration, ()> {
        let lived = self
            .session_started
            .map_or(Duration::ZERO, |t| now.saturating_duration_since(t));
        if code == ADMISSION_EXPIRED_CODE && lived < EXPIRY_RETRY_FLOOR {
            return Err(());
        }
        if lived >= HEALTHY_SESSION {
            self.consecutive = 0;
        }
        self.consecutive = self.consecutive.saturating_add(1);
        let base = ADMISSION_CLOSE_MIN_DELAY
            .saturating_mul(1u32 << (self.consecutive - 1).min(16))
            .min(ADMISSION_CLOSE_MAX_DELAY);
        Ok(base.mul_f64(0.75 + 0.25 * (1.0 - random_unit())))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    Connected,
    /// Establishing a new session; `attempt` is 1-based.
    Reconnecting {
        attempt: u32,
    },
    /// The publisher finished the track cleanly.
    Completed,
    /// The caller shut the subscriber down.
    ShutDown,
    /// Terminal failure.
    Failed,
}

/// Why and for how long a reconnect is waiting for the signer budget (visible via
/// [`ReconnectingSubscriber::budget_throttle`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetThrottle {
    /// How long the current wait lasts, from when it started.
    pub wait: Duration,
    pub reason: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// An object from the current session.
    Object(Bytes),
    /// The previous session failed and a **new** one is now established after
    /// `attempts` attempt(s). Objects may have been missed in between.
    Reconnected { attempts: u32 },
    /// The publisher ended the track cleanly. Repeats on further calls.
    Completed,
}

#[derive(Debug, Error)]
pub enum ReconnectError {
    #[error("could not establish a session after {attempts} attempt(s): {source}")]
    Exhausted {
        attempts: u32,
        #[source]
        source: NodeError,
    },
    /// The subscription failed for a reason other than a lost transport, which
    /// reconnecting would not fix.
    #[error("subscription failed: {0}")]
    Subscription(#[source] anyhow::Error),
    #[error("the subscriber was shut down by the caller")]
    ShutDown,
    #[error("the subscriber already failed terminally")]
    AlreadyFailed,
}

struct Session {
    // Keeps the QUIC endpoint of this session alive.
    _node: MoqSubscribeNode,
    sub: MoqSubscription,
    /// The added tracks, until the caller takes them.
    added: Vec<MoqSubscription>,
    /// The path this session was established over.
    path: TransportPath,
}

/// The clock (milliseconds since the Unix epoch) a live-endpoint session consults on
/// every (re)connection attempt. Injected, so this crate still reads no clock.
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// A check run before **every** attempt to establish a session - the first and each
/// reconnect - that may refuse it. `Ok(())` lets the attempt go on to discovery and
/// dialling; an error stops it before anything is dialled. This crate knows nothing about
/// what is being checked (the application decides, e.g. "is this session still joinable").
/// A refusal is final for that (re)connection: it is not retried.
pub type Admission = Arc<
    dyn Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), NodeError>> + Send>>
        + Send
        + Sync,
>;

/// A subscription to one discovered stream that survives transport failures.
pub struct ReconnectingSubscriber<D: PeerDirectory> {
    node: Arc<RealtimeNode<D>>,
    /// `Some`: only endpoints whose advertisements are live at `clock()` are dialled
    /// (see `RealtimeNode::connect_direct_first_live`). `None`: every advertised
    /// endpoint is eligible, as before.
    clock: Option<Clock>,
    /// `Some`: consulted before every attempt (see [`Admission`]). `None`: as before.
    admission: Option<Admission>,
    /// Stage 14F: what to present, if anything, to prove admission to a *private*
    /// session - presented fresh on every attempt, the first and each reconnect
    /// (never cached from an earlier attempt), exactly as `clock`/`admission` are.
    admission_proof: AdmissionProof,
    agent: AgentPubKeyB64,
    stream: Stream,
    /// Optional tracks subscribed beside the stream's own on every session.
    added_tracks: Vec<String>,
    policy: RetryPolicy,
    session: Option<Session>,
    state: watch::Sender<ConnectionState>,
    reconnects: u32,
    /// Bounds how fast admission-coded closes (0x4145/0x4146/0x4147) can cause new signatures.
    close_gate: AdmissionCloseGate,
    /// Longest ONE loss waits for the signer budget in total, counted from its first budget wait
    /// (`loss_deadline`), however many `next()` calls and redials it spans (a loss is over when the
    /// new session delivers its first object or lasts [`HEALTHY_SESSION`], measured from the end of
    /// `establish()` to the moment the caller sees the loss, admitted or not; signing
    /// happens inside the session task, after `establish()` returned), before it fails with a typed
    /// `SignerBudgetExhausted` (default 90 s, clamped 65 s..=300 s: at least the 60 s signer window
    /// plus 5 s). Non-budget (gated) delays are not counted.
    max_budget_wait: Duration,
    /// A wait that must complete before the next dial; stored here so that dropping a `next()`
    /// future cannot skip it.
    resume_at: Option<tokio::time::Instant>,
    /// When the signer-budget waits of the CURRENT loss must be over: set by the first budget wait
    /// of a loss, never moved by later `next()` calls, cleared when that loss is over (see
    /// `max_budget_wait`) or the subscriber fails. This makes `max_budget_wait` a real per-loss
    /// bound, and keeps an old deadline from failing a later, unrelated loss.
    loss_deadline: Option<tokio::time::Instant>,
    /// The one retry for `NamespaceNotOffered` is used up; an object received clears it.
    namespace_retried: bool,
    /// `Some` while waiting for the signer budget: additive, the main state stays `Reconnecting`.
    throttle: watch::Sender<Option<BudgetThrottle>>,
}

impl<D: PeerDirectory> ReconnectingSubscriber<D> {
    /// Discover `agent`'s endpoint, connect and subscribe to `stream` (already
    /// discovered, e.g. via `RealtimeNode::discover_stream`), retrying per `policy`.
    pub async fn connect(
        node: Arc<RealtimeNode<D>>,
        agent: AgentPubKeyB64,
        stream: Stream,
        policy: RetryPolicy,
    ) -> Result<Self, ReconnectError> {
        Self::connect_with(
            node,
            agent,
            stream,
            vec![],
            policy,
            None,
            None,
            None,
        )
        .await
    }

    /// Like [`connect`](Self::connect), but every attempt - the first and each
    /// reconnect - dials only endpoints whose advertisements are live at `clock()`,
    /// so an expired advertisement is never dialled. Expiry is evaluated locally and
    /// nothing is written back (the Stage 13 semantics).
    pub async fn connect_live(
        node: Arc<RealtimeNode<D>>,
        agent: AgentPubKeyB64,
        stream: Stream,
        policy: RetryPolicy,
        clock: Clock,
    ) -> Result<Self, ReconnectError> {
        Self::connect_with(
            node,
            agent,
            stream,
            vec![],
            policy,
            Some(clock),
            None,
            None,
        )
        .await
    }

    /// [`connect_live`](Self::connect_live) that also runs `admission` before every
    /// attempt, the first and each reconnect. An [`Admission`] refusal ends that
    /// (re)connection at once with `ReconnectError::Exhausted` (no retries, nothing
    /// dialled).
    pub async fn connect_live_admitted(
        node: Arc<RealtimeNode<D>>,
        agent: AgentPubKeyB64,
        stream: Stream,
        policy: RetryPolicy,
        clock: Clock,
        admission: Admission,
    ) -> Result<Self, ReconnectError> {
        Self::connect_with(
            node,
            agent,
            stream,
            vec![],
            policy,
            Some(clock),
            Some(admission),
            None,
        )
        .await
    }

    /// [`connect_live_admitted`](Self::connect_live_admitted) that additionally
    /// presents a Stage 14F admission proof on every (re)connection attempt - see
    /// `AdmissionProof`. `None` behaves exactly as `connect_live_admitted`.
    #[allow(clippy::too_many_arguments)]
    pub async fn connect_live_admitted_with_proof(
        node: Arc<RealtimeNode<D>>,
        agent: AgentPubKeyB64,
        stream: Stream,
        policy: RetryPolicy,
        clock: Clock,
        admission: Admission,
        admission_proof: AdmissionProof,
    ) -> Result<Self, ReconnectError> {
        Self::connect_live_admitted_with_tracks(
            node,
            agent,
            stream,
            vec![],
            policy,
            clock,
            admission,
            admission_proof,
        )
        .await
    }

    /// [`connect_live_admitted_with_proof`](Self::connect_live_admitted_with_proof) that also
    /// subscribes to `added_tracks` of the same namespace, on the same connection, for the first
    /// session and for each new one. [`next`](Self::next) still reads only the stream's own track,
    /// and that track alone decides about reconnecting; the caller reads the others through
    /// [`take_added_tracks`](Self::take_added_tracks).
    #[allow(clippy::too_many_arguments)]
    pub async fn connect_live_admitted_with_tracks(
        node: Arc<RealtimeNode<D>>,
        agent: AgentPubKeyB64,
        stream: Stream,
        added_tracks: Vec<String>,
        policy: RetryPolicy,
        clock: Clock,
        admission: Admission,
        admission_proof: AdmissionProof,
    ) -> Result<Self, ReconnectError> {
        Self::connect_with(
            node,
            agent,
            stream,
            added_tracks,
            policy,
            Some(clock),
            Some(admission),
            admission_proof,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn connect_with(
        node: Arc<RealtimeNode<D>>,
        agent: AgentPubKeyB64,
        stream: Stream,
        added_tracks: Vec<String>,
        policy: RetryPolicy,
        clock: Option<Clock>,
        admission: Option<Admission>,
        admission_proof: AdmissionProof,
    ) -> Result<Self, ReconnectError> {
        let (state, _) = watch::channel(ConnectionState::Reconnecting { attempt: 1 });
        let mut this = Self {
            node,
            clock,
            admission,
            admission_proof,
            agent,
            stream,
            added_tracks,
            policy,
            session: None,
            state,
            reconnects: 0,
            close_gate: AdmissionCloseGate::default(),
            max_budget_wait: Duration::from_secs(90),
            resume_at: None,
            loss_deadline: None,
            namespace_retried: false,
            throttle: watch::channel(None).0,
        };
        match this.establish().await {
            Ok((session, _)) => {
                this.close_gate.session_started(tokio::time::Instant::now());
                this.session = Some(session);
                this.state.send_replace(ConnectionState::Connected);
                Ok(this)
            }
            Err(e) => {
                this.state.send_replace(ConnectionState::Failed);
                Err(e)
            }
        }
    }

    pub fn state(&self) -> ConnectionState {
        *self.state.borrow()
    }

    /// A handle to observe state changes (e.g. `Reconnecting`) while `next` is
    /// being awaited elsewhere.
    pub fn state_watch(&self) -> watch::Receiver<ConnectionState> {
        self.state.subscribe()
    }

    /// The path the current session runs over (`None` when there is no session).
    /// A reconnect re-runs direct-first selection, so after a direct path fails
    /// this may become a relay path - with the same peer, `agent`, throughout.
    pub fn current_path(&self) -> Option<&TransportPath> {
        self.session.as_ref().map(|s| &s.path)
    }

    /// Transport statistics of the CURRENT session's subscription (`None` when
    /// there is no session). Scope: that one QUIC/MoQ session - after a reconnect
    /// they belong to the replacement session and start from zero; the failed
    /// session's are gone with it.
    pub fn current_stats(&self) -> Option<SubscriptionStats> {
        self.session.as_ref().map(|s| s.sub.stats())
    }

    /// The subscriptions to the added tracks of the CURRENT session, in the order they were asked
    /// for. Empty if there is no session or they were already taken, so call it after connecting
    /// and after each [`Event::Reconnected`]. They end with their session and are never reconnected
    /// themselves. A track the publisher does not have fails with `TrackAbsent`. Drop them to stop:
    /// the connection closes only when no subscription of it is left.
    pub fn take_added_tracks(&mut self) -> Vec<MoqSubscription> {
        self.session
            .as_mut()
            .map(|s| std::mem::take(&mut s.added))
            .unwrap_or_default()
    }

    /// Sessions re-established after a transport failure.
    pub fn reconnects(&self) -> u32 {
        self.reconnects
    }

    /// Waiting for the signer budget right now (None otherwise). Additive to [`state`].
    pub fn budget_throttle(&self) -> Option<BudgetThrottle> {
        *self.throttle.borrow()
    }

    /// Bound the total wait for the signer budget (clamped 65 s..=300 s; default 90 s). Longer
    /// waits end in a terminal `Subscription(SignerBudgetExhausted)` error and `Failed` state.
    pub fn with_max_budget_wait(mut self, d: Duration) -> Self {
        self.max_budget_wait = d.clamp(Duration::from_secs(65), Duration::from_secs(300));
        self
    }

    /// Stop for good. Drops the current session; nothing is reconnected.
    ///
    /// Idempotent, and a terminal state is final: if the subscriber already ended
    /// (`Completed`, `Failed`) or was already shut down, its state is left as it
    /// was, so a later shutdown cannot rewrite how the session actually ended.
    pub fn shutdown(&mut self) {
        self.session = None;
        self.resume_at = None;
        self.loss_deadline = None;
        self.throttle.send_replace(None);
        if !matches!(
            self.state(),
            ConnectionState::Completed | ConnectionState::Failed | ConnectionState::ShutDown
        ) {
            self.state.send_replace(ConnectionState::ShutDown);
        }
    }

    /// The next event. On a lost transport this reconnects (per the retry
    /// policy) and returns `Event::Reconnected`. If the returned future is
    /// dropped mid-reconnect, the next call resumes reconnecting.
    pub async fn next(&mut self) -> Result<Event, ReconnectError> {
        loop {
            // Terminal states first: a pending wait must never delay them.
            match self.state() {
                ConnectionState::ShutDown => return Err(ReconnectError::ShutDown),
                ConnectionState::Completed => return Ok(Event::Completed),
                ConnectionState::Failed => return Err(ReconnectError::AlreadyFailed),
                ConnectionState::Connected | ConnectionState::Reconnecting { .. } => {}
            }
            // A wait from a previous (dropped) call still has to run its course.
            if let Some(at) = self.resume_at {
                tokio::time::sleep_until(at).await;
                self.resume_at = None;
                self.throttle.send_replace(None);
            }
            let Some(session) = self.session.as_mut() else {
                return self.reconnect().await;
            };
            match session.sub.recv().await {
                Ok(Some(object)) => {
                    // The new session proved itself (signed, admitted, delivering): the loss is over.
                    self.loss_deadline = None;
                    self.namespace_retried = false;
                    return Ok(Event::Object(object));
                }
                Ok(None) => {
                    self.session = None;
                    self.state.send_replace(ConnectionState::Completed);
                    return Ok(Event::Completed);
                }
                Err(e) if is_transport_lost(&e) => {
                    // See `on_session_lost`: the signer-amplification gate.
                    match self.on_session_lost(&e, tokio::time::Instant::now()) {
                        SessionLoss::Wait(delay)
                            if !self.may_wait_for_budget(delay, tokio::time::Instant::now()) =>
                        {
                            // Visible, typed, terminal: never an invisible long sleep.
                            tracing::warn!(?delay, "signer budget wait exceeds the limit; failing");
                            self.session = None;
                            self.state.send_replace(ConnectionState::Failed);
                            return Err(ReconnectError::Subscription(e));
                        }
                        SessionLoss::Wait(delay) | SessionLoss::Gated(delay) => {
                            self.session = None;
                            self.state
                                .send_replace(ConnectionState::Reconnecting { attempt: 1 });
                            if signer_budget_wait(&e).is_some() {
                                self.throttle.send_replace(Some(BudgetThrottle {
                                    wait: delay,
                                    reason: "signer budget exhausted",
                                }));
                            }
                            self.resume_at = Some(tokio::time::Instant::now() + delay);
                            continue; // the top of the loop waits, then reconnects
                        }
                        SessionLoss::GiveUp => {
                            tracing::warn!("admission closes recur too fast; giving up");
                            self.session = None;
                            self.state.send_replace(ConnectionState::Failed);
                            return Err(ReconnectError::Subscription(e));
                        }
                        SessionLoss::Ungated => {}
                    }
                    tracing::warn!(error = %e, "session lost; establishing a new one");
                    // The failed session is dropped here and never reused.
                    self.session = None;
                    self.state
                        .send_replace(ConnectionState::Reconnecting { attempt: 1 });
                    return self.reconnect().await;
                }
                Err(e) if is_namespace_not_offered(&e) && !self.namespace_retried => {
                    // Discovery may have given us an outdated endpoint: look it up once more.
                    tracing::warn!("the publisher offers another namespace; trying once more");
                    self.namespace_retried = true;
                    self.session = None;
                    self.state
                        .send_replace(ConnectionState::Reconnecting { attempt: 1 });
                    self.resume_at = Some(tokio::time::Instant::now() + NAMESPACE_RETRY_DELAY);
                }
                Err(e) => {
                    self.session = None;
                    self.state.send_replace(ConnectionState::Failed);
                    return Err(ReconnectError::Subscription(e));
                }
            }
        }
    }

    /// May the current loss wait `delay` more for the signer budget? The first call of a loss starts
    /// its `max_budget_wait`; once the answer is no the loss is over (the caller fails).
    fn may_wait_for_budget(&mut self, delay: Duration, now: tokio::time::Instant) -> bool {
        let deadline = *self.loss_deadline.get_or_insert(now + self.max_budget_wait);
        let ok = now + delay <= deadline;
        if !ok {
            self.loss_deadline = None;
        }
        ok
    }

    /// Decide how a lost session is redialled. An admission-coded close (age expired / overload /
    /// policy changed) makes the next attempt SIGN again, and so does ANY session that presented a
    /// proof and ended before it proved healthy, whatever the close code (a hostile publisher can
    /// close with code 0, or just drop the connection, right after the proof): those go through
    /// the exponential-backoff gate. A proof session that lived at least [`HEALTHY_SESSION`]
    /// resets the backoff on EVERY path, including a plain close.
    fn on_session_lost(&mut self, e: &anyhow::Error, now: tokio::time::Instant) -> SessionLoss {
        // The signer was never called, so this session did not recover anything: same loss, same
        // deadline, however late the caller looked.
        if let Some(wait) = signer_budget_wait(e) {
            // The session itself still has room: the refusal was for this path only.
            let path_only = matches!(&self.admission_proof,
                Some((sid, _)) if signer_budget_peek(*sid).is_none());
            return SessionLoss::Wait(if path_only {
                wait.min(PATH_BUDGET_RETRY)
            } else {
                wait
            });
        }
        let proof_session = self.admission_proof.is_some();
        if proof_session && self.close_gate.lived(now) >= HEALTHY_SESSION {
            self.close_gate.reset();
            // The previous loss ended with this session even if it stayed silent (an idle
            // publisher delivers no first object to clear the deadline): this is a new loss.
            self.loss_deadline = None;
        }
        let code = retryable_admission_code(e);
        let short_proof_session = proof_session && self.close_gate.lived(now) < HEALTHY_SESSION;
        if code.is_none() && !short_proof_session {
            return SessionLoss::Ungated;
        }
        match self.close_gate.on_close(code.unwrap_or(0), now) {
            Ok(delay) => SessionLoss::Gated(delay),
            Err(()) => SessionLoss::GiveUp,
        }
    }

    /// L3: do not dial while the session-level signer budget is exhausted (it would dial, take a
    /// pre-admission slot and then be refused at `present_proof`). Bounded by `max_budget_wait` in
    /// total; on overrun this fails with a typed `SignerBudgetExhausted`.
    async fn wait_for_signer_budget(&mut self) -> Result<(), ReconnectError> {
        let Some((sid, _)) = &self.admission_proof else {
            return Ok(());
        };
        let sid = *sid;
        while let Some(w) = signer_budget_peek(sid) {
            if !self.may_wait_for_budget(w, tokio::time::Instant::now()) {
                self.throttle.send_replace(None);
                self.state.send_replace(ConnectionState::Failed);
                return Err(ReconnectError::Subscription(anyhow::Error::new(
                    holochain_moq_realtime::SignerBudgetExhausted::new(w),
                )));
            }
            self.throttle.send_replace(Some(BudgetThrottle {
                wait: w,
                reason: "signer budget exhausted",
            }));
            let at = tokio::time::Instant::now() + w;
            self.resume_at = Some(at);
            tokio::time::sleep_until(at).await;
            self.resume_at = None;
        }
        self.throttle.send_replace(None);
        Ok(())
    }

    async fn reconnect(&mut self) -> Result<Event, ReconnectError> {
        self.wait_for_signer_budget().await?;
        match self.establish().await {
            Ok((session, attempts)) => {
                self.close_gate.session_started(tokio::time::Instant::now());
                self.session = Some(session);
                self.reconnects += 1;
                self.state.send_replace(ConnectionState::Connected);
                Ok(Event::Reconnected { attempts })
            }
            Err(e) => {
                self.loss_deadline = None;
                self.state.send_replace(ConnectionState::Failed);
                Err(e)
            }
        }
    }

    /// Attempt to build a brand-new session, per the retry policy.
    async fn establish(&self) -> Result<(Session, u32), ReconnectError> {
        // Bound total wall-clock reconnect duration so long QUIC handshake timeouts
        // (~10s each on blackholed paths) cannot stretch a 12-attempt policy past
        // the 30s exhaustion boundary. Still allows 5s and 10s interruptions to
        // recover automatically (both fast-fail and blackhole paths).
        const MAX_ESTABLISH_ELAPSED: Duration = Duration::from_secs(22);

        let attempts = self.policy.max_attempts.max(1);
        let establish_started = tokio::time::Instant::now();
        let mut last = None;
        let mut tried = 0u32;
        let mut pin_mismatch_retried = false;
        for attempt in 1..=attempts {
            if attempt > 1 && establish_started.elapsed() >= MAX_ESTABLISH_ELAPSED {
                break;
            }
            self.state
                .send_replace(ConnectionState::Reconnecting { attempt });
            let delay = self.policy.jittered_delay_before(attempt, random_unit());
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            tried = attempt;
            // Stage 15.4: log-only. The steps of one attempt (admission check, endpoint
            // discovery, dial) share `ATTEMPT_LIMIT`; bracketing the attempt lets a log
            // (correlated by the caller's tracing span) say whether one started and how long
            // it ran.
            let started = std::time::Instant::now();
            tracing::debug!(attempt, of = attempts, "session attempt started");
            let outcome = tokio::time::timeout(ATTEMPT_LIMIT, self.try_once())
                .await
                .unwrap_or(Err(NodeError::AttemptTimedOut(ATTEMPT_LIMIT)));
            tracing::debug!(
                attempt,
                elapsed_ms = started.elapsed().as_millis() as u64,
                ok = outcome.is_ok(),
                "session attempt finished"
            );
            match outcome {
                Ok(session) => return Ok((session, attempt)),
                // A refusal will not change by trying again: stop here.
                Err(e @ NodeError::AdmissionRefused(_)) => {
                    tracing::warn!(attempt, error = %e, "session attempt refused");
                    return Err(ReconnectError::Exhausted {
                        attempts: attempt,
                        source: e,
                    });
                }
                Err(e) => match setup_disposition(&e) {
                    Some(SetupDisposition::Terminal) => {
                        tracing::warn!(attempt, error = %e, "terminal session setup failure");
                        return Err(ReconnectError::Exhausted {
                            attempts: attempt,
                            source: e,
                        });
                    }
                    Some(SetupDisposition::RetryPinMismatchOnce) if pin_mismatch_retried => {
                        tracing::warn!(attempt, error = %e, "transport identity mismatch repeated after endpoint re-resolution");
                        return Err(ReconnectError::Exhausted {
                            attempts: attempt,
                            source: e,
                        });
                    }
                    Some(SetupDisposition::RetryPinMismatchOnce) => {
                        // try_once rediscovers the endpoint on every attempt. Give one newly
                        // published transport identity a chance to replace a stale pin, then
                        // fail closed if the mismatch persists.
                        pin_mismatch_retried = true;
                        tracing::warn!(attempt, error = %e, "transport identity mismatch; re-resolving endpoint once");
                        last = Some(e);
                    }
                    Some(SetupDisposition::Retry) | None => {
                        tracing::warn!(attempt, error = %e, "session attempt failed");
                        last = Some(e);
                    }
                },
            }
        }
        Err(ReconnectError::Exhausted {
            attempts: tried.max(1),
            source: last.expect("at least one attempt"),
        })
    }

    /// Discovery, then a fresh QUIC/MoQ connection (direct first, relay if the
    /// direct path cannot be established) and subscription.
    async fn try_once(&self) -> Result<Session, NodeError> {
        if let Some(admission) = &self.admission {
            let started = std::time::Instant::now();
            tracing::debug!("attempt step: admission check started");
            admission().await?;
            tracing::debug!(
                elapsed_ms = started.elapsed().as_millis() as u64,
                "attempt step: admission check passed"
            );
        }
        tracing::debug!("attempt step: endpoint discovery + dial started");
        let connection = match &self.clock {
            Some(clock) => {
                self.node
                    .connect_direct_first_live_with_proof(
                        &self.agent,
                        &self.stream.namespace,
                        clock(),
                        self.admission_proof.clone(),
                    )
                    .await?
            }
            None => {
                self.node
                    .connect_direct_first(&self.agent, &self.stream.namespace)
                    .await?
            }
        };
        let mut node = connection.node;
        let (sub, added) = self
            .node
            .subscribe_to_stream_tracks(&mut node, &self.stream, &self.added_tracks)
            .await?;
        Ok(Session {
            _node: node,
            sub,
            added,
            path: connection.path,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InMemoryPeerDirectory;
    use holochain_moq_protocol::{StreamId, StreamKind, StreamLifecycle};

    fn connection_error(source: anyhow::Error) -> NodeError {
        NodeError::ConnectionFailed {
            agent: "alice".to_string(),
            source,
        }
    }

    #[test]
    fn transient_setup_errors_remain_bounded_retries() {
        for error in [
            SetupError::TransportUnavailable,
            SetupError::AdmissionTimeout,
        ] {
            assert_eq!(
                setup_disposition(&connection_error(anyhow::Error::new(error))),
                Some(SetupDisposition::Retry),
                "{error:?}"
            );
        }
    }

    #[test]
    fn authentication_legacy_peer_and_cancellation_are_terminal() {
        for error in [
            SetupError::AuthRejected,
            SetupError::UnsupportedPeerVersion,
            SetupError::Cancelled,
        ] {
            assert_eq!(
                setup_disposition(&connection_error(anyhow::Error::new(error))),
                Some(SetupDisposition::Terminal),
                "{error:?}"
            );
        }
    }

    /// The same decision `node::is_terminal_direct_error` makes before a relay fallback: a typed
    /// refusal is final here too, whichever phase reported it.
    #[test]
    fn a_definitive_admission_refusal_is_terminal() {
        let refused = || {
            anyhow::Error::new(holochain_moq_realtime::AdmissionRefused {
                reason: holochain_moq_realtime::RefusalReason::Revoked,
            })
            .context("outer context")
        };
        for error in [
            connection_error(refused()),
            NodeError::SubscriptionFailed {
                stream_id: StreamId(uuid_like()),
                source: refused(),
            },
        ] {
            assert_eq!(
                setup_disposition(&error),
                Some(SetupDisposition::Terminal),
                "{error:?}"
            );
        }
    }

    #[test]
    fn pin_mismatch_is_retried_only_after_endpoint_reresolution() {
        assert_eq!(
            setup_disposition(&connection_error(anyhow::Error::new(
                SetupError::PinMismatch
            ))),
            Some(SetupDisposition::RetryPinMismatchOnce)
        );
    }

    #[test]
    fn retry_classification_uses_typed_causes_not_error_text() {
        let untyped = connection_error(anyhow::anyhow!("unsupported peer version"));
        assert_eq!(setup_error(&untyped), None);
        assert_eq!(setup_disposition(&untyped), None);
    }

    fn policy(max_attempts: u32) -> RetryPolicy {
        RetryPolicy {
            max_attempts,
            initial_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
        }
    }

    fn stream() -> Stream {
        Stream {
            stream_id: StreamId(uuid_like()),
            owner: "alice".to_string(),
            kind: StreamKind::Data,
            namespace: "alice".to_string(),
            track: "t".to_string(),
            title: None,
            codec: None,
            lifecycle: StreamLifecycle::Active,
            created_at: 0,
            expires_at: None,
        }
    }

    fn uuid_like() -> uuid::Uuid {
        uuid::Uuid::nil()
    }

    #[test]
    fn the_delay_grows_from_the_second_attempt_and_is_capped() {
        let p = RetryPolicy {
            max_attempts: 6,
            initial_delay: Duration::from_millis(100),
            max_delay: Duration::from_millis(350),
        };
        let d: Vec<u128> = (1..=6).map(|a| p.delay_before(a).as_millis()).collect();
        assert_eq!(d, [0, 100, 200, 350, 350, 350]);
        assert_eq!(p.delay_before(u32::MAX), Duration::from_millis(350));
    }

    /// A `ReconnectingSubscriber` configured with a proof identity whose signer counts its calls.
    /// It has no live session (nothing is dialled): the tests below drive the very method `next()`
    /// calls when a session is lost, and "redial" by calling the counted signer themselves. This is
    /// the closest honest alternative to a real-QUIC run through `next()`, which would need an
    /// ed25519 key (a dev-dependency this crate does not have) to make `present_proof` accept a
    /// signature.
    fn subscriber_with_counting_signer() -> (
        ReconnectingSubscriber<InMemoryPeerDirectory>,
        Arc<std::sync::atomic::AtomicUsize>,
    ) {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c = calls.clone();
        let signer: holochain_moq_realtime::AdmissionSigner = Arc::new(move |_, _| {
            c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async { Err(anyhow::anyhow!("test signer")) })
        });
        let identity = holochain_moq_realtime::AdmissionIdentity::new("bob".into(), signer);
        let (state, _) = watch::channel(ConnectionState::Connected);
        let sub = ReconnectingSubscriber {
            node: Arc::new(RealtimeNode::new(InMemoryPeerDirectory::new("alice"))),
            clock: None,
            admission: None,
            admission_proof: Some((holochain_moq_protocol::SessionId(uuid_like()), identity)),
            agent: "alice".to_string(),
            stream: stream(),
            added_tracks: vec![],
            policy: policy(3),
            session: None,
            state,
            reconnects: 0,
            close_gate: AdmissionCloseGate::default(),
            max_budget_wait: Duration::from_secs(90),
            resume_at: None,
            loss_deadline: None,
            namespace_retried: false,
            throttle: watch::channel(None).0,
        };
        (sub, calls)
    }

    async fn redial_signs(sub: &ReconnectingSubscriber<InMemoryPeerDirectory>) {
        let (sid, id) = sub.admission_proof.clone().unwrap();
        let _ = (id.signer)(sid, [0; 32]).await;
    }

    /// M-3 through the reconnect wiring: a publisher that closes EVERY session with code 0 right
    /// after the proof causes at most about 7 signer calls in 60 s of paused time.
    #[tokio::test(start_paused = true)]
    async fn a_publisher_dropping_every_session_after_the_proof_cannot_make_the_viewer_sign_at_full_speed(
    ) {
        use tokio::time::{advance, Instant};
        let (mut sub, calls) = subscriber_with_counting_signer();
        let lost = anyhow::Error::new(holochain_moq_realtime::TransportLost("closed".into()));
        let t0 = Instant::now();
        redial_signs(&sub).await; // the first session signs
        sub.close_gate.session_started(Instant::now());
        while Instant::now() - t0 < Duration::from_secs(60) {
            advance(Duration::from_millis(50)).await;
            match sub.on_session_lost(&lost, Instant::now()) {
                SessionLoss::Gated(d) => advance(d).await,
                other => panic!("a short proof session must be gated: {other:?}"),
            }
            if Instant::now() - t0 < Duration::from_secs(60) {
                redial_signs(&sub).await;
                sub.close_gate.session_started(Instant::now());
            }
        }
        let n = calls.load(std::sync::atomic::Ordering::SeqCst);
        assert!((5..=7).contains(&n), "{n} signer calls in 60 s");
    }

    /// L-b: a publisher that holds each session for exactly the healthy threshold (10 s) and then
    /// closes with code 0 resets the backoff every time: about 5-6 signatures per minute FOR THIS
    /// ONE STRATEGY (see the gate's docs for the mixed and `establish` figures), and a healthy
    /// plain close is not gated at all.
    #[tokio::test(start_paused = true)]
    async fn a_hostile_publisher_holding_ten_seconds_gets_five_or_six_signatures_a_minute() {
        use tokio::time::{advance, Instant};
        let (mut sub, calls) = subscriber_with_counting_signer();
        let lost = anyhow::Error::new(holochain_moq_realtime::TransportLost("closed".into()));
        let t0 = Instant::now();
        redial_signs(&sub).await;
        sub.close_gate.session_started(Instant::now());
        while Instant::now() - t0 < Duration::from_secs(60) {
            advance(HEALTHY_SESSION).await;
            // A healthy proof session that ends with a plain code-0 close: ordinary reconnect.
            assert_eq!(
                sub.on_session_lost(&lost, Instant::now()),
                SessionLoss::Ungated
            );
            advance(Duration::from_secs(1)).await; // models a 1 s retry-policy delay (it can be zero)
            if Instant::now() - t0 < Duration::from_secs(60) {
                redial_signs(&sub).await;
                sub.close_gate.session_started(Instant::now());
            }
        }
        let n = calls.load(std::sync::atomic::Ordering::SeqCst);
        assert!((5..=6).contains(&n), "{n} signer calls in 60 s");
        // The backoff really was reset on that (non-gated) path: after two SHORT sessions deepen
        // it, one healthy plain close brings the next short session back to the first delay.
        for _ in 0..2 {
            sub.close_gate.session_started(Instant::now());
            advance(Duration::from_millis(50)).await;
            assert!(matches!(
                sub.on_session_lost(&lost, Instant::now()),
                SessionLoss::Gated(_)
            ));
        }
        sub.close_gate.session_started(Instant::now());
        advance(HEALTHY_SESSION).await;
        assert_eq!(
            sub.on_session_lost(&lost, Instant::now()),
            SessionLoss::Ungated
        );
        sub.close_gate.session_started(Instant::now());
        advance(Duration::from_millis(50)).await;
        match sub.on_session_lost(&lost, Instant::now()) {
            SessionLoss::Gated(d) => assert!(d <= ADMISSION_CLOSE_MIN_DELAY, "{d:?}"),
            other => panic!("{other:?}"),
        }
    }

    /// Signer budget exhausted: the reconnect layer WAITS the typed delay, the signer is not
    /// called, and nothing is counted against the admission-close gate, however often it happens.
    #[tokio::test(start_paused = true)]
    async fn an_exhausted_signer_budget_waits_and_is_not_a_failed_admission() {
        use tokio::time::{advance, Instant};
        let (mut sub, calls) = subscriber_with_counting_signer();
        let exhausted = anyhow::Error::new(holochain_moq_realtime::SignerBudgetExhausted::new(
            Duration::from_secs(7),
        ));
        for _ in 0..50 {
            sub.close_gate.session_started(Instant::now());
            assert_eq!(
                sub.on_session_lost(&exhausted, Instant::now()),
                SessionLoss::Wait(Duration::from_secs(7))
            );
            advance(Duration::from_millis(10)).await;
        }
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "no signer call"
        );
        // The gate is untouched: the next real short close is the FIRST gated one (about 1 s).
        sub.close_gate.session_started(Instant::now());
        advance(Duration::from_millis(50)).await;
        let lost = anyhow::Error::new(holochain_moq_realtime::TransportLost("closed".into()));
        match sub.on_session_lost(&lost, Instant::now()) {
            SessionLoss::Gated(d) => assert!(d <= ADMISSION_CLOSE_MIN_DELAY, "{d:?}"),
            other => panic!("{other:?}"),
        }
    }

    /// L2: a wait stored in `resume_at` survives a dropped `next()` future: the next call still
    /// waits out the REST of it before dialling (nothing is dialled early), and the throttle
    /// information is cleared once the wait is over.
    #[tokio::test(start_paused = true)]
    async fn a_dropped_next_cannot_skip_a_pending_wait() {
        use tokio::time::{timeout, Instant};
        let (mut sub, _calls) = subscriber_with_counting_signer();
        sub.session = None;
        let t0 = Instant::now();
        sub.resume_at = Some(t0 + Duration::from_secs(10));
        sub.throttle.send_replace(Some(BudgetThrottle {
            wait: Duration::from_secs(10),
            reason: "signer budget exhausted",
        }));
        assert!(
            timeout(Duration::from_secs(4), sub.next()).await.is_err(),
            "still waiting"
        );
        assert!(
            sub.resume_at.is_some(),
            "the deadline survived the dropped future"
        );
        assert!(sub.budget_throttle().is_some());
        assert!(
            timeout(Duration::from_secs(5), sub.next()).await.is_err(),
            "9 s: still waiting"
        );
        // The rest of the wait runs out; only then is a dial attempted (it fails: no peers).
        let r = timeout(Duration::from_secs(5), sub.next())
            .await
            .expect("dials after the wait");
        assert!(r.is_err());
        assert!(Instant::now() - t0 >= Duration::from_secs(10));
        assert!(sub.budget_throttle().is_none());
    }

    /// L1: terminal states win over a pending wait, and `shutdown()` clears it.
    #[tokio::test(start_paused = true)]
    async fn shutdown_clears_a_pending_wait_and_next_returns_at_once() {
        use tokio::time::{timeout, Instant};
        let (mut sub, _c) = subscriber_with_counting_signer();
        sub.session = None;
        sub.resume_at = Some(Instant::now() + Duration::from_secs(60));
        sub.loss_deadline = Some(Instant::now() + Duration::from_secs(60));
        sub.shutdown();
        assert!(sub.resume_at.is_none() && sub.loss_deadline.is_none());
        assert!(sub.budget_throttle().is_none());
        let r = timeout(Duration::from_millis(1), sub.next())
            .await
            .expect("returns at once");
        assert!(matches!(r, Err(ReconnectError::ShutDown)));
        // Even a wait set AFTER the shutdown cannot delay the terminal answer.
        sub.resume_at = Some(Instant::now() + Duration::from_secs(60));
        let r = timeout(Duration::from_millis(1), sub.next())
            .await
            .expect("terminal first");
        assert!(matches!(r, Err(ReconnectError::ShutDown)));
    }

    /// F3: the per-loss deadline is NOT reset by a dropped `next()` future.
    #[tokio::test(start_paused = true)]
    async fn the_loss_deadline_persists_across_a_dropped_next() {
        use tokio::time::{timeout, Instant};
        let (mut sub, _c) = subscriber_with_counting_signer();
        sub.session = None;
        let deadline = Instant::now() + Duration::from_secs(80);
        sub.loss_deadline = Some(deadline);
        sub.resume_at = Some(Instant::now() + Duration::from_secs(30));
        assert!(timeout(Duration::from_secs(5), sub.next()).await.is_err());
        assert!(timeout(Duration::from_secs(5), sub.next()).await.is_err());
        assert_eq!(
            sub.loss_deadline,
            Some(deadline),
            "dropped futures never move it"
        );
    }

    /// M3: a deadline left behind by a loss that a silent session already ended must not fail a
    /// later, unrelated loss.
    #[tokio::test(start_paused = true)]
    async fn a_stale_loss_deadline_does_not_fail_a_later_unrelated_loss() {
        use tokio::time::{advance, Instant};
        let (mut sub, _c) = subscriber_with_counting_signer();
        let lost = anyhow::Error::new(holochain_moq_realtime::TransportLost("closed".into()));
        let wait = Duration::from_secs(40);
        // Loss 1 waits for the budget, then a session is established that never sends an object.
        assert!(sub.may_wait_for_budget(wait, Instant::now()));
        advance(wait).await;
        sub.close_gate.session_started(Instant::now());
        advance(Duration::from_secs(3600)).await;
        // Loss 2, an hour later, may wait just as long as the first could.
        assert_eq!(
            sub.on_session_lost(&lost, Instant::now()),
            SessionLoss::Ungated
        );
        assert!(
            sub.may_wait_for_budget(wait, Instant::now()),
            "the deadline of the first loss must be gone"
        );
    }

    /// The other side of M3: neither short sessions nor budget refusals (however late they are
    /// noticed) restart the deadline, so one loss still waits at most `max_budget_wait` in total.
    #[tokio::test(start_paused = true)]
    async fn one_loss_keeps_one_deadline_across_short_sessions_and_budget_refusals() {
        use tokio::time::{advance, Instant};
        let (mut sub, _c) = subscriber_with_counting_signer();
        let lost = anyhow::Error::new(holochain_moq_realtime::TransportLost("closed".into()));
        let exhausted = anyhow::Error::new(holochain_moq_realtime::SignerBudgetExhausted::new(
            Duration::from_secs(20),
        ));
        assert!(sub.may_wait_for_budget(Duration::from_secs(20), Instant::now()));
        let deadline = sub.loss_deadline;
        sub.close_gate.session_started(Instant::now());
        advance(Duration::from_secs(1)).await;
        assert!(matches!(
            sub.on_session_lost(&lost, Instant::now()),
            SessionLoss::Gated(_)
        ));
        sub.close_gate.session_started(Instant::now());
        advance(Duration::from_secs(75)).await; // the caller looked long after the refusal
        assert!(matches!(
            sub.on_session_lost(&exhausted, Instant::now()),
            SessionLoss::Wait(_)
        ));
        assert_eq!(sub.loss_deadline, deadline);
        assert!(!sub.may_wait_for_budget(Duration::from_secs(20), Instant::now()));
    }

    /// The wall-clock bound of one (re)connection, on a controlled clock: a policy that would
    /// retry for minutes stops at the 22 s mark.
    #[tokio::test(start_paused = true)]
    async fn establishing_stops_at_the_elapsed_bound_whatever_the_attempt_count() {
        let node = Arc::new(RealtimeNode::new(InMemoryPeerDirectory::new("bob")));
        let slow = RetryPolicy {
            max_attempts: 100,
            initial_delay: Duration::from_secs(4),
            max_delay: Duration::from_secs(4),
        };
        let t0 = tokio::time::Instant::now();
        let err = ReconnectingSubscriber::connect(node, "alice".into(), stream(), slow)
            .await
            .err()
            .unwrap();
        assert!(
            matches!(
                err,
                ReconnectError::Exhausted {
                    attempts: 7..=9,
                    ..
                }
            ),
            "{err:?}"
        );
        assert!(t0.elapsed() < Duration::from_secs(26), "{:?}", t0.elapsed());
    }

    /// A conductor call that never answers (here the admission check; discovery shares the limit)
    /// ends the attempt instead of hanging the watch.
    #[tokio::test(start_paused = true)]
    async fn an_attempt_whose_conductor_never_answers_is_bounded() {
        let node = Arc::new(RealtimeNode::new(InMemoryPeerDirectory::new("bob")));
        let hang: Admission = Arc::new(|| Box::pin(std::future::pending()));
        let t0 = tokio::time::Instant::now();
        let err = ReconnectingSubscriber::connect_live_admitted(
            node,
            "alice".into(),
            stream(),
            policy(3),
            Arc::new(|| 0),
            hang,
        )
        .await
        .err()
        .unwrap();
        assert!(
            matches!(
                err,
                ReconnectError::Exhausted {
                    source: NodeError::AttemptTimedOut(_),
                    ..
                }
            ),
            "{err:?}"
        );
        assert!(
            t0.elapsed() < ATTEMPT_LIMIT + Duration::from_secs(5),
            "{:?}",
            t0.elapsed()
        );
    }

    /// The hourly window of one path does not fail the stream at the first refusal while the session
    /// still has budget: another path is tried, within `max_budget_wait` in total.
    #[tokio::test(start_paused = true)]
    async fn a_path_only_budget_refusal_is_retried_soon() {
        let (mut sub, _c) = subscriber_with_counting_signer();
        let e = anyhow::Error::new(holochain_moq_realtime::SignerBudgetExhausted::new(
            Duration::from_secs(3000),
        ));
        let SessionLoss::Wait(w) = sub.on_session_lost(&e, tokio::time::Instant::now()) else {
            panic!("a budget refusal waits");
        };
        assert_eq!(w, PATH_BUDGET_RETRY);
        assert!(sub.may_wait_for_budget(w, tokio::time::Instant::now()));
    }

    #[test]
    fn the_budget_wait_limit_is_bounded() {
        let (sub, _c) = subscriber_with_counting_signer();
        assert_eq!(
            sub.with_max_budget_wait(Duration::from_secs(100_000))
                .max_budget_wait,
            Duration::from_secs(300)
        );
        let (sub, _c) = subscriber_with_counting_signer();
        assert_eq!(
            sub.with_max_budget_wait(Duration::ZERO).max_budget_wait,
            Duration::from_secs(65)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn overload_closes_back_off_exponentially_without_ever_becoming_terminal() {
        use tokio::time::{advance, Instant};
        let mut g = AdmissionCloseGate::default();
        // 10 s of continuous 0x4146 closes: each new session is closed at once.
        let t0 = Instant::now();
        let mut calls = 0u32;
        let mut delays = Vec::new();
        while Instant::now() - t0 < Duration::from_secs(10) {
            g.session_started(Instant::now());
            advance(Duration::from_millis(100)).await; // the session lived 100 ms
            let d = g.on_close(0x4146, Instant::now()).expect("never terminal");
            delays.push(d);
            calls += 1;
            advance(d).await; // the reconnect (and its signature) happens after the delay
        }
        // 1, 2, 4, 8 s (each 75-100%): at most 5 signer-triggering reconnects in ~10 s.
        assert!(calls <= 5, "{calls} reconnects in 10 s: {delays:?}");
        assert!(
            delays.windows(2).all(|w| w[1] >= w[0].mul_f64(1.0)),
            "{delays:?}"
        );
        // Over a whole minute of continuous failure: bounded signer rate, and still never terminal.
        let t1 = Instant::now();
        let mut in_minute = 0;
        while Instant::now() - t1 < Duration::from_secs(60) {
            g.session_started(Instant::now());
            advance(Duration::from_millis(100)).await;
            let d = g.on_close(0x4147, Instant::now()).expect("never terminal");
            assert!(d <= ADMISSION_CLOSE_MAX_DELAY);
            in_minute += 1;
            advance(d).await;
        }
        assert!(
            in_minute <= 4,
            "{in_minute} reconnects in the next 60 s (backoff already deep)"
        );
        // Recovery: a healthy session resets the sequence to the first delay.
        g.session_started(Instant::now());
        advance(Duration::from_secs(30)).await;
        let d = g.on_close(0x4146, Instant::now()).unwrap();
        assert!(d <= ADMISSION_CLOSE_MIN_DELAY, "{d:?}");
    }

    /// M-3: a publisher that closes EVERY session with code 0 right after the proof (or just drops
    /// the connection) must not make the viewer redial and sign at full speed: the same
    /// exponential backoff applies whatever the close code. Counted signer calls: one per session.
    #[tokio::test(start_paused = true)]
    async fn any_short_proof_session_backs_off_whatever_the_close_code() {
        use tokio::time::{advance, Instant};
        let mut g = AdmissionCloseGate::default();
        let t0 = Instant::now();
        let mut signer_calls = 1u32; // the first session signed
        g.session_started(Instant::now());
        while Instant::now() - t0 < Duration::from_secs(60) {
            advance(Duration::from_millis(50)).await; // the proof went out, the publisher closed
            assert!(g.lived(Instant::now()) < HEALTHY_SESSION);
            let d = g
                .on_close(0, Instant::now())
                .expect("code 0 is never terminal");
            advance(d).await;
            if Instant::now() - t0 < Duration::from_secs(60) {
                signer_calls += 1; // the reconnect signs again
                g.session_started(Instant::now());
            }
        }
        assert!(signer_calls <= 7, "{signer_calls} signer calls in 60 s");
        assert!(signer_calls >= 5, "and the loop really ran: {signer_calls}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_normal_fifteen_minute_expiry_is_not_terminal_but_a_quick_recurrence_is() {
        use tokio::time::{advance, Instant};
        let mut g = AdmissionCloseGate::default();
        for _ in 0..3 {
            g.session_started(Instant::now());
            advance(Duration::from_secs(15 * 60)).await;
            let d = g
                .on_close(ADMISSION_EXPIRED_CODE, Instant::now())
                .expect("normal expiry");
            assert!(d <= ADMISSION_CLOSE_MIN_DELAY);
            advance(d).await;
        }
        // The replacement session is expired again within seconds: terminal.
        g.session_started(Instant::now());
        advance(Duration::from_secs(2)).await;
        assert!(g.on_close(ADMISSION_EXPIRED_CODE, Instant::now()).is_err());
    }

    #[test]
    fn jitter_stays_within_75_to_100_percent_and_never_delays_the_first_attempt() {
        let p = RetryPolicy {
            max_attempts: 6,
            initial_delay: Duration::from_millis(100),
            max_delay: Duration::from_millis(350),
        };
        assert_eq!(p.jittered_delay_before(1, 0.5), Duration::ZERO);
        for attempt in 2..=6 {
            let base = p.delay_before(attempt);
            for unit in [0.0, 0.25, 0.5, 0.999, f64::NAN, 7.0, -1.0] {
                let d = p.jittered_delay_before(attempt, unit);
                assert!(
                    d <= base && d >= base.mul_f64(0.75),
                    "{attempt} {unit} {d:?}"
                );
            }
            assert_ne!(
                p.jittered_delay_before(attempt, 0.0),
                p.jittered_delay_before(attempt, 0.9)
            );
        }
        let u = random_unit();
        assert!((0.0..1.0).contains(&u));
    }

    #[tokio::test]
    async fn establishing_is_bounded_and_ends_in_a_terminal_error() {
        // Nobody is in the directory: every attempt fails at discovery, with no
        // network involved.
        let node = Arc::new(RealtimeNode::new(InMemoryPeerDirectory::new("bob")));
        let err = ReconnectingSubscriber::connect(node, "alice".into(), stream(), policy(3))
            .await
            .err()
            .expect("must fail");
        match err {
            ReconnectError::Exhausted { attempts, source } => {
                assert_eq!(attempts, 3);
                assert!(matches!(source, NodeError::PeerNotFound(_)));
            }
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn zero_attempts_still_means_one() {
        let node = Arc::new(RealtimeNode::new(InMemoryPeerDirectory::new("bob")));
        let err = ReconnectingSubscriber::connect(node, "alice".into(), stream(), policy(0))
            .await
            .err()
            .unwrap();
        assert!(matches!(err, ReconnectError::Exhausted { attempts: 1, .. }));
    }
}
