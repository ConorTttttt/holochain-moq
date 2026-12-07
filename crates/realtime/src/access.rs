//! The publisher's access registry (spec R8): one [`AccessControl`] per publication, shared with
//! whoever changes the allow-list (`Sharer::set_allowed` -> [`AccessControl::set_policy`]).
//!
//! It replaces the old pull closure that was read once per connection and could therefore never
//! revoke a connected viewer. State is a `std::sync::Mutex<RegistryState>` that is **never held
//! across an `.await`** (all methods are synchronous), cryptographic verification happens outside
//! it, and `set_policy` closes failing sessions only after releasing it.
//!
//! Guarantee: for any concurrent `register`/`set_policy`, either the registration observed the new
//! policy (and was refused or kept accordingly) or `set_policy` observed the registered entry
//! (and closed it if it fails the new policy). No session stays admitted from a stale snapshot.
//!
//! | From -> To | effect on connected sessions | close code |
//! |---|---|---|
//! | Public -> Private | close every public viewer | `0x4147` `hm-admission/policy-changed` (retryable) |
//! | Private -> Private, agent removed | close removed agents | `0x4144` `hm-admission/revoked` (terminal) |
//! | Private -> Public | admitted sessions kept | none |
//! | same set | no-op (epoch still increments) | none |

use crate::admission::{Refusal, RefusalReason};
use crate::quic_transport::SessionCloser;
use holochain_moq_protocol::{agent_verifying_key, AgentPubKeyB64, SessionId};
use std::collections::{BTreeSet, HashMap};
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::Instant;

/// DEF: most concurrently admitted sessions one agent (canonical key) may hold. A viewer needs
/// one; a few allow for reconnect overlap and several devices. Beyond it a connection is refused
/// retryably (`0x4146 hm-admission/overload`), so one allowed or compromised agent cannot take the
/// publication's whole admitted pool.
pub const MAX_SESSIONS_PER_AGENT: usize = 8;

/// DEF: default maximum ADMISSION AGE of a private connection (see `admission` module docs: not a
/// session lease and not a deadline). 15 minutes: long enough that one signer call per viewer per
/// quarter hour is negligible, short enough to bound a grant a live `set_policy` missed.
pub const DEFAULT_MAX_ADMISSION_AGE: Duration = Duration::from_secs(15 * 60);
/// Hard upper bound: there is no "unlimited" admission age.
pub const MAX_ADMISSION_AGE: Duration = Duration::from_secs(24 * 60 * 60);
/// Hard lower bound (anything shorter would only churn connections).
pub const MIN_ADMISSION_AGE: Duration = Duration::from_millis(200);

/// A session older than this fraction of the admission age is in its RENEWAL PHASE: a replacement
/// for it may be admitted beyond the per-agent cap (see `register_admitted`). Viewers renew at
/// 0.65..0.75 of the age by default (`RenewalPolicy` never starts before 0.4).
pub const RENEWAL_PHASE: f64 = 0.35;

/// Who may be served. `Private` holds the allow-list; the publisher's own agent is always allowed
/// in addition (it is not part of the set).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccessPolicy {
    Public,
    Private(BTreeSet<AgentPubKeyB64>),
}

impl AccessPolicy {
    /// Convenience: a private policy from any collection of agents.
    pub fn private(allowed: impl IntoIterator<Item = AgentPubKeyB64>) -> Self {
        AccessPolicy::Private(allowed.into_iter().collect())
    }

    pub fn is_public(&self) -> bool {
        matches!(self, AccessPolicy::Public)
    }
}

/// How a registered session is closed. [`SessionCloser`] in production; a recording stand-in in
/// unit tests.
pub trait Closer: Send + Sync + 'static {
    fn close(&self, code: u32, reason: &'static str);
}

impl Closer for SessionCloser {
    fn close(&self, code: u32, reason: &'static str) {
        SessionCloser::close(self, code, reason)
    }
}

/// What a registered session is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionKind {
    /// Served without a proof because the policy was `Public` when it registered.
    PublicViewer,
    /// Proven agent.
    Admitted(AgentPubKeyB64),
}

/// Canonical identity for comparisons: the raw 32-byte key, so two text encodings of one agent
/// (e.g. different 4-byte location suffixes) are the same agent. Text that does not parse as an
/// agent key can only ever match itself (never another agent).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Raw([u8; 32]),
    Opaque(String),
}

fn canon(agent: &AgentPubKeyB64) -> Key {
    match agent_verifying_key(agent) {
        Ok(k) => Key::Raw(*k.as_bytes()),
        Err(_) => Key::Opaque(agent.clone()),
    }
}

fn resolve(policy: &AccessPolicy) -> Option<BTreeSet<Key>> {
    match policy {
        AccessPolicy::Public => None,
        AccessPolicy::Private(set) => Some(set.iter().map(canon).collect()),
    }
}

struct Entry {
    kind: SessionKind,
    key: Key,
    /// Normalised exactly like the transport's limiter (v4-mapped addresses are v4, IPv6 is
    /// compared by /64), so a renewal from the same limiter source counts as a renewal.
    source: Option<crate::quic_transport::SourceKey>,
    /// `Some((token, cancel))` once the server has scheduled this session to be closed `0x4145`
    /// because its replacement was admitted (see `arm_predecessor`). Such a session is no longer a
    /// valid predecessor.
    close_armed: Option<(u64, Arc<tokio::sync::Notify>)>,
    /// Set once a replacement has taken this session as its predecessor (each predecessor is
    /// consumed by exactly one replacement).
    consumed_by: Option<u64>,
    epoch: u64,
    admitted_at: Instant,
    /// When this session reaches its maximum admission age, fixed at registration (a later change
    /// of `max_admission_age` cannot shorten or lengthen a grace computed from it).
    age_deadline: Instant,
    /// When the server will close this session because its replacement was admitted. Set at the
    /// FIRST arming and never moved afterwards, even if that replacement goes away and another
    /// takes over.
    close_deadline: Option<Instant>,
    /// The publication (track) this session belongs to. A predecessor must be in the SAME scope:
    /// the audio and video connections of one watch share one registry but never replace each
    /// other.
    scope: u64,
    closer: Arc<dyn Closer>,
}

struct RegistryState {
    epoch: u64,
    policy: AccessPolicy,
    /// `policy` with agents canonicalised (`None` = public).
    resolved: Option<BTreeSet<Key>>,
    sessions: HashMap<u64, Entry>,
}

struct Inner {
    session_id: SessionId,
    self_agent: AgentPubKeyB64,
    self_key: Key,
    max_per_agent: usize,
    max_admission_age_ms: AtomicU64,
    refusals: AtomicU64,
    overlap_admissions: AtomicU64,
    peak_admitted: AtomicU64,
    next_token: AtomicU64,
    state: Mutex<RegistryState>,
}

/// Shared, cheaply cloneable access registry (one per access policy; several publications, e.g.
/// audio and video of one session, may share ONE so a single `set_policy` revokes them all).
///
/// Registration is crate-internal: only the publisher's own session task, after verifying a proof
/// (or deciding a session is public), can create registry entries. External code cannot:
///
/// ```compile_fail
/// use holochain_moq_realtime::{AccessControl, AccessPolicy};
/// let ac = AccessControl::new(
///     holochain_moq_protocol::SessionId(uuid::Uuid::nil()),
///     "agent".to_string(),
///     AccessPolicy::Public,
/// );
/// struct C;
/// impl holochain_moq_realtime::Closer for C { fn close(&self, _: u32, _: &'static str) {} }
/// let _ = ac.register_admitted(1, "agent".to_string(), std::sync::Arc::new(C), None, 0);
/// ```
#[derive(Clone)]
pub struct AccessControl(Arc<Inner>);

impl AccessControl {
    /// A registry for `session_id` published by `self_agent` (always allowed).
    pub fn new(session_id: SessionId, self_agent: AgentPubKeyB64, policy: AccessPolicy) -> Self {
        Self::with_max_sessions_per_agent(session_id, self_agent, policy, MAX_SESSIONS_PER_AGENT)
    }

    /// [`Self::new`] with an explicit per-agent cap on concurrently admitted sessions.
    pub fn with_max_sessions_per_agent(
        session_id: SessionId,
        self_agent: AgentPubKeyB64,
        policy: AccessPolicy,
        max_per_agent: usize,
    ) -> Self {
        Self(Arc::new(Inner {
            session_id,
            self_key: canon(&self_agent),
            max_per_agent,
            max_admission_age_ms: AtomicU64::new(DEFAULT_MAX_ADMISSION_AGE.as_millis() as u64),
            refusals: AtomicU64::new(0),
            overlap_admissions: AtomicU64::new(0),
            peak_admitted: AtomicU64::new(0),
            next_token: AtomicU64::new(0),
            self_agent,
            state: Mutex::new(RegistryState {
                epoch: 0,
                resolved: resolve(&policy),
                policy,
                sessions: HashMap::new(),
            }),
        }))
    }

    /// Builder form of [`Self::set_max_admission_age`].
    pub fn with_max_admission_age(self, age: Duration) -> Self {
        self.set_max_admission_age(age);
        self
    }

    /// Set the maximum admission age; it applies to sessions registered AFTERWARDS. Zero selects
    /// [`DEFAULT_MAX_ADMISSION_AGE`]; values are clamped into
    /// [`MIN_ADMISSION_AGE`]..=[`MAX_ADMISSION_AGE`]. There is no way to disable it. (The 200 ms
    /// floor exists so tests can exercise expiry; production values are minutes.)
    pub fn set_max_admission_age(&self, age: Duration) {
        let age = if age.is_zero() {
            DEFAULT_MAX_ADMISSION_AGE
        } else {
            age.clamp(MIN_ADMISSION_AGE, MAX_ADMISSION_AGE)
        };
        self.0
            .max_admission_age_ms
            .store(age.as_millis() as u64, Ordering::SeqCst);
    }

    /// The enforced maximum admission age of private connections (always finite).
    pub fn max_admission_age(&self) -> Duration {
        Duration::from_millis(self.0.max_admission_age_ms.load(Ordering::SeqCst))
    }

    /// High-water mark of simultaneously REGISTERED admitted sessions, taken under the registry
    /// lock at every registration (unlike a sampler it cannot miss a short overlap). It counts a
    /// registration the transport pool refused an instant later, so it is an upper bound on what
    /// was actually admitted, not an exact admitted count.
    pub fn peak_admitted(&self) -> u64 {
        self.0.peak_admitted.load(Ordering::SeqCst)
    }

    /// Registrations admitted ABOVE the per-agent cap through the bounded renewal overlap.
    pub fn overlap_admissions(&self) -> u64 {
        self.0.overlap_admissions.load(Ordering::SeqCst)
    }

    /// Registrations refused so far (not allowed, per-agent cap, duplicate): diagnostics/tests.
    pub fn registration_refusals(&self) -> u64 {
        self.0.refusals.load(Ordering::SeqCst)
    }

    /// The application session id every proof is bound to.
    pub fn session_id(&self) -> SessionId {
        self.0.session_id
    }

    pub fn self_agent(&self) -> &AgentPubKeyB64 {
        &self.0.self_agent
    }

    /// A snapshot of the current policy.
    pub fn policy(&self) -> AccessPolicy {
        self.0.state.lock().unwrap().policy.clone()
    }

    /// Is the CURRENT policy public? (No allow-list clone.)
    pub fn is_public(&self) -> bool {
        self.0.state.lock().unwrap().policy.is_public()
    }

    /// The current epoch (incremented by every [`Self::set_policy`], even a no-op).
    pub fn epoch(&self) -> u64 {
        self.0.state.lock().unwrap().epoch
    }

    /// Number of registered (public or admitted) sessions.
    pub fn registered_count(&self) -> usize {
        self.0.state.lock().unwrap().sessions.len()
    }

    /// The epochs the registered sessions were registered under (diagnostics and tests).
    pub fn registered_epochs(&self) -> Vec<u64> {
        let mut v: Vec<u64> = self
            .0
            .state
            .lock()
            .unwrap()
            .sessions
            .values()
            .map(|e| e.epoch)
            .collect();
        v.sort_unstable();
        v
    }

    /// Agents of the currently admitted sessions (diagnostics and tests).
    pub fn admitted_agents(&self) -> Vec<AgentPubKeyB64> {
        let st = self.0.state.lock().unwrap();
        let mut v: Vec<_> = st
            .sessions
            .values()
            .filter_map(|e| match &e.kind {
                SessionKind::Admitted(a) => Some(a.clone()),
                SessionKind::PublicViewer => None,
            })
            .collect();
        v.sort();
        v
    }

    /// Replace the policy and return the new epoch. Sessions that no longer satisfy it are
    /// removed under the lock and closed AFTER it is released (the close is synchronous and
    /// never blocks).
    pub fn set_policy(&self, policy: AccessPolicy) -> u64 {
        let (epoch, to_close) = {
            let mut st = self.0.state.lock().unwrap();
            st.epoch += 1;
            st.resolved = resolve(&policy);
            st.policy = policy;
            let failing: Vec<u64> = st
                .sessions
                .iter()
                .filter(|(_, e)| !Self::entry_allowed(&self.0.self_key, &st.resolved, e))
                .map(|(k, _)| *k)
                .collect();
            let mut closers = Vec::with_capacity(failing.len());
            for k in failing {
                if let Some(e) = st.sessions.remove(&k) {
                    let refusal = match e.kind {
                        SessionKind::PublicViewer => Refusal::PolicyChanged,
                        SessionKind::Admitted(_) => Refusal::Admission(RefusalReason::Revoked),
                    };
                    closers.push((e.closer, refusal));
                }
            }
            (st.epoch, closers)
        };
        for (closer, refusal) in to_close {
            closer.close(refusal.close_code(), refusal.close_reason());
        }
        epoch
    }

    fn entry_allowed(self_key: &Key, resolved: &Option<BTreeSet<Key>>, e: &Entry) -> bool {
        match (resolved, &e.kind) {
            (None, _) => true,
            (Some(_), SessionKind::PublicViewer) => false,
            (Some(set), SessionKind::Admitted(_)) => &e.key == self_key || set.contains(&e.key),
        }
    }

    /// Register a session that is served without a proof. Succeeds only if the CURRENT policy is
    /// `Public`; otherwise the caller closes with [`Refusal::PolicyChanged`]
    /// (`0x4147`, retryable: the viewer reconnects and proves itself if it has an identity).
    pub(crate) fn register_public(
        &self,
        conn_seq: u64,
        closer: Arc<dyn Closer>,
    ) -> Result<RegisteredSession, Refusal> {
        let mut st = self.0.state.lock().unwrap();
        if st.sessions.contains_key(&conn_seq) {
            return Err(Refusal::Overload);
        }
        if !st.policy.is_public() {
            return Err(Refusal::PolicyChanged);
        }
        let epoch = st.epoch;
        st.sessions.insert(
            conn_seq,
            Entry {
                kind: SessionKind::PublicViewer,
                key: Key::Opaque(String::new()),
                source: None,
                close_armed: None,
                consumed_by: None,
                epoch,
                admitted_at: Instant::now(),
                age_deadline: Instant::now(),
                close_deadline: None,
                scope: 0,
                closer,
            },
        );
        Ok(RegisteredSession::new(self.clone(), conn_seq, epoch))
    }

    /// Register a cryptographically proven `agent`. The agent is checked against the CURRENT
    /// policy under the lock (so a `set_policy` that raced the verification is honoured): not
    /// allowed -> `NotAllowed`. A `Public` current policy admits any proven agent.
    pub(crate) fn register_admitted(
        &self,
        conn_seq: u64,
        agent: AgentPubKeyB64,
        closer: Arc<dyn Closer>,
        source: Option<IpAddr>,
        scope: u64,
    ) -> Result<RegisteredSession, Refusal> {
        let mut st = self.0.state.lock().unwrap();
        if st.sessions.contains_key(&conn_seq) {
            // A connection sequence number is registered at most once.
            return Err(Refusal::Overload);
        }
        let entry = Entry {
            key: canon(&agent),
            kind: SessionKind::Admitted(agent),
            source: source.map(crate::quic_transport::SourceKey::of),
            close_armed: None,
            consumed_by: None,
            epoch: st.epoch,
            admitted_at: Instant::now(),
            age_deadline: Instant::now() + self.max_admission_age(),
            close_deadline: None,
            scope,
            closer,
        };
        if !Self::entry_allowed(&self.0.self_key, &st.resolved, &entry) {
            self.0.refusals.fetch_add(1, Ordering::SeqCst);
            return Err(Refusal::Admission(RefusalReason::NotAllowed));
        }
        // Per-agent cap, with a bounded RENEWAL overlap. A replacement connection (renewal is a new
        // connection with a fresh proof) may exceed the cap only by TAKING a predecessor: a session
        // of the same agent that is in its RENEWAL PHASE (older than `RENEWAL_PHASE` of the
        // admission age) and has not been taken by another replacement yet. Each predecessor is
        // consumed by exactly one replacement, so the agent holds at most `cap` normal sessions
        // plus one replacement per old-enough session: never more than 2 x cap. The overlap is
        // bounded IN TIME by the server: when a replacement is confirmed, its predecessor is closed
        // `0x4145` after `min(30 s, its remaining age)` (`arm_predecessor`), whether or not the
        // client ever drops it. A predecessor already scheduled to close cannot be taken again.
        let renewal_after = self.max_admission_age().mul_f64(RENEWAL_PHASE);
        let mut same_agent = 0usize;
        let mut same_source_pred: Option<u64> = None;
        let mut any_pred: Option<u64> = None;
        for (seq, e) in st.sessions.iter() {
            if !(matches!(e.kind, SessionKind::Admitted(_)) && e.key == entry.key) {
                continue;
            }
            same_agent += 1;
            if e.consumed_by.is_none()
                && e.close_armed.is_none()
                && e.scope == scope
                && e.admitted_at.elapsed() >= renewal_after
            {
                any_pred = Some(match any_pred {
                    Some(prev) => prev.min(*seq),
                    None => *seq,
                });
                if entry.source.is_some() && e.source == entry.source {
                    same_source_pred = Some(match same_source_pred {
                        Some(prev) => prev.min(*seq),
                        None => *seq,
                    });
                }
            }
        }
        let cap = self.0.max_per_agent;
        let overlap = same_agent >= cap;
        let allowed = !overlap || (same_agent < 2 * cap && any_pred.is_some());
        if !allowed {
            // One allowed (or compromised) agent cannot take the whole admitted pool.
            self.0.refusals.fetch_add(1, Ordering::SeqCst);
            return Err(Refusal::Overload);
        }
        // The predecessor this connection replaces: the same-source one if there is one (that is
        // also what lets the limiter's reserve treat it as a renewal), else, when the cap needs
        // one, any.
        let pred = same_source_pred.or(if overlap { any_pred } else { None });
        if let Some(p) = pred {
            if let Some(e) = st.sessions.get_mut(&p) {
                e.consumed_by = Some(conn_seq);
            }
        }
        let epoch = st.epoch;
        st.sessions.insert(conn_seq, entry);
        let admitted_now = st
            .sessions
            .values()
            .filter(|e| matches!(e.kind, SessionKind::Admitted(_)))
            .count() as u64;
        self.0
            .peak_admitted
            .fetch_max(admitted_now, Ordering::SeqCst);
        let mut reg = RegisteredSession::new(self.clone(), conn_seq, epoch);
        reg.predecessor = pred;
        reg.overlap = overlap;
        reg.renewal_same_source = same_source_pred.is_some();
        Ok(reg)
    }

    /// Debug/test invariant: every registered entry satisfies the current policy.
    pub fn all_registered_satisfy_policy(&self) -> bool {
        let st = self.0.state.lock().unwrap();
        st.sessions
            .values()
            .all(|e| Self::entry_allowed(&self.0.self_key, &st.resolved, e))
    }
}

impl std::fmt::Debug for AccessControl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never the allow-list: only its size.
        let st = self.0.state.lock().unwrap();
        f.debug_struct("AccessControl")
            .field("epoch", &st.epoch)
            .field("registered", &st.sessions.len())
            .finish_non_exhaustive()
    }
}

/// RAII handle for a registered session; dropping it unregisters.
pub struct RegisteredSession {
    access: AccessControl,
    conn_seq: u64,
    epoch: u64,
    predecessor: Option<u64>,
    overlap: bool,
    renewal_same_source: bool,
    confirmed: std::sync::atomic::AtomicBool,
}

impl RegisteredSession {
    fn new(access: AccessControl, conn_seq: u64, epoch: u64) -> Self {
        Self {
            access,
            conn_seq,
            epoch,
            predecessor: None,
            overlap: false,
            renewal_same_source: false,
            confirmed: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// The registry epoch the session was registered under.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// This registration replaces a still-registered session of the same agent from the same
    /// source (a renewal): the transport's first-session reserve does not apply to it.
    pub(crate) fn is_renewal(&self) -> bool {
        self.renewal_same_source
    }

    /// The transport admitted the session: count an overlap admission only now (a registration
    /// whose pool admission failed never counts, and gives its predecessor back), and make the
    /// "break" of make-before-break real on the server: the predecessor this session replaces is
    /// scheduled to close `0x4145` after a short grace.
    pub(crate) fn confirm(&self) {
        if !self.confirmed.swap(true, Ordering::SeqCst) && self.overlap {
            self.access
                .0
                .overlap_admissions
                .fetch_add(1, Ordering::SeqCst);
        }
        if let Some(p) = self.predecessor {
            self.access.arm_predecessor(p, self.conn_seq);
        }
    }
}

/// Longest the server lets a replaced predecessor live on after its replacement was admitted.
pub const PREDECESSOR_GRACE: Duration = Duration::from_secs(30);

impl AccessControl {
    /// Schedule `pred` (consumed by `by`) to be closed `0x4145` after
    /// `min(PREDECESSOR_GRACE, its remaining age)`, unless `by` goes away first (then the
    /// predecessor is still needed and the close is cancelled). Needs a tokio runtime; without one
    /// (plain unit tests of the counting logic) nothing is scheduled.
    fn arm_predecessor(&self, pred: u64, by: u64) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let (token, cancel, grace) = {
            let mut st = self.0.state.lock().unwrap();
            let Some(e) = st.sessions.get_mut(&pred) else {
                return;
            };
            if e.consumed_by != Some(by) || e.close_armed.is_some() {
                return;
            }
            let token = self.0.next_token.fetch_add(1, Ordering::SeqCst);
            let cancel = Arc::new(tokio::sync::Notify::new());
            e.close_armed = Some((token, cancel.clone()));
            // The deadline is fixed at the FIRST arming: min(grace, the session's own age
            // deadline fixed at its registration). Re-arming after a replacement went away keeps it.
            let now = Instant::now();
            let deadline = *e
                .close_deadline
                .get_or_insert_with(|| e.age_deadline.min(now + PREDECESSOR_GRACE));
            (token, cancel, deadline)
        };
        let this = self.clone();
        handle.spawn(async move {
            tokio::select! {
                _ = tokio::time::sleep_until(grace) => this.close_armed(pred, token),
                _ = cancel.notified() => {}
            }
        });
    }

    fn close_armed(&self, pred: u64, token: u64) {
        let closer = {
            let mut st = self.0.state.lock().unwrap();
            match st.sessions.get(&pred) {
                Some(e) if e.close_armed.as_ref().map(|(t, _)| *t) == Some(token) => {
                    st.sessions.remove(&pred).map(|e| e.closer)
                }
                _ => None,
            }
        };
        if let Some(c) = closer {
            c.close(
                Refusal::Expired.close_code(),
                Refusal::Expired.close_reason(),
            );
        }
    }
}

impl Drop for RegisteredSession {
    fn drop(&mut self) {
        let mut st = self.access.0.state.lock().unwrap();
        if let Some(e) = st.sessions.remove(&self.conn_seq) {
            // This session's own scheduled close (if it was itself replaced) is moot now.
            if let Some((_, cancel)) = e.close_armed {
                cancel.notify_one();
            }
        }
        // Whether or not it was confirmed: a replacement that goes away gives its predecessor
        // back (and cancels the predecessor's scheduled close: it is still needed).
        if let Some(p) = self.predecessor {
            if let Some(e) = st.sessions.get_mut(&p) {
                if e.consumed_by == Some(self.conn_seq) {
                    e.consumed_by = None;
                    if let Some((_, cancel)) = e.close_armed.take() {
                        cancel.notify_one();
                    }
                }
            }
        }
    }
}

impl std::fmt::Debug for RegisteredSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegisteredSession")
            .field("epoch", &self.epoch)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    //! UNIT tests of the registry logic with recording closers (no network). The real-transport
    //! behaviour (active viewers actually losing media) is in `tests/admission_v2.rs`.
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[derive(Default)]
    struct Rec(Mutex<Vec<(u32, &'static str)>>);
    impl Closer for Rec {
        fn close(&self, code: u32, reason: &'static str) {
            self.0.lock().unwrap().push((code, reason));
        }
    }

    fn sid() -> SessionId {
        SessionId(uuid::Uuid::from_u128(1))
    }
    fn ac(policy: AccessPolicy) -> AccessControl {
        AccessControl::new(sid(), "self".into(), policy)
    }
    fn set(a: &[&str]) -> AccessPolicy {
        AccessPolicy::private(a.iter().map(|s| s.to_string()))
    }

    #[test]
    fn public_to_private_closes_public_viewers_with_0x4147_and_keeps_admitted_allowed() {
        let a = ac(AccessPolicy::Public);
        let (pv, ad) = (Arc::new(Rec::default()), Arc::new(Rec::default()));
        let _r1 = a.register_public(1, pv.clone()).unwrap();
        let _r2 = a
            .register_admitted(2, "bob".into(), ad.clone(), None, 0)
            .unwrap();
        a.set_policy(set(&["bob"]));
        assert_eq!(
            *pv.0.lock().unwrap(),
            vec![(0x4147, "hm-admission/policy-changed")]
        );
        assert!(ad.0.lock().unwrap().is_empty());
        assert_eq!(a.registered_count(), 1);
    }

    #[test]
    fn agent_removal_closes_with_revoked_and_others_survive() {
        let a = ac(set(&["bob", "carol"]));
        let (b, c, s) = (
            Arc::new(Rec::default()),
            Arc::new(Rec::default()),
            Arc::new(Rec::default()),
        );
        let _rb = a
            .register_admitted(1, "bob".into(), b.clone(), None, 0)
            .unwrap();
        let _rc = a
            .register_admitted(2, "carol".into(), c.clone(), None, 0)
            .unwrap();
        let _rs = a
            .register_admitted(3, "self".into(), s.clone(), None, 0)
            .unwrap();
        a.set_policy(set(&["carol"]));
        assert_eq!(*b.0.lock().unwrap(), vec![(0x4144, "hm-admission/revoked")]);
        assert!(c.0.lock().unwrap().is_empty());
        assert!(s.0.lock().unwrap().is_empty(), "the publisher itself stays");
        a.set_policy(set(&[]));
        assert_eq!(*c.0.lock().unwrap(), vec![(0x4144, "hm-admission/revoked")]);
        assert!(s.0.lock().unwrap().is_empty());
        assert!(a.all_registered_satisfy_policy());
    }

    #[test]
    fn private_to_public_keeps_admitted_and_same_set_is_a_noop_that_bumps_the_epoch() {
        let a = ac(set(&["bob"]));
        let b = Arc::new(Rec::default());
        let _rb = a
            .register_admitted(1, "bob".into(), b.clone(), None, 0)
            .unwrap();
        assert_eq!(a.epoch(), 0);
        assert_eq!(a.set_policy(set(&["bob"])), 1);
        assert_eq!(a.set_policy(AccessPolicy::Public), 2);
        assert!(b.0.lock().unwrap().is_empty());
        assert_eq!(a.registered_count(), 1);
    }

    #[test]
    fn register_rechecks_the_current_policy() {
        let a = ac(set(&["bob"]));
        assert_eq!(
            a.register_admitted(1, "mallory".into(), Arc::new(Rec::default()), None, 0)
                .unwrap_err(),
            Refusal::Admission(RefusalReason::NotAllowed)
        );
        assert_eq!(
            a.register_public(2, Arc::new(Rec::default())).unwrap_err(),
            Refusal::PolicyChanged
        );
        let _self_handle = a
            .register_admitted(3, "self".into(), Arc::new(Rec::default()), None, 0)
            .unwrap();
        assert_eq!(a.registered_count(), 1);
    }

    fn alt_encoding(agent: &str) -> String {
        // Same 32-byte key, different 4-byte location suffix.
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
        let mut raw = URL_SAFE_NO_PAD.decode(&agent[1..]).unwrap();
        let n = raw.len();
        raw[n - 4..].copy_from_slice(&[1, 2, 3, 4]);
        format!("u{}", URL_SAFE_NO_PAD.encode(raw))
    }

    fn real_agent(seed: u8) -> String {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
        let k = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
        let mut raw = vec![0x84, 0x20, 0x24];
        raw.extend_from_slice(k.verifying_key().as_bytes());
        raw.extend_from_slice(&[0; 4]);
        format!("u{}", URL_SAFE_NO_PAD.encode(raw))
    }

    #[test]
    fn two_encodings_of_one_key_are_one_agent_for_allow_revoke_and_self() {
        let (a, b) = (real_agent(7), alt_encoding(&real_agent(7)));
        assert_ne!(a, b);
        // allowed under one encoding, presented under the other
        let ac = ac(set(&[&a]));
        let rec = Arc::new(Rec::default());
        let _r = ac
            .register_admitted(1, b.clone(), rec.clone(), None, 0)
            .unwrap();
        // removing it under a third spelling/another form revokes the session
        ac.set_policy(set(&[&real_agent(8)]));
        assert_eq!(
            *rec.0.lock().unwrap(),
            vec![(0x4144, "hm-admission/revoked")]
        );
        // the publisher's own agent is matched canonically too
        let own = AccessControl::new(sid(), a.clone(), set(&[]));
        assert!(own
            .register_admitted(2, b, Arc::new(Rec::default()), None, 0)
            .is_ok());
    }

    #[test]
    fn dropping_the_handle_unregisters() {
        let a = ac(AccessPolicy::Public);
        let r = a.register_public(1, Arc::new(Rec::default())).unwrap();
        assert_eq!(a.registered_count(), 1);
        drop(r);
        assert_eq!(a.registered_count(), 0);
    }

    #[test]
    fn debug_never_prints_the_allow_list() {
        let a = ac(set(&["secret-agent-key"]));
        assert!(!format!("{a:?}").contains("secret-agent-key"));
    }

    /// UNIT stress of `register` against `set_policy` on real threads (recording closers): after
    /// every interleaving, no registered session violates the current policy, and every session
    /// that was registered and then failed the policy was closed exactly once.
    #[test]
    fn register_vs_set_policy_race_leaves_no_admitted_but_revoked_survivor() {
        for iteration in 0..1000u32 {
            let a = ac(set(&["bob"]));
            let closed = Arc::new(AtomicU32::new(0));
            struct Count(Arc<AtomicU32>);
            impl Closer for Count {
                fn close(&self, _: u32, _: &'static str) {
                    self.0.fetch_add(1, Ordering::SeqCst);
                }
            }
            let barrier = Arc::new(std::sync::Barrier::new(2));
            let (a2, b2, c2) = (a.clone(), barrier.clone(), closed.clone());
            let reg = std::thread::spawn(move || {
                b2.wait();
                a2.register_admitted(1, "bob".into(), Arc::new(Count(c2)), None, 0)
            });
            let (a3, b3) = (a.clone(), barrier);
            let pol = std::thread::spawn(move || {
                b3.wait();
                if iteration % 2 == 0 {
                    std::thread::yield_now();
                }
                a3.set_policy(set(&[]))
            });
            let registered = reg.join().unwrap();
            pol.join().unwrap();
            // Policy is now "nobody but self": bob must not be admitted.
            assert!(
                a.all_registered_satisfy_policy(),
                "iteration {iteration}: an admitted-but-revoked session survived"
            );
            match registered {
                Ok(_handle) => {
                    // Registered before the swap: set_policy saw the entry and closed it.
                    assert_eq!(closed.load(Ordering::SeqCst), 1, "iteration {iteration}");
                    assert_eq!(a.registered_count(), 0);
                }
                Err(Refusal::Admission(RefusalReason::NotAllowed)) => {
                    assert_eq!(closed.load(Ordering::SeqCst), 0, "iteration {iteration}");
                }
                Err(other) => panic!("unexpected refusal {other:?}"),
            }
        }
    }
}

#[cfg(test)]
mod overlap_tests {
    //! UNIT tests of the bounded renewal overlap (real clock, tiny admission age).
    use super::*;

    struct C;
    impl Closer for C {
        fn close(&self, _: u32, _: &'static str) {}
    }

    #[derive(Default)]
    struct Rec(Mutex<Vec<(u32, &'static str)>>);
    impl Closer for Rec {
        fn close(&self, code: u32, reason: &'static str) {
            self.0.lock().unwrap().push((code, reason));
        }
    }

    fn capped(cap: usize) -> AccessControl {
        AccessControl::with_max_sessions_per_agent(
            SessionId(uuid::Uuid::from_u128(1)),
            "self".into(),
            AccessPolicy::private(["bob".to_string()]),
            cap,
        )
        .with_max_admission_age(Duration::from_millis(2000))
    }

    const EXPIRED: (u32, &str) = (0x4145, "hm-admission/expired");

    /// M-2 (a): when a replacement is confirmed the SERVER closes the predecessor `0x4145` within
    /// its grace (here the remaining age, about 1.25 s), without any help from the client.
    #[tokio::test]
    async fn a_replaced_predecessor_is_closed_0x4145_within_the_grace() {
        let ac = capped(2);
        let src: Option<IpAddr> = Some("10.0.0.1".parse().unwrap());
        let (ra, rb) = (Arc::new(Rec::default()), Arc::new(Rec::default()));
        let _a = ac
            .register_admitted(1, "bob".into(), ra.clone(), src, 0)
            .unwrap();
        let _b = ac
            .register_admitted(2, "bob".into(), rb.clone(), src, 0)
            .unwrap();
        tokio::time::sleep(Duration::from_millis(750)).await;
        let c = ac
            .register_admitted(3, "bob".into(), Arc::new(Rec::default()), src, 0)
            .unwrap();
        c.confirm();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            ra.0.lock().unwrap().is_empty(),
            "not closed before the grace"
        );
        tokio::time::sleep(Duration::from_millis(1200)).await;
        assert_eq!(
            *ra.0.lock().unwrap(),
            vec![EXPIRED],
            "the predecessor was closed"
        );
        assert!(
            rb.0.lock().unwrap().is_empty(),
            "only the REPLACED session is closed"
        );
        assert_eq!(ac.admitted_agents().len(), 2, "b and c remain");
    }

    /// M-2 (b): a client that never drops anything cannot keep more than `cap` sessions for longer
    /// than the grace: every overlap predecessor is closed by the server.
    #[tokio::test]
    async fn a_non_renewing_client_cannot_hold_more_than_cap_sessions_beyond_the_grace() {
        let ac = capped(2);
        let src: Option<IpAddr> = Some("10.0.0.1".parse().unwrap());
        let recs: Vec<_> = (0..4).map(|_| Arc::new(Rec::default())).collect();
        let _a = ac
            .register_admitted(1, "bob".into(), recs[0].clone(), src, 0)
            .unwrap();
        let _b = ac
            .register_admitted(2, "bob".into(), recs[1].clone(), src, 0)
            .unwrap();
        tokio::time::sleep(Duration::from_millis(750)).await;
        let c = ac
            .register_admitted(3, "bob".into(), recs[2].clone(), src, 0)
            .unwrap();
        c.confirm();
        let d = ac
            .register_admitted(4, "bob".into(), recs[3].clone(), src, 0)
            .unwrap();
        d.confirm();
        assert_eq!(ac.admitted_agents().len(), 4, "2 x cap during the overlap");
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(*recs[0].0.lock().unwrap(), vec![EXPIRED]);
        assert_eq!(*recs[1].0.lock().unwrap(), vec![EXPIRED]);
        assert_eq!(
            ac.admitted_agents().len(),
            2,
            "back to the cap after the grace"
        );
    }

    /// L-1: a confirmed replacement that goes away gives its predecessor back, cancels the
    /// predecessor's scheduled close, and the next registration is a renewal again.
    #[tokio::test]
    async fn a_confirmed_replacement_that_is_dropped_gives_its_predecessor_back() {
        let ac = capped(2);
        let src: Option<IpAddr> = Some("10.0.0.1".parse().unwrap());
        let ra = Arc::new(Rec::default());
        let _a = ac
            .register_admitted(1, "bob".into(), ra.clone(), src, 0)
            .unwrap();
        tokio::time::sleep(Duration::from_millis(750)).await;
        let r = ac
            .register_admitted(2, "bob".into(), Arc::new(Rec::default()), src, 0)
            .unwrap();
        assert!(r.is_renewal());
        r.confirm();
        drop(r);
        let again = ac
            .register_admitted(3, "bob".into(), Arc::new(Rec::default()), src, 0)
            .unwrap();
        assert!(
            again.is_renewal(),
            "the predecessor is available to the next replacement"
        );
        again.confirm();
        // The first (dropped) replacement's scheduled close must NOT fire for the predecessor
        // while `again` still needs it: only `again`'s own schedule applies.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(
            *ra.0.lock().unwrap(),
            vec![EXPIRED],
            "closed once, by the live replacement"
        );
    }

    /// L-2: the registry compares sources exactly like the limiter (IPv6 by /64, v4-mapped as v4).
    #[test]
    fn sources_are_compared_like_the_limiter_does() {
        let ac = capped(2);
        let v6a: Option<IpAddr> = Some("2001:db8:1:2::1".parse().unwrap());
        let v6b: Option<IpAddr> = Some("2001:db8:1:2::9".parse().unwrap());
        let _a = ac
            .register_admitted(1, "bob".into(), Arc::new(Rec::default()), v6a, 0)
            .unwrap();
        std::thread::sleep(Duration::from_millis(750));
        let r = ac
            .register_admitted(2, "bob".into(), Arc::new(Rec::default()), v6b, 0)
            .unwrap();
        assert!(r.is_renewal(), "same /64 is the same source");
        // v4-mapped IPv6 equals the plain v4 address.
        let ac = capped(2);
        let v4: Option<IpAddr> = Some("10.1.2.3".parse().unwrap());
        let mapped: Option<IpAddr> = Some("::ffff:10.1.2.3".parse().unwrap());
        let _a = ac
            .register_admitted(1, "bob".into(), Arc::new(Rec::default()), v4, 0)
            .unwrap();
        std::thread::sleep(Duration::from_millis(750));
        let r = ac
            .register_admitted(2, "bob".into(), Arc::new(Rec::default()), mapped, 0)
            .unwrap();
        assert!(r.is_renewal());
        // A different /64 is a different source.
        let ac = capped(2);
        let other: Option<IpAddr> = Some("2001:db8:1:3::1".parse().unwrap());
        let _a = ac
            .register_admitted(1, "bob".into(), Arc::new(Rec::default()), v6a, 0)
            .unwrap();
        std::thread::sleep(Duration::from_millis(750));
        let r = ac
            .register_admitted(2, "bob".into(), Arc::new(Rec::default()), other, 0)
            .unwrap();
        assert!(!r.is_renewal());
    }

    #[test]
    fn overlap_is_allowed_only_for_sessions_in_their_renewal_phase_and_never_beyond_twice_the_cap()
    {
        let ac = AccessControl::with_max_sessions_per_agent(
            SessionId(uuid::Uuid::from_u128(1)),
            "self".into(),
            AccessPolicy::private(["bob".to_string()]),
            2,
        )
        .with_max_admission_age(Duration::from_millis(2000));
        let reg = |n| ac.register_admitted(n, "bob".into(), Arc::new(C), None, 0);
        let _a = reg(1).unwrap();
        let _b = reg(2).unwrap();
        // At the cap and nothing is old enough: refused.
        assert!(matches!(reg(3), Err(Refusal::Overload)));
        std::thread::sleep(Duration::from_millis(750)); // > 0.35 * 2000 ms (young sessions stay young for 700 ms: margin against a slow host)
                                                        // Both are now renewing: two replacements fit, a third (beyond 2 x cap) does not.
        let _c = reg(3).unwrap();
        let _d = reg(4).unwrap();
        assert!(matches!(reg(5), Err(Refusal::Overload)));
        assert_eq!(ac.admitted_agents().len(), 4);
        assert!(ac.registration_refusals() >= 2);
    }

    #[test]
    fn each_predecessor_is_consumed_by_exactly_one_replacement() {
        let ac = AccessControl::with_max_sessions_per_agent(
            SessionId(uuid::Uuid::from_u128(1)),
            "self".into(),
            AccessPolicy::private(["bob".to_string()]),
            2,
        )
        .with_max_admission_age(Duration::from_millis(2000));
        let src: Option<IpAddr> = Some("10.0.0.1".parse().unwrap());
        let _a = ac
            .register_admitted(1, "bob".into(), Arc::new(C), src, 0)
            .unwrap();
        let b = ac
            .register_admitted(2, "bob".into(), Arc::new(C), src, 0)
            .unwrap();
        assert!(!b.is_renewal(), "nothing old yet");
        std::thread::sleep(Duration::from_millis(750));
        // c replaces the OLDEST old same-source session (a): a is consumed.
        let c = ac
            .register_admitted(3, "bob".into(), Arc::new(C), src, 0)
            .unwrap();
        assert!(c.is_renewal());
        c.confirm();
        drop(b); // sessions: a (consumed), c (young) = at the cap
                 // Another replacement has NO unconsumed old predecessor: refused, a is not reusable.
        assert!(matches!(
            ac.register_admitted(4, "bob".into(), Arc::new(C), src, 0),
            Err(Refusal::Overload)
        ));
        assert_eq!(
            ac.overlap_admissions(),
            1,
            "c exceeded the cap while b still existed, counted once confirmed"
        );
    }

    #[test]
    fn a_registration_that_is_dropped_before_confirmation_gives_its_predecessor_back_and_is_not_counted(
    ) {
        let ac = AccessControl::with_max_sessions_per_agent(
            SessionId(uuid::Uuid::from_u128(1)),
            "self".into(),
            AccessPolicy::private(["bob".to_string()]),
            1,
        )
        .with_max_admission_age(Duration::from_millis(2000));
        let _a = ac
            .register_admitted(1, "bob".into(), Arc::new(C), None, 0)
            .unwrap();
        std::thread::sleep(Duration::from_millis(750));
        // Overlap registration whose transport admission "fails": never confirmed, then dropped.
        let r = ac
            .register_admitted(2, "bob".into(), Arc::new(C), None, 0)
            .unwrap();
        drop(r);
        assert_eq!(
            ac.overlap_admissions(),
            0,
            "counted only after the pool admitted it"
        );
        // The predecessor is available again to the next (real) replacement.
        let r = ac
            .register_admitted(3, "bob".into(), Arc::new(C), None, 0)
            .unwrap();
        r.confirm();
        assert_eq!(ac.overlap_admissions(), 1);
        assert_eq!(ac.peak_admitted(), 2);
    }

    #[test]
    fn one_old_session_allows_exactly_one_extra() {
        let ac = AccessControl::with_max_sessions_per_agent(
            SessionId(uuid::Uuid::from_u128(1)),
            "self".into(),
            AccessPolicy::private(["bob".to_string()]),
            2,
        )
        .with_max_admission_age(Duration::from_millis(2000));
        let _a = ac
            .register_admitted(1, "bob".into(), Arc::new(C), None, 0)
            .unwrap();
        std::thread::sleep(Duration::from_millis(750));
        let _b = ac
            .register_admitted(2, "bob".into(), Arc::new(C), None, 0)
            .unwrap(); // young
                       // 2 sessions == cap, only ONE of them is old: exactly one extra replacement.
        let _c = ac
            .register_admitted(3, "bob".into(), Arc::new(C), None, 0)
            .unwrap();
        assert!(matches!(
            ac.register_admitted(4, "bob".into(), Arc::new(C), None, 0),
            Err(Refusal::Overload)
        ));
    }
}

#[cfg(test)]
mod scope_tests {
    //! PAUSED-TIME unit tests (default 15-minute age, 30 s grace) of WHICH session a replacement
    //! may take and WHEN the server closes it. Paused time lets the tests state the real numbers.
    use super::*;
    use tokio::time::advance;

    #[derive(Default)]
    struct Rec(Mutex<Vec<(u32, &'static str)>>);
    impl Closer for Rec {
        fn close(&self, code: u32, reason: &'static str) {
            self.0.lock().unwrap().push((code, reason));
        }
    }
    impl Rec {
        fn closed(&self) -> bool {
            !self.0.lock().unwrap().is_empty()
        }
    }

    fn ac() -> AccessControl {
        AccessControl::new(
            SessionId(uuid::Uuid::from_u128(1)),
            "self".into(),
            AccessPolicy::private(["bob".to_string()]),
        ) // default age: 15 minutes, renewal phase from 315 s
    }

    fn src() -> Option<IpAddr> {
        Some("10.0.0.1".parse().unwrap())
    }

    async fn tick(secs: u64) {
        advance(Duration::from_secs(secs)).await;
        for _ in 0..4 {
            tokio::task::yield_now().await;
        }
    }

    fn reg(ac: &AccessControl, seq: u64, rec: &Arc<Rec>, scope: u64) -> RegisteredSession {
        ac.register_admitted(seq, "bob".into(), rec.clone(), src(), scope)
            .unwrap()
    }

    /// N-1: audio and video of one watch share ONE registry. Renewing audio must neither take nor
    /// arm the video connection; video's own renewal is a renewal; the close of each predecessor
    /// comes at ITS grace, not at the natural 15-minute expiry.
    #[tokio::test(start_paused = true)]
    async fn audio_renewal_never_arms_the_video_sibling_and_each_close_comes_at_its_own_grace() {
        let ac = ac();
        let (ra, rv) = (Arc::new(Rec::default()), Arc::new(Rec::default()));
        let (_a, _v) = (reg(&ac, 1, &ra, 1), reg(&ac, 2, &rv, 2));
        tick(720).await; // both are far into their renewal phase (315 s)
                         // Audio renews 60 s before video.
        let ra2 = Arc::new(Rec::default());
        let a2 = reg(&ac, 3, &ra2, 1);
        assert!(a2.is_renewal(), "audio replaced the audio connection");
        a2.confirm();
        tick(31).await; // t = 751: audio's grace (30 s) is over
        assert!(
            ra.closed(),
            "the replaced audio connection was closed at its grace"
        );
        assert_eq!(
            *ra.0.lock().unwrap(),
            vec![(0x4145, "hm-admission/expired")]
        );
        assert!(
            !rv.closed(),
            "the video connection was NOT touched by the audio renewal"
        );
        tick(29).await; // t = 780: video renews now
        assert!(!rv.closed(), "still not closed before its own renewal");
        let rv2 = Arc::new(Rec::default());
        let v2 = reg(&ac, 4, &rv2, 2);
        assert!(
            v2.is_renewal(),
            "video's renewal is a renewal of the VIDEO connection"
        );
        v2.confirm();
        tick(31).await;
        assert!(
            rv.closed(),
            "video's predecessor closed at ITS grace (t = 811 s, not 900 s)"
        );
        assert!(
            !ra2.closed() && !rv2.closed(),
            "the replacements are never touched"
        );
    }

    /// N-1, the version that FAILS without the scope filter: the VIDEO connection is registered
    /// FIRST (lowest `conn_seq`), so an unscoped "oldest same-agent session in its renewal phase"
    /// choice would pick it for the AUDIO renewal and close it.
    #[tokio::test(start_paused = true)]
    async fn video_registered_first_is_still_not_taken_or_closed_by_the_audio_renewal() {
        let ac = ac();
        let (rv, ra) = (Arc::new(Rec::default()), Arc::new(Rec::default()));
        let (_v, _a) = (reg(&ac, 1, &rv, 2), reg(&ac, 2, &ra, 1)); // video FIRST, audio second
        tick(720).await;
        let ra2 = Arc::new(Rec::default());
        let a2 = reg(&ac, 3, &ra2, 1);
        assert!(a2.is_renewal());
        a2.confirm();
        tick(31).await;
        assert!(ra.closed(), "the AUDIO predecessor was the one closed");
        assert!(
            !rv.closed(),
            "the video connection (lowest conn_seq) was not touched"
        );
        assert_eq!(
            *ra.0.lock().unwrap(),
            vec![(0x4145, "hm-admission/expired")]
        );
    }

    /// N-1: another connection in the SAME scope (a second tab) is the only thing that arms a
    /// close on the first; a connection in another scope, or time alone, never does.
    #[tokio::test(start_paused = true)]
    async fn only_a_second_connection_in_the_same_scope_arms_a_close() {
        let ac = ac();
        let r1 = Arc::new(Rec::default());
        let _first = reg(&ac, 1, &r1, 1);
        tick(400).await;
        let other_scope = reg(&ac, 2, &Arc::new(Rec::default()), 2);
        assert!(
            !other_scope.is_renewal(),
            "another publication never replaces it"
        );
        other_scope.confirm();
        tick(120).await;
        assert!(!r1.closed(), "nothing is armed by time or by another scope");
        let second_tab = reg(&ac, 3, &Arc::new(Rec::default()), 1);
        assert!(second_tab.is_renewal());
        second_tab.confirm();
        tick(31).await;
        assert!(
            r1.closed(),
            "the second tab in the same scope is what armed the close"
        );
    }

    /// L-a: the close deadline is fixed at the FIRST arming. A replacement that goes away and a
    /// new one taking over do not extend it.
    #[tokio::test(start_paused = true)]
    async fn a_retaken_predecessor_keeps_its_original_close_deadline() {
        let ac = ac();
        let r1 = Arc::new(Rec::default());
        let _first = reg(&ac, 1, &r1, 1);
        tick(720).await;
        let b = reg(&ac, 2, &Arc::new(Rec::default()), 1);
        b.confirm(); // armed: closes at t = 750
        tick(10).await;
        drop(b); // the replacement went away: the close is cancelled
        tick(10).await; // t = 740
        let c = reg(&ac, 3, &Arc::new(Rec::default()), 1);
        assert!(c.is_renewal());
        c.confirm(); // re-armed, but with the ORIGINAL deadline (t = 750), not 740 + 30
        tick(5).await;
        assert!(!r1.closed(), "t = 745: not yet");
        tick(6).await;
        assert!(
            r1.closed(),
            "t = 751: closed at the original deadline, not at 770"
        );
    }

    /// L-c2: a replacement that was confirmed and then goes away must CANCEL the close: with
    /// nothing else registered the predecessor survives past the grace.
    #[tokio::test(start_paused = true)]
    async fn dropping_a_confirmed_replacement_cancels_the_predecessors_close() {
        let ac = ac();
        let r1 = Arc::new(Rec::default());
        let _first = reg(&ac, 1, &r1, 1);
        tick(720).await;
        let b = reg(&ac, 2, &Arc::new(Rec::default()), 1);
        b.confirm();
        drop(b);
        tick(120).await; // far beyond the 30 s grace
        assert!(
            !r1.closed(),
            "the predecessor is still needed: the close was cancelled"
        );
        assert_eq!(ac.admitted_agents().len(), 1);
    }

    /// L-d: the grace is derived from the deadline fixed at registration; changing
    /// `max_admission_age` afterwards cannot shorten it.
    #[tokio::test(start_paused = true)]
    async fn changing_the_max_age_cannot_shorten_the_grace() {
        let ac = ac();
        let r1 = Arc::new(Rec::default());
        let _first = reg(&ac, 1, &r1, 1);
        tick(350).await;
        ac.set_max_admission_age(MIN_ADMISSION_AGE);
        let b = reg(&ac, 2, &Arc::new(Rec::default()), 1);
        assert!(b.is_renewal());
        b.confirm();
        tick(5).await;
        assert!(!r1.closed(), "a shrunken max age must not close it at once");
        tick(26).await;
        assert!(r1.closed(), "closed at the 30 s grace");
    }
}

#[cfg(test)]
mod age_tests {
    //! UNIT tests of the admission-age bounds (no network).
    use super::*;

    fn ac() -> AccessControl {
        AccessControl::new(
            SessionId(uuid::Uuid::from_u128(1)),
            "self".into(),
            AccessPolicy::Public,
        )
    }

    #[test]
    fn age_is_always_finite_and_bounded() {
        assert_eq!(ac().max_admission_age(), DEFAULT_MAX_ADMISSION_AGE);
        assert_eq!(
            ac().with_max_admission_age(Duration::ZERO)
                .max_admission_age(),
            DEFAULT_MAX_ADMISSION_AGE,
            "zero is not 'unlimited'"
        );
        assert_eq!(
            ac().with_max_admission_age(Duration::MAX)
                .max_admission_age(),
            MAX_ADMISSION_AGE
        );
        assert_eq!(
            ac().with_max_admission_age(Duration::from_millis(1))
                .max_admission_age(),
            MIN_ADMISSION_AGE
        );
        assert_eq!(
            ac().with_max_admission_age(Duration::from_secs(90))
                .max_admission_age(),
            Duration::from_secs(90)
        );
    }
}
