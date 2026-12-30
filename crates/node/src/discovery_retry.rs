//! Bounded, cancellable retry/backoff for control-plane discovery lookups.
//!
//! In a multi-conductor Holochain DHT, a newly announced session or endpoint
//! advertisement may take a short interval to propagate across gossip peers,
//! and transient conductor/DHT calls can fail momentarily. This module bounds
//! retries strictly in count and delay, distinguishes retryable transient
//! failures from terminal outcomes (`Ended`, `Expired`, `Unauthorized`), and
//! cancels immediately when the caller's `cancel` future resolves.

use std::future::Future;
use std::time::Duration;
use thiserror::Error;

/// Bounded retry/backoff policy for discovery lookups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiscoveryRetryPolicy {
    /// Total attempts including the initial try (clamped to at least 1).
    pub max_attempts: u32,
    /// Backoff before attempt 2; doubles on each subsequent attempt.
    pub initial_delay: Duration,
    /// Upper bound on delay between attempts.
    pub max_delay: Duration,
}

impl Default for DiscoveryRetryPolicy {
    /// 4 attempts with 150ms -> 300ms -> 600ms backoff (~1.05s total),
    /// absorbing short DHT gossip propagation lag without unbounded polling.
    fn default() -> Self {
        Self {
            max_attempts: 4,
            initial_delay: Duration::from_millis(150),
            max_delay: Duration::from_secs(1),
        }
    }
}

impl DiscoveryRetryPolicy {
    /// Single-shot lookup (no retries).
    pub const fn none() -> Self {
        Self {
            max_attempts: 1,
            initial_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
        }
    }

    /// For joining a session the viewer picked from the live list: 18 attempts, at most a second
    /// apart (about 15s in total). A session's own record is a separate DHT lookup from the list,
    /// so on a slow network it can arrive several seconds after the listing did.
    pub const fn joining() -> Self {
        Self {
            max_attempts: 18,
            initial_delay: Duration::from_millis(150),
            max_delay: Duration::from_secs(1),
        }
    }

    /// Wait before `attempt` (1-based): zero before attempt 1, then exponential
    /// backoff capped at `max_delay`.
    pub fn delay_before(&self, attempt: u32) -> Duration {
        if attempt <= 1 {
            return Duration::ZERO;
        }
        let doublings = (attempt - 2).min(31);
        self.initial_delay
            .saturating_mul(1u32 << doublings)
            .min(self.max_delay)
    }
}

/// Outcome of a bounded, cancellable discovery retry loop.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum DiscoveryRetryError<E> {
    /// A non-retryable error occurred (e.g. `Ended`, `Expired`, `Unauthorized`).
    #[error("{0}")]
    Terminal(E),
    /// All retryable attempts were exhausted without success.
    #[error("discovery failed after {attempts} attempt(s): {last}")]
    Exhausted { attempts: u32, last: E },
    /// The caller cancelled the lookup before it completed.
    #[error("discovery cancelled")]
    Cancelled,
}

impl<E> DiscoveryRetryError<E> {
    /// Extract the underlying error if this was not cancelled.
    pub fn into_inner(self) -> Option<E> {
        match self {
            Self::Terminal(e) | Self::Exhausted { last: e, .. } => Some(e),
            Self::Cancelled => None,
        }
    }
}

/// Run `op` up to `policy.max_attempts` times while `is_retryable(&err)` holds,
/// cancelling promptly if `cancel` resolves during backoff or an in-flight call.
pub async fn retry_discovery<T, E, F, Fut, C>(
    policy: DiscoveryRetryPolicy,
    cancel: C,
    is_retryable: impl Fn(&E) -> bool,
    mut op: F,
) -> Result<T, DiscoveryRetryError<E>>
where
    F: FnMut(u32) -> Fut,
    Fut: Future<Output = Result<T, E>>,
    C: Future<Output = ()>,
{
    tokio::pin!(cancel);
    let max_attempts = policy.max_attempts.max(1);
    for attempt in 1..=max_attempts {
        let delay = policy.delay_before(attempt);
        if !delay.is_zero() {
            tokio::select! {
                biased;
                _ = &mut cancel => return Err(DiscoveryRetryError::Cancelled),
                _ = tokio::time::sleep(delay) => {}
            }
        }
        let outcome = tokio::select! {
            biased;
            _ = &mut cancel => return Err(DiscoveryRetryError::Cancelled),
            res = op(attempt) => res,
        };
        match outcome {
            Ok(value) => return Ok(value),
            Err(err) => {
                if !is_retryable(&err) {
                    return Err(DiscoveryRetryError::Terminal(err));
                }
                if attempt == max_attempts {
                    return Err(DiscoveryRetryError::Exhausted {
                        attempts: max_attempts,
                        last: err,
                    });
                }
            }
        }
    }
    unreachable!("max_attempts is clamped to >= 1")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicU32, Ordering},
        Arc,
    };

    #[test]
    fn delay_grows_exponentially_and_caps() {
        let p = DiscoveryRetryPolicy {
            max_attempts: 5,
            initial_delay: Duration::from_millis(150),
            max_delay: Duration::from_millis(500),
        };
        let delays: Vec<u128> = (1..=5).map(|a| p.delay_before(a).as_millis()).collect();
        assert_eq!(delays, [0, 150, 300, 500, 500]);
    }

    #[test]
    fn joining_waits_about_fifteen_seconds_and_no_longer() {
        let p = DiscoveryRetryPolicy::joining();
        let total: Duration = (1..=p.max_attempts).map(|a| p.delay_before(a)).sum();
        assert_eq!(total, Duration::from_millis(15_050));
    }

    #[tokio::test(start_paused = true)]
    async fn transient_dht_propagation_delay_recovers_within_bounds() {
        let calls = Arc::new(AtomicU32::new(0));
        let calls_ref = calls.clone();
        let res = retry_discovery(
            DiscoveryRetryPolicy::default(),
            std::future::pending(),
            |e: &&str| *e == "not_found",
            move |_| {
                let c = calls_ref.clone();
                async move {
                    let n = c.fetch_add(1, Ordering::SeqCst) + 1;
                    if n < 3 {
                        Err("not_found")
                    } else {
                        Ok("session-found")
                    }
                }
            },
        )
        .await;
        assert_eq!(res, Ok("session-found"));
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn terminal_errors_never_retry() {
        let calls = Arc::new(AtomicU32::new(0));
        let calls_ref = calls.clone();
        let res: Result<(), _> = retry_discovery(
            DiscoveryRetryPolicy::default(),
            std::future::pending(),
            |e: &&str| *e == "transient",
            move |_| {
                let c = calls_ref.clone();
                async move {
                    c.fetch_add(1, Ordering::SeqCst);
                    Err("expired")
                }
            },
        )
        .await;
        assert_eq!(res, Err(DiscoveryRetryError::Terminal("expired")));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn retryable_errors_exhaust_at_max_attempts() {
        let calls = Arc::new(AtomicU32::new(0));
        let calls_ref = calls.clone();
        let res: Result<(), _> = retry_discovery(
            DiscoveryRetryPolicy {
                max_attempts: 3,
                initial_delay: Duration::from_millis(50),
                max_delay: Duration::from_millis(200),
            },
            std::future::pending(),
            |_: &&str| true,
            move |_| {
                let c = calls_ref.clone();
                async move {
                    c.fetch_add(1, Ordering::SeqCst);
                    Err("backend_down")
                }
            },
        )
        .await;
        assert_eq!(
            res,
            Err(DiscoveryRetryError::Exhausted {
                attempts: 3,
                last: "backend_down",
            })
        );
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn cancellation_aborts_backoff_immediately() {
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let calls = Arc::new(AtomicU32::new(0));
        let calls_ref = calls.clone();
        let task = tokio::spawn(async move {
            retry_discovery(
                DiscoveryRetryPolicy {
                    max_attempts: 5,
                    initial_delay: Duration::from_secs(10),
                    max_delay: Duration::from_secs(10),
                },
                async move {
                    let _ = rx.await;
                },
                |_: &&str| true,
                move |_| {
                    let c = calls_ref.clone();
                    async move {
                        c.fetch_add(1, Ordering::SeqCst);
                        Err::<(), _>("transient")
                    }
                },
            )
            .await
        });
        tokio::task::yield_now().await;
        let _ = tx.send(());
        let res = task.await.unwrap();
        assert_eq!(res, Err(DiscoveryRetryError::Cancelled));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
