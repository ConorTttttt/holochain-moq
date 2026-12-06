//! Viewer-side admission renewal: keep a private session flowing across the publisher's finite
//! MAXIMUM ADMISSION AGE (see `crate::admission`, "Maximum admission age").
//!
//! A proof is bound to ONE connection, so renewal is a NEW connection with a fresh proof, started
//! BEFORE the old one expires and swapped in only once it is admitted and has delivered its first
//! object (make-before-break); the old connection is then dropped, which closes it and releases
//! its publisher registration. The age is not the session lease and not a setup deadline.
//!
//! # Policy (all bounds finite)
//!
//! * start the replacement at `max_age * (renew_fraction - jitter_fraction * u)` after the current
//!   connection began (`u` uniform in `[0, 1)`), so many viewers do not renew in lockstep;
//! * at most `max_attempts_per_window` replacement attempts per `window` (successful ones count),
//!   consecutive failures back off exponentially from `backoff_initial` up to `backoff_max`;
//! * a failed attempt (signer failure, publisher overload, transport error) never disturbs the
//!   current connection, which keeps serving until the publisher really closes it at expiry;
//! * when the current connection expires (`0x4145`) with no replacement ready, ONE last attempt is
//!   made if the window allows; if that fails too the subscription fails closed with
//!   [`AdmissionRenewalFailed`] (terminal, clear message). No retry storm: the count is bounded;
//! * a terminal refusal (`0x4144`, e.g. revoked) from the current connection or from a replacement
//!   ends the subscription with that refusal: renewal never re-admits a revoked agent (the
//!   publisher re-checks the live policy at every registration);
//! * two connections of the SAME agent briefly coexist: this counts against the publisher's
//!   per-agent cap (`MAX_SESSIONS_PER_AGENT`, 8). One audio+video watch uses 2 slots, 4 while both
//!   of its connections overlap a renewal.
//!
//! The replacement's first object may repeat the latest object already delivered (the publisher
//! serves the newest group to a new subscriber); there is no gap beyond the replacement's own
//! connect time, because the old connection keeps delivering until the swap.

use crate::admission::{is_admission_refused, retryable_admission_code, ADMISSION_EXPIRED_CODE};
use crate::subscribe::MoqSubscription;
use crate::transport::Subscription;
use anyhow::Result;
use async_trait::async_trait;
use bytes::Bytes;
use futures::future::BoxFuture;
use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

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
    /// Replacement attempts per `window`, successful ones included (default 4).
    pub max_attempts_per_window: u32,
    /// The sliding window (default `max_age`).
    pub window: Duration,
    /// First backoff after a failed attempt (default 500 ms), doubling to `backoff_max`.
    pub backoff_initial: Duration,
    pub backoff_max: Duration,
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
        }
    }

    fn renew_after(&self, unit: f64) -> Duration {
        let unit = if unit.is_finite() {
            unit.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let frac = (self.renew_fraction - self.jitter_fraction * unit).max(0.05);
        self.max_age.mul_f64(frac.min(0.95))
    }

    fn backoff(&self, consecutive_failures: u32) -> Duration {
        self.backoff_initial
            .saturating_mul(1u32 << consecutive_failures.saturating_sub(1).min(16))
            .min(self.backoff_max)
    }
}

/// The admission expired and no replacement could be admitted within the bounded attempts. Terminal.
#[derive(Debug, thiserror::Error)]
#[error(
    "admission expired and could not be renewed after {attempts} attempt(s) in this window: {last}"
)]
pub struct AdmissionRenewalFailed {
    pub attempts: u32,
    pub last: String,
}

type Connect = Arc<dyn Fn() -> BoxFuture<'static, Result<MoqSubscription>> + Send + Sync>;
type Pending = Pin<Box<dyn std::future::Future<Output = Result<(MoqSubscription, Bytes)>> + Send>>;

/// A subscription that renews its admission before the publisher's maximum admission age.
pub struct RenewingSubscription {
    current: MoqSubscription,
    started: Instant,
    renew_at: Instant,
    connect: Connect,
    policy: RenewalPolicy,
    pending: Option<Pending>,
    attempts: VecDeque<Instant>,
    failures: u32,
    next_try: Instant,
    last_error: Option<String>,
    total_attempts: u32,
}

fn unit() -> f64 {
    use std::hash::{BuildHasher, Hasher};
    let bits = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish();
    (bits >> 11) as f64 / (1u64 << 53) as f64
}

impl RenewingSubscription {
    /// `connect` must create a NEW node, connect it, attach the viewer's `AdmissionIdentity`
    /// (a fresh signature per connection) and subscribe; it is called for the first connection and
    /// for every renewal. The first connection is established before this returns.
    pub async fn start<F>(connect: F, policy: RenewalPolicy) -> Result<Self>
    where
        F: Fn() -> BoxFuture<'static, Result<MoqSubscription>> + Send + Sync + 'static,
    {
        let connect: Connect = Arc::new(connect);
        let current = connect().await?;
        let now = Instant::now();
        Ok(Self {
            current,
            started: now,
            renew_at: now + policy.renew_after(unit()),
            connect,
            policy,
            pending: None,
            attempts: VecDeque::new(),
            failures: 0,
            next_try: now,
            last_error: None,
            total_attempts: 0,
        })
    }

    /// Replacement attempts started so far (diagnostics and tests).
    pub fn renewal_attempts(&self) -> u32 {
        self.total_attempts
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

    /// The earliest instant a new attempt may start (None = never within this window state).
    fn attempt_allowed_at(&mut self, now: Instant) -> Instant {
        self.prune(now);
        let mut at = self.renew_at.max(self.next_try);
        if self.attempts.len() as u32 >= self.policy.max_attempts_per_window {
            if let Some(oldest) = self.attempts.front() {
                at = at.max(*oldest + self.policy.window);
            }
        }
        at
    }

    fn start_attempt(&mut self, now: Instant) {
        self.attempts.push_back(now);
        self.total_attempts += 1;
        let connect = self.connect.clone();
        self.pending = Some(Box::pin(async move {
            let mut sub = connect().await?;
            // Admitted AND flowing: only now may it replace the current connection.
            match sub.recv().await? {
                Some(first) => Ok((sub, first)),
                None => Err(anyhow::anyhow!(
                    "the replacement ended before delivering media"
                )),
            }
        }));
    }

    fn note_failure(&mut self, err: &anyhow::Error, now: Instant) {
        self.failures += 1;
        self.next_try = now + self.policy.backoff(self.failures);
        self.last_error = Some(format!("{err:#}"));
        tracing::debug!(failures = self.failures, "admission renewal attempt failed");
    }

    fn swap(&mut self, new: MoqSubscription, now: Instant) {
        // Dropping the old subscription closes its connection; the publisher unregisters it.
        self.current = new;
        self.started = now;
        self.renew_at = now + self.policy.renew_after(unit());
        self.failures = 0;
        self.last_error = None;
    }
}

#[async_trait]
impl Subscription for RenewingSubscription {
    async fn recv(&mut self) -> Result<Option<Bytes>> {
        loop {
            let now = Instant::now();
            // When may the next replacement start?
            let trigger = if self.pending.is_none() {
                Some(self.attempt_allowed_at(now))
            } else {
                None
            };
            let sleep = async {
                match trigger {
                    Some(t) => tokio::time::sleep_until(t).await,
                    None => std::future::pending::<()>().await,
                }
            };
            enum Ev {
                Pending(Result<(MoqSubscription, Bytes)>),
                Current(Result<Option<Bytes>>),
                Start,
            }
            let ev = {
                let this = &mut *self;
                tokio::select! {
                    biased;
                    r = async { this.pending.as_mut().unwrap().await }, if this.pending.is_some() => Ev::Pending(r),
                    r = this.current.recv() => Ev::Current(r),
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
                        // Revocation (or any terminal refusal) wins: never retried.
                        Err(e) if is_admission_refused(&e) => return Err(e),
                        Err(e) => self.note_failure(&e, Instant::now()),
                    }
                }
                Ev::Current(Ok(Some(object))) => return Ok(Some(object)),
                Ev::Current(Ok(None)) => return Ok(None),
                Ev::Current(Err(e)) => {
                    if retryable_admission_code(&e) != Some(ADMISSION_EXPIRED_CODE) {
                        // Not an expiry: revoked, transport loss, ... is the caller's to handle.
                        return Err(e);
                    }
                    // The current connection expired. A replacement already in flight gets to finish.
                    if self.pending.is_none() {
                        let now = Instant::now();
                        self.prune(now);
                        if (self.attempts.len() as u32) < self.policy.max_attempts_per_window {
                            self.start_attempt(now);
                        }
                    }
                    let Some(pending) = self.pending.take() else {
                        return Err(anyhow::Error::new(AdmissionRenewalFailed {
                            attempts: self.total_attempts,
                            last: self
                                .last_error
                                .clone()
                                .unwrap_or_else(|| "attempt limit reached".into()),
                        }));
                    };
                    match pending.await {
                        Ok((new, first)) => {
                            self.swap(new, Instant::now());
                            return Ok(Some(first));
                        }
                        Err(e) if is_admission_refused(&e) => return Err(e),
                        Err(e) => {
                            return Err(anyhow::Error::new(AdmissionRenewalFailed {
                                attempts: self.total_attempts,
                                last: format!("{e:#}"),
                            }))
                        }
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
        let p = RenewalPolicy::new(Duration::from_secs(900));
        for u in [0.0, 0.3, 0.999, f64::NAN, -1.0, 9.0] {
            let d = p.renew_after(u);
            assert!(
                d <= p.max_age.mul_f64(0.95) && d >= p.max_age.mul_f64(0.65),
                "{u}: {d:?}"
            );
        }
        assert!(p.renew_after(0.0) > p.renew_after(0.999));
    }

    #[test]
    fn backoff_doubles_and_is_capped() {
        let p = RenewalPolicy::new(Duration::from_secs(900));
        assert_eq!(p.backoff(1), Duration::from_millis(500));
        assert_eq!(p.backoff(2), Duration::from_secs(1));
        assert_eq!(p.backoff(3), Duration::from_secs(2));
        assert_eq!(p.backoff(100), Duration::from_secs(30));
    }
}
