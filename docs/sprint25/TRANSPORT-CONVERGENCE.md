# Sprint 2.5 Transport Convergence Report: Bounded-Staleness Integration

- **Branch:** `fix/sprint25-bounded-staleness-integration` (based on Sprint 2 HEAD `64508d71b47f87fef64317ac9066e4241cfcf34c`)
- **Source Reference:** `origin/fix/realtime-bounded-staleness` (`468a6b193abd57ef0ace266ca0d6d636450398c1`; shared ancestor `8f70135f2534af34295e01cd7ab604fb2bbe4188`)
- **Pinned Dependency Invariant:** `Cargo.toml` and `Cargo.lock` untouched (`moq-transport 0.16.2`, `--locked` clean, zero `[patch.crates-io]` overrides).
- **Protected Artifacts:** Zero changes to Holochain DNA/WASM artifacts or `/home/sf/holochain-moq`.

---

## 1. Summary of Converged Changes

| File | Change |
| --- | --- |
| `crates/realtime/src/subscribe.rs` | Added `SUBSCRIPTION_QUEUE_AGE = 500 ms` ingress-time age eviction in `ObjectQueue::push()` (active once `has_read || dropped > 0`, preserving initial buffering for short streams and always keeping the newest object). Added additive `MoqSubscription::queue_bytes()` and `MoqSubscription::stale_dropped()`. Preserved sequential `forward_subgroups`. Added unit tests for age eviction and exact queue conservation. |
| `crates/realtime/src/lib.rs` | Re-exported `SUBSCRIPTION_QUEUE_AGE` alongside `SUBSCRIPTION_QUEUE_CAPACITY` and `SUBSCRIPTION_QUEUE_MAX_BYTES`. |
| `crates/realtime/tests/support/impaired_path.rs` | Unified Sprint 2's `ImpairedUdpProxy` additively with optional `ImpairmentConfig::downstream_bits_per_second: Option<f64>` pacing and `PathStats::max_queued_bytes`, keeping all `network_impairment.rs` tests unchanged. |
| `crates/realtime/tests/live_fanout.rs` | Added optional `MOQ_FANOUT_TRACE` / `MOQ_FANOUT_IMPAIRED` diagnostics via unified `ImpairedUdpProxy` without weakening any existing assertion. Added `slow_subscriber_clean_finish_after_stale_evictions_drains_and_conserves_accounting` and `impaired_slow_subscriber_stays_bounded_and_preserves_fast_peer_and_accounting`. |
| `crates/realtime/tests/admission.rs` | Added `slow_admitted_subscriber_cannot_bypass_revocation_on_reconnect` verifying that an admitted subscriber experiencing stale evictions is still immediately refused (`AdmissionRefused`, 0 media objects) if revoked before reconnecting. |
| `docs/SLOW-SUBSCRIBER-ANALYSIS.md` | Updated remediation and reproduction sections to reflect Sprint 2.5 convergence. |
| `patches/moq-transport-0.16.2-subgroup-cancellation.patch` | Preserved as an unapplied upstream backport reference (never applied to `Cargo.lock`). |

---

## 2. Pinned `moq-transport 0.16.2` `ServeError::Cancel` Limitation

On `fix/realtime-bounded-staleness` (`468a6b19`), `forward_subgroups` was experimentally modified to abandon (drop) a `SubgroupReader` after a 100 ms stall grace period when a newer subgroup became available. While harmless on zero-loss loopback, dropping an active `SubgroupReader` causes `moq-transport 0.16.2` (`src/session/subscriber.rs:1374,1386`) to receive `Err(ServeError::Cancel)` when delayed or retransmitted packets for that subgroup arrive, which `moq-transport 0.16.2` (and `0.16.4`) propagates as a **fatal session error** rather than cancelling only the abandoned unidirectional stream (`0/4` impaired-path passes on locked `0.16.2` vs `4/4` with the local backport).

Per Sprint 2 Gate A.1 Decision #3 and Sprint 2.5 Gate B Decision #1:
- **`ObjectQueue` ingress-time age eviction (`SUBSCRIPTION_QUEUE_AGE = 500 ms`) IS landed**, reducing the 500 Hz slow-subscriber sequence gap from `358–384` (723–912 ms) down to **`252` (`502–503 ms`)** with zero session teardowns.
- **`forward_subgroups` remains sequential** while `moq-transport 0.16.2` stays pinned in `Cargo.lock`, preserving impaired-path resilience across all 8 `network_impairment.rs` tests.
- **Unapplied upstream reference patch:** `patches/moq-transport-0.16.2-subgroup-cancellation.patch` documents the minimal 2-hunk upstream fix needed before early `SubgroupReader` abandonment can be enabled safely on lossy links.
- **Documented residual limitation:** Under extreme packet loss at 500 Hz (1 subgroup every 2 ms), sequential `forward_subgroups` can still experience transient QUIC PTO head-of-line delay (~300–600 ms) on a single lost subgroup until upstream `moq-transport` isolates subgroup cancellation from session health.

---

## 3. Accounting & Security Invariants Verified

1. **Transport-layer conservation (`MoqSubscription` / `ObjectQueue`):**
   - `objects_received == objects_delivered_by_recv + objects_dropped_overflow + queue_depth`
   - `stale_dropped <= objects_dropped_overflow`
   - `queue_depth <= SUBSCRIPTION_QUEUE_CAPACITY (256)` and `queue_bytes <= SUBSCRIPTION_QUEUE_MAX_BYTES (32 MiB)` (for multi-object queues).
   - `SubscriptionStats` struct layout is **unchanged** (zero breaking changes to `audio-adapt`, `video-adapt`, `av-reconnect`).
2. **Application-layer conservation (`EncodedVideoQueue` / `ViewerMediaSnapshot`):**
   - Sprint 2 invariant `objects_received == objects_forwarded + discards.total() + queue_depth` holds **unchanged** with zero extension to `ViewerDiscardCounters` (verified via `holochain-moq-app::tests::subscriber_discard_accounting_conserves_every_received_object`).
3. **Recovery & Admission / Revocation Security:**
   - `ObjectQueue` age evictions never close the session or trigger reconnect storms; keyframe recovery continues over the independent 50 ms rate-limited reverse control track.
   - `End::Refused` (`AdmissionRefused`) remains distinct from `TransportLost`; revoked slow subscribers cannot bypass revocation on reconnect (verified in `admission.rs`).

---

## 4. Verification Results (`--locked`, `CARGO_BUILD_JOBS=2`)

| Suite / Command | Result | Classification | Notes |
| --- | --- | --- | --- |
| `cargo test --locked -p holochain-moq-realtime` (lib + 13 integration binaries) | **87/87 PASS** | `PASS` | Zero warnings; includes `admission` (10/10), `live_fanout` (15/15), `network_impairment` (8/8), `namespace_ack` (1/1), `grouped_media` (6/6), `keyframe_requests` (4/4), `transport_stats` (5/5), `session_lifecycle` (3/3), `session_limit` (2/2), `retention` (1/1). |
| 5x repeat `live_fanout::a_persistently_slow_subscriber_stays_bounded_and_is_never_more_than_a_queue_stale` | **5/5 PASS** | `PASS` | Original `<= 256 + 100` bound intact. Observed maxima across all 5 runs: `max_gap = 252`, `max_age_ms = 502–503 ms`, `max_queue_depth = 250`, `max_queue_bytes = 8,500`. |
| `cargo test --locked -p holochain-moq-node --test reconnect` | **7/7 PASS** | `PASS` | Reconnect recovery, bounded exhaustion, shutdown, and per-session stats isolation verified. |
| `cargo test --locked -p holochain-moq-codec-av1 --test recovery_transport --test transport` | **9/9 PASS** | `PASS` | Includes deferred two-viewer startup test (validating `has_read` initial-buffer preservation) and slow-subscriber keyframe recovery (5/5 + 4/4). |
| `cargo test --locked -p holochain-moq-audio-transport --test audio_transport` | **10/10 PASS** | `PASS` | Opus transport slow-subscriber shedding, concealment, and clock isolation verified. |
| `cargo test --locked -p holochain-moq-app --lib subscriber_discard_accounting_conserves_every_received_object` | **1/1 PASS** | `PASS` | Sprint 2 `EncodedVideoQueue` conservation invariant verified unchanged. |
| Full Holochain E2E / hardware capture tests | — | `DEFERRED` | Out of scope for transport convergence and deferred to protect active Physical QA conductor and host swap. |
