//! Viewer-side admission renewal: keep a private session flowing across the publisher's finite
//! MAXIMUM ADMISSION AGE (see `crate::admission`, "Maximum admission age").
//!
//! A proof is bound to ONE connection, so renewal is a NEW connection with a fresh proof, started
//! BEFORE the old one expires and swapped in only once it is admitted and has delivered its first
//! object (make-before-break); the old connection is then dropped, which closes it and releases
//! its publisher registration. The age is not the session lease and not a setup deadline.
//!
//! # Policy (every bound finite; see [`RenewalPolicy::validated`])
//!
//! * the replacement starts at `max_age * (renew_fraction - jitter_fraction * u)` after the current
//!   connection began (`u` uniform in `[0, 1)`; never before 0.4 of the age), so viewers do not
//!   renew in lockstep;
//! * each attempt (connect + signature + admission + first object) is bounded by `attempt_timeout`;
//!   a timeout is a failed attempt, so `recv()` never waits forever on a replacement;
//! * at most `max_attempts_per_window` attempts per `window` (>= 2, successful ones count). ONE
//!   attempt is always RESERVED for after the expiry: before it, at most `N - 1` attempts are made,
//!   spread over the time left until expiry (and at least `backoff` apart);
//! * a failed attempt (signer failure, publisher overload `0x4146`, timeout, transport error)
//!   never disturbs the current connection, which keeps serving until the publisher really closes
//!   it at expiry; only a real refusal (`0x4144`) ends the subscription;
//! * after the expiry (`0x4145`) the remaining budget is used (with backoff, each attempt bounded);
//!   when it is spent the subscription fails closed with [`AdmissionRenewalFailed`] (terminal);
//! * once `recv()` has returned an error it returns the SAME error forever (no half-alive state);
//! * revocation: a terminal refusal from the current connection or from a replacement ends the
//!   subscription; the publisher re-checks the live policy at every registration, so renewal never
//!   re-admits a revoked agent. (It also does not catch a stale policy: see `crate::admission`.)
//! * signing is additionally rate-limited per (publisher, session) by `MIN_SIGNING_INTERVAL`.
//!
//! # Per-agent slots
//!
//! One audio+video watch holds 2 per-agent slots, 4 while both of its connections overlap a
//! renewal. The publisher admits a replacement beyond the cap (8) only while its predecessor is in
//! its renewal phase and never above 2 x cap, so up to 8 simultaneously renewing connections (4
//! watches) fit; a ninth connection beyond the cap is refused with retryable `0x4146` and backs off.
//!
//! The replacement's first object may repeat the latest object already delivered (the publisher
//! serves the newest group to a new subscriber); there is no gap beyond the replacement's own
//! connect time because the old connection keeps delivering until the swap.

use crate::access::{MAX_ADMISSION_AGE, MIN_ADMISSION_AGE};
use crate::admission::{
    admission_setup_error, is_admission_refused, refusal_reason, retryable_admission,
    retryable_admission_code, signer_budget_wait, AdmissionRefused, AdmissionSetupError,
    RefusalReason, RetryableAdmission, ADMISSION_EXPIRED_CODE,
};
use crate::quic_transport::SetupError;
use crate::recovery::{KeyframeRequester, RecoveryError};
use crate::stats::SubscriptionStats;
use crate::subscribe::{
    is_namespace_not_offered, MoqKeyframeRequester, MoqSubscription, NamespaceNotOffered,
    ReceiveLimitExceeded, TransportLost,
};
use crate::transport::Subscription;
use anyhow::Result;
use async_trait::async_trait;
use bytes::Bytes;
use futures::future::BoxFuture;
use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::Instant;

/// The earliest a replacement may start, as a fraction of the age (the publisher's renewal phase
/// starts at `access::RENEWAL_PHASE` = 0.35, so a replacement is always inside it).
const MIN_RENEW_FRACTION: f64 = 0.4;

/// When and how often to renew.
#[derive(Debug, Clone)]
pub struct RenewalPolicy {
    /// The publisher's configured maximum admission age (application configuration; the viewer
    /// cannot read it from the wire).
    pub max_age: Duration,
    /// Fraction of `max_age` after which the replacement starts (default 0.75).
    pub renew_fraction: f64,
    /// Jitter: the start is moved EARLIER by up to this fraction of `max_age` (default 0.10).
    pub jitter_fraction: f64,
    /// Attempts per `window`, successful ones included, one of them reserved for after expiry
    /// (default 4; values below 2 are raised to 2).
    pub max_attempts_per_window: u32,
    /// The sliding window (default `max_age`).
    pub window: Duration,
    /// First backoff after a failed attempt (default 500 ms), doubling to `backoff_max`.
    pub backoff_initial: Duration,
    pub backoff_max: Duration,
    /// Bound on ONE replacement attempt: connect, sign, admission and first object (default 10 s).
    pub attempt_timeout: Duration,
    /// Longest this subscription waits, AFTER its connection expired, for the signer budget to free
    /// up before failing closed (default 90 s, at least the 60 s signer window plus 5 s so a full window never fails it). Before expiry the connection keeps serving, so a
    /// budget wait just postpones the next attempt.
    pub max_budget_wait: Duration,
}

impl RenewalPolicy {
    pub fn new(max_age: Duration) -> Self {
        Self {
            max_age,
            renew_fraction: 0.75,
            jitter_fraction: 0.10,
            max_attempts_per_window: 4,
            window: max_age,
            backoff_initial: Duration::from_millis(500),
            backoff_max: Duration::from_secs(30),
            attempt_timeout: Duration::from_secs(10),
            max_budget_wait: Duration::from_secs(90),
        }
    }

    /// The policy actually used: every value clamped into a safe range, so no input (zero, NaN,
    /// huge) can disable the bounds or turn into a retry storm.
    pub fn validated(mut self) -> Self {
        self.max_age = self.max_age.clamp(MIN_ADMISSION_AGE, MAX_ADMISSION_AGE);
        self.window = self.window.clamp(MIN_ADMISSION_AGE, MAX_ADMISSION_AGE);
        self.max_attempts_per_window = self.max_attempts_per_window.clamp(2, 16);
        let fin = |x: f64, d: f64| if x.is_finite() { x } else { d };
        self.renew_fraction = fin(self.renew_fraction, 0.75).clamp(0.5, 0.9);
        self.jitter_fraction = fin(self.jitter_fraction, 0.1).clamp(0.0, 0.1);
        self.backoff_initial = self
            .backoff_initial
            .clamp(Duration::from_millis(50), Duration::from_secs(60));
        self.backoff_max = self
            .backoff_max
            .clamp(self.backoff_initial, Duration::from_secs(300));
        self.attempt_timeout = self
            .attempt_timeout
            .clamp(Duration::from_millis(100), Duration::from_secs(60));
        self.max_budget_wait = self.max_budget_wait.clamp(
            crate::admission::SIGNER_SHORT_WINDOW + Duration::from_secs(5),
            Duration::from_secs(3600),
        );
        self
    }

    fn renew_after(&self, unit: f64) -> Duration {
        let unit = if unit.is_finite() {
            unit.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let frac = (self.renew_fraction - self.jitter_fraction * unit).max(MIN_RENEW_FRACTION);
        self.max_age.mul_f64(frac.min(0.95))
    }

    fn backoff(&self, consecutive_failures: u32) -> Duration {
        self.backoff_initial
            .saturating_mul(1u32 << consecutive_failures.saturating_sub(1).min(16))
            .min(self.backoff_max)
    }
}

/// The admission expired and no replacement could be admitted within the bounded attempts. Terminal.
#[derive(Debug, Clone, thiserror::Error)]
#[error(
    "admission expired and could not be renewed after {attempts} attempt(s) in this window: {last}"
)]
pub struct AdmissionRenewalFailed {
    pub attempts: u32,
    pub last: String,
}

/// Follows the swap: keyframe requests always go to the CURRENT connection.
#[derive(Clone)]
pub struct RenewingKeyframeRequester(Arc<Mutex<MoqKeyframeRequester>>);

impl KeyframeRequester for RenewingKeyframeRequester {
    fn request_keyframe(&self) -> std::result::Result<(), RecoveryError> {
        self.0.lock().unwrap().request_keyframe()
    }
}

/// The final, repeatable outcome of a subscription (so a later `recv()` returns the same error).
#[derive(Clone)]
enum Terminal {
    Refused(RefusalReason),
    Retryable(u32, &'static str),
    RenewalFailed(AdmissionRenewalFailed),
    /// The caller cancelled (`SetupError::Cancelled`): not a transport loss.
    Cancelled,
    /// A local admission setup failure (terminal, nothing was sent).
    Setup(AdmissionSetupError),
    /// The publisher exceeded the viewer's receive limits (not retried).
    ReceiveLimit(&'static str),
    /// The publisher announced another namespace (not a transport loss).
    NamespaceNotOffered,
    /// The current connection ended cleanly (the publisher finished the track).
    CleanEnd,
    Other(String),
}

impl Terminal {
    fn from_error(e: &anyhow::Error) -> Self {
        if let Some(reason) = refusal_reason(e) {
            Terminal::Refused(reason)
        } else if let Some(r) = retryable_admission(e) {
            Terminal::Retryable(r.code, r.reason)
        } else if let Some(f) = e
            .chain()
            .find_map(|c| c.downcast_ref::<AdmissionRenewalFailed>())
        {
            Terminal::RenewalFailed(f.clone())
        } else if e
            .chain()
            .any(|c| c.downcast_ref::<SetupError>() == Some(&SetupError::Cancelled))
        {
            Terminal::Cancelled
        } else if let Some(setup) = admission_setup_error(e) {
            Terminal::Setup(setup)
        } else if let Some(l) = e
            .chain()
            .find_map(|c| c.downcast_ref::<ReceiveLimitExceeded>())
        {
            Terminal::ReceiveLimit(l.what)
        } else if is_namespace_not_offered(e) {
            Terminal::NamespaceNotOffered
        } else {
            Terminal::Other(format!("{e:#}"))
        }
    }

    fn to_error(&self) -> anyhow::Error {
        match self {
            Terminal::Refused(reason) => anyhow::Error::new(AdmissionRefused { reason: *reason }),
            Terminal::Retryable(code, reason) => {
                anyhow::Error::new(RetryableAdmission::new(*code, reason))
            }
            Terminal::RenewalFailed(f) => anyhow::Error::new(f.clone()),
            Terminal::Cancelled => anyhow::Error::new(SetupError::Cancelled),
            Terminal::Setup(e) => anyhow::Error::new(*e),
            Terminal::ReceiveLimit(what) => anyhow::Error::new(ReceiveLimitExceeded { what }),
            Terminal::NamespaceNotOffered => anyhow::Error::new(NamespaceNotOffered),
            Terminal::CleanEnd => anyhow::anyhow!("the subscription ended cleanly"),
            Terminal::Other(m) => anyhow::Error::new(TransportLost(m.clone())),
        }
    }
}

type Connect = Arc<dyn Fn() -> BoxFuture<'static, Result<MoqSubscription>> + Send + Sync>;
type Pending = Pin<Box<dyn std::future::Future<Output = Result<(MoqSubscription, Bytes)>> + Send>>;

/// A subscription that renews its admission before the publisher's maximum admission age.
pub struct RenewingSubscription {
    current: MoqSubscription,
    expiry_at: Instant,
    renew_at: Instant,
    connect: Connect,
    policy: RenewalPolicy,
    pending: Option<Pending>,
    attempts: VecDeque<Instant>,
    failures: u32,
    next_try: Instant,
    /// Earliest time the signer budget allows another attempt. Separate from `next_try` so that the
    /// reset at expiry cannot discard a budget wait.
    budget_until: Instant,
    last_error: Option<String>,
    total_attempts: u32,
    swaps: u32,
    /// Attempts made for the CURRENT connection's renewal cycle (reset at a swap): at most N, the
    /// last of them reserved for after its expiry.
    cycle_attempts: u32,
    /// The current connection was closed by the publisher at its expiry.
    expired: bool,
    terminal: Option<Terminal>,
    keyframes: Arc<Mutex<MoqKeyframeRequester>>,
}

fn unit() -> f64 {
    use std::hash::{BuildHasher, Hasher};
    let bits = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish();
    (bits >> 11) as f64 / (1u64 << 53) as f64
}

fn after(now: Instant, d: Duration) -> Instant {
    now.checked_add(d)
        .or_else(|| now.checked_add(MAX_ADMISSION_AGE))
        .unwrap_or(now)
}

impl RenewingSubscription {
    /// `connect` must create a NEW node, connect it, attach the viewer's `AdmissionIdentity`
    /// (a fresh signature per connection) and subscribe; it is called for the first connection and
    /// for every renewal. The first connection is established before this returns.
    pub async fn start<F>(connect: F, policy: RenewalPolicy) -> Result<Self>
    where
        F: Fn() -> BoxFuture<'static, Result<MoqSubscription>> + Send + Sync + 'static,
    {
        let policy = policy.validated();
        let connect: Connect = Arc::new(connect);
        let current = connect().await?;
        let now = Instant::now();
        let keyframes = Arc::new(Mutex::new(current.keyframe_requester()));
        Ok(Self {
            current,
            expiry_at: after(now, policy.max_age),
            renew_at: after(now, policy.renew_after(unit())),
            connect,
            policy,
            pending: None,
            attempts: VecDeque::new(),
            failures: 0,
            next_try: now,
            budget_until: now,
            last_error: None,
            total_attempts: 0,
            swaps: 0,
            cycle_attempts: 0,
            expired: false,
            terminal: None,
            keyframes,
        })
    }

    /// Replacement attempts started so far (diagnostics and tests).
    pub fn renewal_attempts(&self) -> u32 {
        self.total_attempts
    }

    /// Successful swaps to a replacement connection so far.
    pub fn swaps(&self) -> u32 {
        self.swaps
    }

    /// A keyframe requester that follows the swap.
    pub fn keyframe_requester(&self) -> RenewingKeyframeRequester {
        RenewingKeyframeRequester(self.keyframes.clone())
    }

    /// Statistics of the CURRENT connection (they restart at zero after a swap).
    pub fn stats(&self) -> SubscriptionStats {
        self.current.stats()
    }

    fn prune(&mut self, now: Instant) {
        while let Some(t) = self.attempts.front() {
            if now.duration_since(*t) >= self.policy.window {
                self.attempts.pop_front();
            } else {
                break;
            }
        }
    }

    /// Attempts allowed BEFORE expiry leave one in reserve for after it.
    fn pre_expiry_budget(&self) -> usize {
        self.policy.max_attempts_per_window as usize - 1
    }

    /// When the next replacement may start (`None` = no more attempts for now).
    fn next_attempt_at(&mut self, now: Instant) -> Option<Instant> {
        self.prune(now);
        if self.expired {
            // After expiry the whole budget (incl. the reserved attempt) may be used, counted from
            // the expiry itself so that no window arithmetic can turn it into endless retrying.
            return (self.cycle_attempts < self.policy.max_attempts_per_window)
                .then_some(self.next_try.max(self.budget_until).max(now));
        }
        if self.attempts.len() >= self.pre_expiry_budget()
            || self.cycle_attempts as usize >= self.pre_expiry_budget()
        {
            return None;
        }
        let at = self.renew_at.max(self.next_try).max(self.budget_until);
        (at < self.expiry_at).then_some(at)
    }

    fn start_attempt(&mut self, now: Instant) {
        self.attempts.push_back(now);
        self.total_attempts += 1;
        self.cycle_attempts += 1;
        let connect = self.connect.clone();
        let limit = self.policy.attempt_timeout;
        self.pending = Some(Box::pin(async move {
            let attempt = async {
                let mut sub = connect().await?;
                // Admitted AND flowing: only now may it replace the current connection.
                match sub.recv().await? {
                    Some(first) => Ok((sub, first)),
                    None => Err(anyhow::anyhow!(
                        "the replacement ended before delivering media"
                    )),
                }
            };
            match tokio::time::timeout(limit, attempt).await {
                Ok(r) => r,
                Err(_) => Err(anyhow::anyhow!(
                    "the replacement was not admitted and flowing within {limit:?}"
                )),
            }
        }));
    }

    fn note_failure(&mut self, err: &anyhow::Error, now: Instant) {
        self.failures += 1;
        let mut wait = self.policy.backoff(self.failures);
        if !self.expired {
            // Spread the remaining pre-expiry attempts over the time left.
            let left_attempts =
                self.pre_expiry_budget()
                    .saturating_sub(self.cycle_attempts as usize) as u32;
            if left_attempts > 0 {
                let remaining = self.expiry_at.saturating_duration_since(now);
                wait = wait.max(remaining / (left_attempts + 1));
            }
        }
        self.next_try = after(now, wait);
        self.last_error = Some(format!("{err:#}"));
        tracing::debug!(failures = self.failures, "admission renewal attempt failed");
    }

    fn swap(&mut self, new: MoqSubscription, now: Instant) {
        *self.keyframes.lock().unwrap() = new.keyframe_requester();
        // Dropping the old subscription closes its connection; the publisher unregisters it.
        self.current = new;
        self.expiry_at = after(now, self.policy.max_age);
        self.renew_at = after(now, self.policy.renew_after(unit()));
        self.failures = 0;
        self.last_error = None;
        self.expired = false;
        self.cycle_attempts = 0;
        self.swaps += 1;
    }

    fn fail(&mut self, e: anyhow::Error) -> anyhow::Error {
        self.pending = None;
        let t = Terminal::from_error(&e);
        let err = t.to_error();
        self.terminal = Some(t);
        err
    }

    fn renewal_failed(&mut self) -> anyhow::Error {
        let e = anyhow::Error::new(AdmissionRenewalFailed {
            attempts: self.total_attempts,
            last: self
                .last_error
                .clone()
                .unwrap_or_else(|| "attempt limit reached".into()),
        });
        self.fail(e)
    }
}

#[async_trait]
impl Subscription for RenewingSubscription {
    /// Cancel-safe: a replacement in flight lives in `self` and survives a dropped `recv()`.
    async fn recv(&mut self) -> Result<Option<Bytes>> {
        enum Ev {
            Pending(Result<(MoqSubscription, Bytes)>),
            Current(Result<Option<Bytes>>),
            Start,
        }
        loop {
            match &self.terminal {
                Some(Terminal::CleanEnd) => return Ok(None),
                Some(t) => return Err(t.to_error()),
                None => {}
            }
            let now = Instant::now();
            let trigger = if self.pending.is_none() {
                self.next_attempt_at(now)
            } else {
                None
            };
            if self.expired && self.pending.is_none() && trigger.is_none() {
                return Err(self.renewal_failed());
            }
            // Expired and the next attempt is further away than the budget wait we accept: fail
            // closed (clearly) instead of leaving the viewer dark for up to an hour.
            if self.expired && self.pending.is_none() {
                if let Some(t) = trigger {
                    if t.saturating_duration_since(now) > self.policy.max_budget_wait {
                        return Err(self.renewal_failed());
                    }
                }
            }
            let ev = {
                let this = &mut *self;
                let sleep = async {
                    match trigger {
                        Some(t) => tokio::time::sleep_until(t).await,
                        None => std::future::pending::<()>().await,
                    }
                };
                tokio::select! {
                    biased;
                    r = async { this.pending.as_mut().unwrap().await }, if this.pending.is_some() => Ev::Pending(r),
                    r = this.current.recv(), if !this.expired => Ev::Current(r),
                    _ = sleep => Ev::Start,
                }
            };
            match ev {
                Ev::Start => self.start_attempt(Instant::now()),
                Ev::Pending(res) => {
                    self.pending = None;
                    match res {
                        Ok((new, first)) => {
                            self.swap(new, Instant::now());
                            return Ok(Some(first));
                        }
                        // A REAL refusal (e.g. revoked) ends everything; never retried.
                        Err(e) if is_admission_refused(&e) => return Err(self.fail(e)),
                        // The signer budget was exhausted (the signer was NOT called): not a failed
                        // admission. Refund the attempt and wait for the budget, no failure count.
                        Err(e) if signer_budget_wait(&e).is_some() => {
                            let wait = signer_budget_wait(&e).unwrap_or_default();
                            self.attempts.pop_back();
                            self.total_attempts = self.total_attempts.saturating_sub(1);
                            self.cycle_attempts = self.cycle_attempts.saturating_sub(1);
                            self.budget_until = after(Instant::now(), wait);
                            self.last_error =
                                Some(format!("signer budget exhausted (retry after {wait:?})"));
                        }
                        // Anything else is a failed attempt and never harms a healthy current.
                        Err(e) => self.note_failure(&e, Instant::now()),
                    }
                }
                Ev::Current(Ok(Some(object))) => return Ok(Some(object)),
                Ev::Current(Ok(None)) => {
                    // Latched: the publisher finished the track; every later recv() says so too.
                    self.pending = None;
                    self.terminal = Some(Terminal::CleanEnd);
                    return Ok(None);
                }
                Ev::Current(Err(e)) => {
                    if retryable_admission_code(&e) == Some(ADMISSION_EXPIRED_CODE) {
                        // Expired: the reserved attempt (and what is left of the budget) now apply.
                        self.expired = true;
                        self.next_try = Instant::now();
                    } else {
                        return Err(self.fail(e));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    //! UNIT tests of the policy arithmetic (no network); behaviour is in `tests/nf_36b_age.rs`.
    use super::*;

    #[test]
    fn renewal_starts_before_expiry_with_bounded_jitter() {
        let p = RenewalPolicy::new(Duration::from_secs(900)).validated();
        for u in [0.0, 0.3, 0.999, f64::NAN, -1.0, 9.0] {
            let d = p.renew_after(u);
            assert!(
                d <= p.max_age.mul_f64(0.95) && d >= p.max_age.mul_f64(0.4),
                "{u}: {d:?}"
            );
        }
        assert!(p.renew_after(0.0) > p.renew_after(0.999));
    }

    #[test]
    fn backoff_doubles_and_is_capped() {
        let p = RenewalPolicy::new(Duration::from_secs(900)).validated();
        assert_eq!(p.backoff(1), Duration::from_millis(500));
        assert_eq!(p.backoff(2), Duration::from_secs(1));
        assert_eq!(p.backoff(3), Duration::from_secs(2));
        assert_eq!(p.backoff(100), Duration::from_secs(30));
    }

    #[test]
    fn validation_makes_zero_and_extreme_values_safe() {
        let mut p = RenewalPolicy::new(Duration::ZERO);
        p.window = Duration::ZERO;
        p.max_attempts_per_window = 0;
        p.backoff_initial = Duration::ZERO;
        p.backoff_max = Duration::ZERO;
        p.attempt_timeout = Duration::ZERO;
        p.renew_fraction = f64::NAN;
        p.jitter_fraction = f64::INFINITY;
        let v = p.validated();
        assert_eq!(v.max_age, MIN_ADMISSION_AGE);
        assert_eq!(v.window, MIN_ADMISSION_AGE);
        assert_eq!(v.max_attempts_per_window, 2);
        assert!(v.backoff_initial >= Duration::from_millis(50));
        assert!(v.backoff_max >= v.backoff_initial);
        assert!(v.attempt_timeout >= Duration::from_millis(100));
        assert!(v.renew_after(0.5) >= MIN_ADMISSION_AGE.mul_f64(0.4));
        let huge = RenewalPolicy::new(Duration::MAX).validated();
        assert_eq!(huge.max_age, MAX_ADMISSION_AGE);
        assert_eq!(huge.max_attempts_per_window, 4);
        // The worst possible attempt rate is bounded: N attempts per >= 200 ms window.
        assert!(v.max_attempts_per_window as f64 / v.window.as_secs_f64() <= 10.0 + 1e-9);
    }
}
