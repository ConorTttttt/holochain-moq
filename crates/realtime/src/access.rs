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
    /// Set once a replacement has taken this session as its predecessor: ACCOUNTING ONLY. Each old
    /// session grants at most ONE overlap or reserve exemption, so a hostile or buggy client cannot
    /// multiply exemptions. The server NEVER closes a session because of it: teardown of the
    /// replaced connection is the application's (`RenewingSubscription` drops it after the swap);
    /// the hard backstop is the natural `0x4145` expiry at the maximum admission age.
    consumed_by: Option<u64>,
    epoch: u64,
    admitted_at: Instant,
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
                consumed_by: None,
                epoch,
                admitted_at: Instant::now(),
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
            consumed_by: None,
            epoch: st.epoch,
            admitted_at: Instant::now(),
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
        // plus one replacement per old-enough session: never more than 2 x cap. The server does
        // NOT evict a "predecessor" (two independent tabs of one agent must never terminate one
        // another): the overlap ends when the application drops the old connection, and in any
        // case every session dies at its maximum admission age (`0x4145`). A cohort that keeps
        // renewing can therefore hold up to 2 x cap sessions continuously; that is the bound.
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
    /// whose pool admission failed never counts, and gives its predecessor back on drop).
    pub(crate) fn confirm(&self) {
        if !self.confirmed.swap(true, Ordering::SeqCst) && self.overlap {
            self.access
                .0
                .overlap_admissions
                .fetch_add(1, Ordering::SeqCst);
        }
    }
}

impl Drop for RegisteredSession {
    fn drop(&mut self) {
        let mut st = self.access.0.state.lock().unwrap();
        st.sessions.remove(&self.conn_seq);
        // Whether or not it was confirmed: a replacement that goes away gives back the exemption
        // it consumed (accounting only; nothing is ever closed here).
        if let Some(p) = self.predecessor {
            if let Some(e) = st.sessions.get_mut(&p) {
                if e.consumed_by == Some(self.conn_seq) {
                    e.consumed_by = None;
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

    /// A confirmed replacement that goes away gives its predecessor back (accounting only): the
    /// next registration is a renewal again. Nothing is ever closed by the registry.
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
        assert!(again.is_renewal(), "the exemption was given back");
        again.confirm();
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert!(
            ra.0.lock().unwrap().is_empty(),
            "the registry never closes a predecessor"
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
    //! PAUSED-TIME unit tests (default 15-minute age) of the OWNER DECISION that the server never
    //! closes a "predecessor": two independent tabs of one agent must never replace or terminate one
    //! another, audio and video of one watch are separate scopes, and the 2 x cap bound holds
    //! without eviction. The natural `0x4145` expiry at the maximum age is enforced by the session
    //! task (`live.rs`), exercised over real QUIC in `tests/nf_36b_age.rs`.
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

    fn ac_with_cap(cap: usize) -> AccessControl {
        AccessControl::with_max_sessions_per_agent(
            SessionId(uuid::Uuid::from_u128(1)),
            "self".into(),
            AccessPolicy::private(["bob".to_string()]),
            cap,
        ) // default age: 15 minutes, renewal phase from 315 s
    }

    fn src() -> Option<IpAddr> {
        Some("10.0.0.1".parse().unwrap())
    }

    async fn tick(secs: u64) {
        for _ in 0..4 {
            tokio::task::yield_now().await;
        }
        advance(Duration::from_secs(secs)).await;
        for _ in 0..4 {
            tokio::task::yield_now().await;
        }
    }

    fn reg(ac: &AccessControl, seq: u64, rec: &Arc<Rec>, scope: u64) -> RegisteredSession {
        ac.register_admitted(seq, "bob".into(), rec.clone(), src(), scope)
            .unwrap()
    }

    /// Two independent tabs (same agent, same source, same scope): the second one arriving after
    /// the first is in its renewal phase is accounted as a renewal, yet NEITHER is ever closed by
    /// the server, at any time up to the natural expiry.
    #[tokio::test(start_paused = true)]
    async fn two_tabs_never_close_each_other_at_any_time_up_to_natural_expiry() {
        let ac = ac_with_cap(8);
        let (ra, rb) = (Arc::new(Rec::default()), Arc::new(Rec::default()));
        let _a = reg(&ac, 1, &ra, 1);
        tick(400).await; // tab A is in its renewal phase
        let b = reg(&ac, 2, &rb, 1); // tab B opens: indistinguishable from A's renewal
        assert!(
            b.is_renewal(),
            "B consumed A's (single) exemption: accounting only"
        );
        b.confirm();
        for _ in 0..16 {
            tick(30).await; // t = 430 .. 880, all before A's natural expiry at 900 s
            assert!(
                !ra.closed() && !rb.closed(),
                "no server-side close at any time"
            );
        }
        assert_eq!(ac.admitted_agents().len(), 2);
    }

    /// WORST CASE of keeping `consumed_by`: tab B consumed tab A's exemption, so A's OWN renewal
    /// can be refused when the agent is at the cap and nothing else is old. That degrades to
    /// break-before-make (A keeps serving, nothing is closed; once A is dropped or expires its
    /// slot frees and the replacement registers normally): never a close.
    #[tokio::test(start_paused = true)]
    async fn tab_b_consuming_tab_as_exemption_degrades_as_renewal_to_break_before_make_never_a_close(
    ) {
        let ac = ac_with_cap(2);
        let (ra, rb) = (Arc::new(Rec::default()), Arc::new(Rec::default()));
        let a = reg(&ac, 1, &ra, 1);
        tick(400).await;
        let b = reg(&ac, 2, &rb, 1); // consumes A's exemption (same = 1 < cap, no overlap needed)
        assert!(b.is_renewal());
        b.confirm();
        // A now tries to renew at the cap (2 sessions) while B is still young: A is consumed and
        // B is not in its renewal phase, so no overlap is available: REFUSED (retryable).
        let a2 = ac.register_admitted(3, "bob".into(), Arc::new(Rec::default()), src(), 1);
        assert!(
            matches!(a2, Err(Refusal::Overload)),
            "the overlap exemption is gone"
        );
        tick(60).await;
        assert!(
            !ra.closed() && !rb.closed(),
            "refusal is NOT a close: A keeps serving"
        );
        // Break-before-make: the application drops A (or it expires), freeing its slot.
        drop(a);
        let a3 = reg(&ac, 4, &Arc::new(Rec::default()), 1);
        assert!(
            !a3.is_renewal(),
            "A is gone: a plain registration under the cap"
        );
        assert!(!rb.closed());
    }

    /// Audio and video are different scopes: a renewal of one never consumes or touches the other,
    /// whatever the registration order (video registered FIRST here), and nothing is ever closed.
    #[tokio::test(start_paused = true)]
    async fn audio_and_video_scopes_never_consume_each_other_and_nothing_is_closed() {
        let ac = ac_with_cap(8);
        let (rv, ra) = (Arc::new(Rec::default()), Arc::new(Rec::default()));
        let (_v, _a) = (reg(&ac, 1, &rv, 2), reg(&ac, 2, &ra, 1));
        tick(720).await;
        let ra2 = Arc::new(Rec::default());
        let a2 = reg(&ac, 3, &ra2, 1);
        assert!(a2.is_renewal());
        a2.confirm();
        tick(60).await;
        let rv2 = Arc::new(Rec::default());
        let v2 = reg(&ac, 4, &rv2, 2);
        assert!(
            v2.is_renewal(),
            "video's renewal replaced the VIDEO connection"
        );
        v2.confirm();
        tick(60).await;
        assert!(!ra.closed() && !rv.closed() && !ra2.closed() && !rv2.closed());
    }

    /// One `set_policy` revokes the audio AND the video connection of a watch (shared registry).
    #[tokio::test(start_paused = true)]
    async fn one_set_policy_revokes_both_scopes() {
        let ac = ac_with_cap(8);
        let (rv, ra) = (Arc::new(Rec::default()), Arc::new(Rec::default()));
        let (_v, _a) = (reg(&ac, 1, &rv, 2), reg(&ac, 2, &ra, 1));
        ac.set_policy(AccessPolicy::private([]));
        let revoked = vec![(0x4144, "hm-admission/revoked")];
        assert_eq!(*rv.0.lock().unwrap(), revoked);
        assert_eq!(*ra.0.lock().unwrap(), revoked);
        assert!(ac.admitted_agents().is_empty());
    }

    /// Without eviction the 2 x cap bound still holds: a cohort of old sessions can each be
    /// replaced once (4 = 2 x cap sessions), a fifth is refused, an old session grants at most one
    /// exemption, and the registry closes nothing (every session dies at its age in `live.rs`).
    #[tokio::test(start_paused = true)]
    async fn a_cohort_cannot_exceed_twice_the_cap_and_each_old_session_grants_one_exemption() {
        let ac = ac_with_cap(2);
        let recs: Vec<_> = (0..5).map(|_| Arc::new(Rec::default())).collect();
        let _a = reg(&ac, 1, &recs[0], 1);
        let _b = reg(&ac, 2, &recs[1], 1);
        tick(400).await;
        let c = reg(&ac, 3, &recs[2], 1);
        let d = reg(&ac, 4, &recs[3], 1);
        assert!(c.is_renewal() && d.is_renewal());
        c.confirm();
        d.confirm();
        assert_eq!(ac.admitted_agents().len(), 4, "2 x cap");
        // A fifth: at 2 x cap, refused however old the others are.
        tick(600).await;
        let e = ac.register_admitted(5, "bob".into(), recs[4].clone(), src(), 1);
        assert!(matches!(e, Err(Refusal::Overload)));
        // Each old session grants ONE exemption: `a` (consumed by c) cannot be taken again, but
        // `c` itself is now old and unconsumed, so exactly one more replacement may take it ...
        drop(d);
        drop(_b);
        let f = ac
            .register_admitted(6, "bob".into(), recs[4].clone(), src(), 1)
            .unwrap();
        assert!(f.is_renewal(), "took c's exemption");
        f.confirm();
        // ... and then nothing is left to take (a and c are both consumed): refused at the cap.
        let g = ac.register_admitted(7, "bob".into(), recs[4].clone(), src(), 1);
        assert!(
            matches!(g, Err(Refusal::Overload)),
            "no second exemption from a consumed session"
        );
        assert!(
            recs.iter().all(|r| !r.closed()),
            "the registry never closes anything"
        );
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
