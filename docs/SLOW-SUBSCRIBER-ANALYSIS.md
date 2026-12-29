# Slow-Subscriber End-to-End Staleness Analysis (Task 5)

## 1. Observed Failure

Test: `crates/realtime/tests/live_fanout.rs::a_persistently_slow_subscriber_stays_bounded_and_is_never_more_than_a_queue_stale`

- **Test parameters:** `Source::start("sustained-slow", 2, None)` (500 subgroups/sec = 1 new MoQ subgroup / QUIC unidirectional stream every `2 ms`), slow subscriber reads 1 frame per `100 ms`, assertion bound: `generated_now - seq <= SUBSCRIPTION_QUEUE_CAPACITY (256) + 100 = 356`.
- **Reproduced baseline results (unchanged `fba4ccf`):**
  - Parallel test run: `seq = 43`, `generated_now = 427` -> total staleness = `384` (+28 over bound).
  - Single-threaded test run (`--test-threads=1`): `seq = 593`, `generated_now = 951` -> total staleness = `358` (+2 over bound).

## 2. Layer-by-Layer Staleness Decomposition

Total delivered-frame staleness (`generated_now - delivered_seq`) decomposes into four distinct stages:

| Stage | Mechanism | Bound / Behavior |
|---|---|---|
| **1. Publisher generation -> MoQ write** | `src.generated.fetch_add(1)` runs before `publication.send()` and `moq-transport`'s per-session serve task | Unbounded by `ObjectQueue`; at 500 Hz, 10–30 ms of Tokio scheduling jitter adds 5–15 objects |
| **2. Quinn QUIC in-flight streams** | `MoqLivePublication::send` opens 1 MoQ subgroup (1 QUIC unidirectional stream) per object. Quinn's default `max_concurrent_uni_streams` is **100** | Up to **100** concurrent QUIC streams in flight across loopback UDP + Quinn receive buffers |
| **3. `moq-transport` `SubgroupsReader`** | `moq-transport 0.16.2` retains only `state.latest_subgroup_reader` (1 subgroup), so `SubgroupsReader` itself holds at most 1 subgroup | **1** subgroup, *except* `forward_subgroups` awaits `subgroup_reader.read_next().await` until stream FIN before polling `subgroups_reader.next()` |
| **4. Application `ObjectQueue`** | `crates/realtime/src/subscribe.rs::ObjectQueue` (`VecDeque`, drop-oldest on `push`) | Strictly bounded to **256** objects (`SUBSCRIPTION_QUEUE_CAPACITY`) and **32 MiB** (`SUBSCRIPTION_QUEUE_MAX_BYTES`) |

### Quantitative Conclusion

`app_queue_depth (<= 256)` + `quinn_uni_stream_window (<= 100)` + `publisher_scheduling_jitter (2–28)` = **358–384 objects** at 500 subgroups/sec.

This is **not** a harmless test-only quirk and **not** an `ObjectQueue` leak: it demonstrates that end-to-end subscriber staleness is the **sum** of the application queue (`256`) PLUS the QUIC/MoQ transport's in-flight stream window (`~100`). Under sustained high object rates, a slow subscriber can experience staleness exceeding `SUBSCRIPTION_QUEUE_CAPACITY` by the full QUIC unidirectional stream concurrency window.

## 3. Converged Remediation (Sprint 2.5: `fix/sprint25-bounded-staleness-integration`)

Without weakening any `live_fanout.rs` assertion or changing the media wire format or `Cargo.lock`:

1. **Bounded ingress-time age eviction in `ObjectQueue` (`crates/realtime/src/subscribe.rs`):**
   - Keep the existing object-count (`SUBSCRIPTION_QUEUE_CAPACITY = 256`) and byte (`SUBSCRIPTION_QUEUE_MAX_BYTES = 32 MiB`) caps.
   - Add `SUBSCRIPTION_QUEUE_AGE = 500 ms`: once live reads have started (`has_read`) or the initial backlog has overflowed (`dropped > 0`), `ObjectQueue::push()` evicts oldest entries whose retained ingress age exceeds `500 ms` while always keeping the newest object.
   - Preserve initial startup buffering for short streams before the first read (preserving deferred multi-viewer AV1 startup tests).
   - Expose additive `MoqSubscription::queue_bytes()` and `MoqSubscription::stale_dropped()` (subset of `overflow_dropped()`) without altering `SubscriptionStats` or the Sprint 2 `EncodedVideoQueue` conservation law.
2. **Sequential `forward_subgroups` preserved under pinned `moq-transport 0.16.2`:**
   - Early `SubgroupReader` abandonment (tried on `fix/realtime-bounded-staleness` with a 100 ms stall grace) triggers `Err(ServeError::Cancel)` in `moq-transport 0.16.2` (`src/session/subscriber.rs:1374,1386`) when a delayed or retransmitted packet for an abandoned subgroup arrives over a lossy/delayed link.
   - `moq-transport 0.16.2` (and `0.16.4`) propagates that subgroup-local cancellation as a terminal session error, killing the entire subscription (`0/4` impaired-path passes on locked `0.16.2` vs `4/4` with the local backport patch).
   - Per Sprint 2.5 Gate B decision, `forward_subgroups` remains sequential while `moq-transport 0.16.2` is pinned in `Cargo.lock`, preserving impaired-path resilience (`network_impairment.rs`) alongside `ObjectQueue` age bounding.
   - The backport, applied to `vendor/moq-transport` since 2026-12-29, is at [patches/moq-transport-0.16.2-subgroup-cancellation.patch](../patches/moq-transport-0.16.2-subgroup-cancellation.patch), and full Sprint 2.5 verification results are recorded in [docs/sprint25/TRANSPORT-CONVERGENCE.md](sprint25/TRANSPORT-CONVERGENCE.md).

## 4. Reproducing Diagnostic Runs

```bash
cargo test --locked -p holochain-moq-realtime --test live_fanout \
  a_persistently_slow_subscriber -- --nocapture
```

- Set `MOQ_FANOUT_TRACE=1` to include upstream `moq_transport` stream/subgroup trace events.
- Set `MOQ_FANOUT_IMPAIRED=1` to route the slow subscriber through `ImpairedUdpProxy` (10 ms latency, 4 Mbit/s downstream pacing, 1% deterministic packet loss, 64-packet queue) while keeping the fast viewer direct.
