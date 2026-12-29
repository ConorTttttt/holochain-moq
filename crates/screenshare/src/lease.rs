//! Authenticated automatic session lease renewal (Sprint 2 — Agent 2).
//!
//! Keeps an active `Live` [`Session`] discoverable and joinable beyond its initial
//! `DEFAULT_SESSION_TTL` (30 minutes) by periodically republishing the same logical
//! `SessionId` with a monotonically advancing `expires_at` before the lease lapses.
//!
//! # Ownership & termination
//! - A [`LeaseRenewalTask`] has a single owner (the publisher background task in
//!   `crates/app`).
//! - On every publisher exit path (explicit Stop, capture failure, encoder failure,
//!   transport failure, backend shutdown, replacement share), the owner calls
//!   [`LeaseRenewalTask::cancel_and_join`] **before** calling `end_session`.
//! - Dropping [`LeaseRenewalTask`] also signals cancellation and aborts the task so
//!   no orphaned renewal task can outlive its publisher.
//! - Existing media connections are never touched by renewal attempts or failures.

use holochain_moq_node::{Clock, DirectoryError, RealtimeNode, SessionDirectory};
use holochain_moq_protocol::{Session, SessionId};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::oneshot;

/// Minimum session TTL for which default automatic renewal is enabled.
///
/// Realistic broadcasts (e.g. `DEFAULT_SESSION_TTL` = 30 min) always auto-renew.
/// Very short test TTLs (such as 1 ms or 1 s used by expiry-regression tests) do
/// not auto-renew unless an explicit [`LeasePolicy`] is supplied.
pub const MIN_AUTO_RENEW_TTL: Duration = Duration::from_secs(30);

/// Default minimum spacing between consecutive successful renewals in production.
pub const DEFAULT_MIN_RENEW_INTERVAL: Duration = Duration::from_secs(10);

/// Default initial retry backoff after a transient directory failure.
pub const DEFAULT_RETRY_INITIAL_BACKOFF: Duration = Duration::from_secs(5);

/// Default maximum retry backoff cap.
pub const DEFAULT_RETRY_MAX_BACKOFF: Duration = Duration::from_secs(60);

/// Default maximum consecutive renewal failures before transitioning to [`LeaseState::Failed`].
pub const DEFAULT_MAX_CONSECUTIVE_FAILURES: u32 = 5;

/// Default per-attempt directory publish timeout.
pub const DEFAULT_RENEW_TIMEOUT: Duration = Duration::from_secs(10);

/// Callback invoked on lease lifecycle transitions (`share.lease_renewed`,
/// `share.lease_renewal_failed`). Observational only; never carries sensitive data.
pub type LeaseEventHook = Arc<dyn Fn(&'static str, Option<String>) + Send + Sync>;

/// No-op [`LeaseEventHook`].
pub fn no_lease_hook() -> LeaseEventHook {
    Arc::new(|_, _| {})
}

/// Configuration for automatic session lease renewal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeasePolicy {
    /// Duration added to `now` on each renewal to compute the new `expires_at`.
    pub ttl: Duration,
    /// How far ahead of `expires_at` to begin renewing. Must be strictly less than `ttl`.
    pub renew_before_expiry: Duration,
    /// Minimum spacing between renewal attempts to prevent excessive directory traffic.
    pub min_renew_interval: Duration,
    /// Initial backoff after a transient directory failure.
    pub retry_initial_backoff: Duration,
    /// Maximum backoff cap for retries.
    pub retry_max_backoff: Duration,
    /// Bounded retry count before marking the lease [`LeaseState::Failed`] and stopping retries.
    pub max_consecutive_failures: u32,
    /// Per-attempt timeout for `SessionDirectory::publish_session`.
    pub renew_timeout: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeasePolicyError {
    ZeroTtl,
    RenewMarginNotLessThanTtl,
    ZeroRetryLimit,
    ZeroTimeout,
}

impl std::fmt::Display for LeasePolicyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ZeroTtl => write!(f, "lease TTL must be greater than zero"),
            Self::RenewMarginNotLessThanTtl => {
                write!(f, "renew_before_expiry must be strictly less than lease TTL")
            }
            Self::ZeroRetryLimit => write!(f, "max_consecutive_failures must be at least 1"),
            Self::ZeroTimeout => write!(f, "renew_timeout must be greater than zero"),
        }
    }
}

impl std::error::Error for LeasePolicyError {}

impl LeasePolicy {
    /// Validate policy invariants.
    pub fn validate(&self) -> Result<(), LeasePolicyError> {
        if self.ttl.is_zero() {
            return Err(LeasePolicyError::ZeroTtl);
        }
        if self.renew_before_expiry >= self.ttl {
            return Err(LeasePolicyError::RenewMarginNotLessThanTtl);
        }
        if self.max_consecutive_failures == 0 {
            return Err(LeasePolicyError::ZeroRetryLimit);
        }
        if self.renew_timeout.is_zero() {
            return Err(LeasePolicyError::ZeroTimeout);
        }
        Ok(())
    }

    /// Derive the default production renewal policy for `ttl`.
    ///
    /// Returns `None` when `ttl < MIN_AUTO_RENEW_TTL` so tiny test leases do not
    /// spam the directory or defeat short-TTL expiry tests. For `DEFAULT_SESSION_TTL`
    /// (30 min), renews 10 minutes before expiry (every ~20 min, 3 writes/hour).
    pub fn for_ttl(ttl: Duration) -> Option<Self> {
        if ttl < MIN_AUTO_RENEW_TTL {
            return None;
        }
        let renew_before_expiry = ttl / 3;
        let min_renew_interval = DEFAULT_MIN_RENEW_INTERVAL.min(ttl - renew_before_expiry);
        Some(Self {
            ttl,
            renew_before_expiry,
            min_renew_interval,
            retry_initial_backoff: DEFAULT_RETRY_INITIAL_BACKOFF,
            retry_max_backoff: DEFAULT_RETRY_MAX_BACKOFF,
            max_consecutive_failures: DEFAULT_MAX_CONSECUTIVE_FAILURES,
            renew_timeout: DEFAULT_RENEW_TIMEOUT,
        })
    }

    /// Construct a validated custom policy (e.g. accelerated leases for deterministic tests).
    pub fn new(
        ttl: Duration,
        renew_before_expiry: Duration,
        min_renew_interval: Duration,
        retry_initial_backoff: Duration,
        retry_max_backoff: Duration,
        max_consecutive_failures: u32,
        renew_timeout: Duration,
    ) -> Result<Self, LeasePolicyError> {
        let policy = Self {
            ttl,
            renew_before_expiry,
            min_renew_interval,
            retry_initial_backoff,
            retry_max_backoff,
            max_consecutive_failures,
            renew_timeout,
        };
        policy.validate()?;
        Ok(policy)
    }

    /// Bounded exponential backoff for 1-based failure attempt `attempt`.
    pub fn backoff_for_attempt(&self, attempt: u32) -> Duration {
        if self.retry_initial_backoff.is_zero() {
            return Duration::ZERO;
        }
        let shift = attempt.saturating_sub(1).min(16);
        let mult = 1u32 << shift;
        let scaled = self.retry_initial_backoff.saturating_mul(mult);
        if self.retry_max_backoff.is_zero() {
            scaled
        } else {
            scaled.min(self.retry_max_backoff)
        }
    }
}

/// Coarse operational state of an active share's lease renewal loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaseState {
    Active,
    Renewing,
    Retrying,
    Failed,
    Cancelled,
    Expired,
}

impl LeaseState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Renewing => "renewing",
            Self::Retrying => "retrying",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Expired => "expired",
        }
    }
}

/// Read-only, non-sensitive snapshot of a session's lease renewal status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeaseStatus {
    pub state: LeaseState,
    pub session_id: SessionId,
    pub created_at_ms: i64,
    pub expires_at_ms: i64,
    pub last_renewed_at_ms: Option<i64>,
    pub renewal_count: u64,
    pub consecutive_failures: u32,
    pub last_error: Option<String>,
}

impl LeaseStatus {
    pub fn initial(session: &Session) -> Self {
        Self {
            state: LeaseState::Active,
            session_id: session.session_id,
            created_at_ms: session.created_at,
            expires_at_ms: session.expires_at,
            last_renewed_at_ms: None,
            renewal_count: 0,
            consecutive_failures: 0,
            last_error: None,
        }
    }

    /// Remaining lease lifetime in milliseconds at `now_ms`, clamped to `0`.
    pub fn remaining_ms(&self, now_ms: i64) -> i64 {
        self.expires_at_ms.saturating_sub(now_ms).max(0)
    }
}

struct LeaseInner {
    status: LeaseStatus,
    session: Session,
}

/// Cheaply cloneable read-only handle onto a running lease renewal loop.
#[derive(Clone)]
pub struct LeaseHandle {
    inner: Arc<Mutex<LeaseInner>>,
}

impl LeaseHandle {
    pub fn new(session: Session) -> Self {
        let status = LeaseStatus::initial(&session);
        Self {
            inner: Arc::new(Mutex::new(LeaseInner { status, session })),
        }
    }

    pub fn status(&self) -> LeaseStatus {
        self.inner.lock().unwrap().status.clone()
    }

    pub fn session(&self) -> Session {
        self.inner.lock().unwrap().session.clone()
    }

    fn set_state(&self, state: LeaseState) {
        self.inner.lock().unwrap().status.state = state;
    }

    fn record_success(&self, renewed: Session, now_ms: i64) -> u64 {
        let mut inner = self.inner.lock().unwrap();
        inner.status.state = LeaseState::Active;
        inner.status.expires_at_ms = renewed.expires_at;
        inner.status.last_renewed_at_ms = Some(now_ms);
        inner.status.renewal_count += 1;
        inner.status.consecutive_failures = 0;
        inner.status.last_error = None;
        inner.session = renewed;
        inner.status.renewal_count
    }

    fn record_failure(&self, err_kind: &'static str, permanent: bool) -> u32 {
        let mut inner = self.inner.lock().unwrap();
        inner.status.consecutive_failures += 1;
        inner.status.last_error = Some(err_kind.to_string());
        inner.status.state = if permanent {
            LeaseState::Failed
        } else {
            LeaseState::Retrying
        };
        inner.status.consecutive_failures
    }
}

fn classify_directory_error(err: &DirectoryError) -> &'static str {
    match err {
        DirectoryError::BackendConnectionFailed(_) => "directory_connection_failed",
        DirectoryError::ZomeCallFailed { .. } => "directory_call_failed",
        DirectoryError::InvalidResponse { .. } => "directory_invalid_response",
        DirectoryError::SessionAuthorMismatch { .. } => "session_author_mismatch",
        DirectoryError::InvalidSession(_) => "invalid_session",
        _ => "directory_error",
    }
}

/// Owned handle to a background session lease renewal task.
///
/// The publisher task owns this handle and calls [`Self::cancel_and_join`] before
/// publishing `SessionState::Ended`. Dropping this handle also cancels and aborts
/// the task as a safety net.
pub struct LeaseRenewalTask {
    cancel: Option<oneshot::Sender<()>>,
    handle: LeaseHandle,
    task: Option<tokio::task::JoinHandle<Session>>,
}

impl LeaseRenewalTask {
    /// Spawn a background lease renewal loop for `initial_session`.
    pub fn spawn<D: SessionDirectory + Send + Sync + 'static>(
        node: Arc<RealtimeNode<D>>,
        initial_session: Session,
        policy: LeasePolicy,
        clock: Clock,
        on_event: LeaseEventHook,
    ) -> Self {
        let handle = LeaseHandle::new(initial_session.clone());
        let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
        let handle_task = handle.clone();
        let task = tokio::spawn(run_renewal_loop(
            node,
            initial_session,
            policy,
            clock,
            handle_task,
            on_event,
            cancel_rx,
        ));
        Self {
            cancel: Some(cancel_tx),
            handle,
            task: Some(task),
        }
    }

    /// Read-only status/session handle.
    pub fn handle(&self) -> LeaseHandle {
        self.handle.clone()
    }

    /// Cancel the renewal loop and wait for it to stop, returning the latest
    /// successfully published [`Session`].
    pub async fn cancel_and_join(mut self) -> Session {
        if let Some(tx) = self.cancel.take() {
            let _ = tx.send(());
        }
        let session = match self.task.take() {
            Some(join) => match join.await {
                Ok(s) => s,
                Err(_) => self.handle.session(),
            },
            None => self.handle.session(),
        };
        let current_state = self.handle.status().state;
        if current_state != LeaseState::Failed && current_state != LeaseState::Expired {
            self.handle.set_state(LeaseState::Cancelled);
        }
        session
    }
}

impl Drop for LeaseRenewalTask {
    fn drop(&mut self) {
        if let Some(tx) = self.cancel.take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

async fn run_renewal_loop<D: SessionDirectory + Send + Sync + 'static>(
    node: Arc<RealtimeNode<D>>,
    mut current: Session,
    policy: LeasePolicy,
    clock: Clock,
    handle: LeaseHandle,
    on_event: LeaseEventHook,
    mut cancel_rx: oneshot::Receiver<()>,
) -> Session {
    if policy.validate().is_err() || !current.is_live() {
        handle.set_state(LeaseState::Failed);
        return current;
    }

    let ttl_ms = i64::try_from(policy.ttl.as_millis()).unwrap_or(i64::MAX);
    let margin_ms = i64::try_from(policy.renew_before_expiry.as_millis()).unwrap_or(0);
    let min_interval_ms = i64::try_from(policy.min_renew_interval.as_millis()).unwrap_or(0);
    let mut consecutive_failures: u32 = 0;

    loop {
        let now = clock();
        let target_ms = current.expires_at.saturating_sub(margin_ms);
        let wait_ms = if consecutive_failures == 0 {
            let until_target = target_ms.saturating_sub(now);
            if until_target > 0 {
                until_target as u64
            } else {
                0
            }
        } else {
            0
        };

        if wait_ms > 0 {
            tokio::select! {
                biased;
                _ = &mut cancel_rx => {
                    handle.set_state(LeaseState::Cancelled);
                    return current;
                }
                _ = tokio::time::sleep(Duration::from_millis(wait_ms)) => {}
            }
        }

        // Re-check cancellation before issuing a directory write.
        if cancel_rx.try_recv().is_ok() {
            handle.set_state(LeaseState::Cancelled);
            return current;
        }

        let attempt_now = clock();
        let proposed_expiry = attempt_now
            .saturating_add(ttl_ms)
            .max(current.expires_at.saturating_add(1));

        let candidate = match current.renew(proposed_expiry) {
            Ok(s) => s,
            Err(_) => {
                handle.record_failure("invalid_renewal_expiry", true);
                on_event("share.lease_renewal_failed", Some("attempt=1 permanent".into()));
                return current;
            }
        };

        handle.set_state(LeaseState::Renewing);
        let publish_fut = tokio::time::timeout(
            policy.renew_timeout,
            node.directory().publish_session(candidate.clone()),
        );

        let outcome = tokio::select! {
            biased;
            _ = &mut cancel_rx => {
                handle.set_state(LeaseState::Cancelled);
                return current;
            }
            res = publish_fut => res,
        };

        match outcome {
            Ok(Ok(())) => {
                consecutive_failures = 0;
                let done_now = clock();
                let count = handle.record_success(candidate.clone(), done_now);
                current = candidate;
                on_event(
                    "share.lease_renewed",
                    Some(format!("count={count} expires_at={}", current.expires_at)),
                );
                // Enforce minimum interval floor to prevent excessive directory traffic.
                if min_interval_ms > 0 {
                    let next_target = current.expires_at.saturating_sub(margin_ms);
                    let natural_wait = next_target.saturating_sub(done_now);
                    if natural_wait < min_interval_ms {
                        let pad = (min_interval_ms - natural_wait) as u64;
                        tokio::select! {
                            biased;
                            _ = &mut cancel_rx => {
                                handle.set_state(LeaseState::Cancelled);
                                return current;
                            }
                            _ = tokio::time::sleep(Duration::from_millis(pad)) => {}
                        }
                    }
                }
            }
            Ok(Err(dir_err)) => {
                let err_kind = classify_directory_error(&dir_err);
                consecutive_failures += 1;
                let permanent = consecutive_failures >= policy.max_consecutive_failures;
                handle.record_failure(err_kind, permanent);
                on_event(
                    "share.lease_renewal_failed",
                    Some(format!(
                        "attempt={consecutive_failures} {}",
                        if permanent { "permanent" } else { "retrying" }
                    )),
                );
                tracing::warn!(
                    session_id = %current.session_id,
                    attempt = consecutive_failures,
                    permanent,
                    error = %dir_err,
                    "session lease renewal failed"
                );
                if permanent {
                    return current;
                }
                let backoff = policy.backoff_for_attempt(consecutive_failures);
                tokio::select! {
                    biased;
                    _ = &mut cancel_rx => {
                        handle.set_state(LeaseState::Cancelled);
                        return current;
                    }
                    _ = tokio::time::sleep(backoff) => {}
                }
            }
            Err(_elapsed) => {
                consecutive_failures += 1;
                let permanent = consecutive_failures >= policy.max_consecutive_failures;
                handle.record_failure("directory_timeout", permanent);
                on_event(
                    "share.lease_renewal_failed",
                    Some(format!(
                        "attempt={consecutive_failures} {}",
                        if permanent { "permanent" } else { "retrying" }
                    )),
                );
                tracing::warn!(
                    session_id = %current.session_id,
                    attempt = consecutive_failures,
                    permanent,
                    "session lease renewal timed out"
                );
                if permanent {
                    return current;
                }
                let backoff = policy.backoff_for_attempt(consecutive_failures);
                tokio::select! {
                    biased;
                    _ = &mut cancel_rx => {
                        handle.set_state(LeaseState::Cancelled);
                        return current;
                    }
                    _ = tokio::time::sleep(backoff) => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_policy_enables_renewal_for_30_min_ttl_and_skips_tiny_test_ttls() {
        assert!(LeasePolicy::for_ttl(Duration::from_millis(1)).is_none());
        assert!(LeasePolicy::for_ttl(Duration::from_secs(1)).is_none());
        let p = LeasePolicy::for_ttl(Duration::from_secs(30 * 60)).unwrap();
        assert_eq!(p.ttl, Duration::from_secs(1800));
        assert_eq!(p.renew_before_expiry, Duration::from_secs(600));
        assert!(p.validate().is_ok());
    }

    #[test]
    fn policy_validation_rejects_invalid_parameters() {
        assert_eq!(
            LeasePolicy::new(
                Duration::ZERO,
                Duration::ZERO,
                Duration::ZERO,
                Duration::from_millis(10),
                Duration::from_millis(50),
                3,
                Duration::from_secs(1),
            ),
            Err(LeasePolicyError::ZeroTtl)
        );
        assert_eq!(
            LeasePolicy::new(
                Duration::from_secs(10),
                Duration::from_secs(10),
                Duration::ZERO,
                Duration::from_millis(10),
                Duration::from_millis(50),
                3,
                Duration::from_secs(1),
            ),
            Err(LeasePolicyError::RenewMarginNotLessThanTtl)
        );
        assert_eq!(
            LeasePolicy::new(
                Duration::from_secs(10),
                Duration::from_secs(3),
                Duration::ZERO,
                Duration::from_millis(10),
                Duration::from_millis(50),
                0,
                Duration::from_secs(1),
            ),
            Err(LeasePolicyError::ZeroRetryLimit)
        );
    }

    #[test]
    fn exponential_backoff_is_bounded() {
        let p = LeasePolicy::new(
            Duration::from_secs(60),
            Duration::from_secs(20),
            Duration::from_secs(5),
            Duration::from_millis(100),
            Duration::from_millis(350),
            5,
            Duration::from_secs(2),
        )
        .unwrap();
        assert_eq!(p.backoff_for_attempt(1), Duration::from_millis(100));
        assert_eq!(p.backoff_for_attempt(2), Duration::from_millis(200));
        assert_eq!(p.backoff_for_attempt(3), Duration::from_millis(350));
        assert_eq!(p.backoff_for_attempt(10), Duration::from_millis(350));
    }
}
