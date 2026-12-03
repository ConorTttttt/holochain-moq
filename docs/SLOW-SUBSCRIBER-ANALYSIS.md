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

## 3. Recommended Transport Remediation (Separate Branch: `fix/realtime-bounded-staleness`)

Without weakening `live_fanout.rs` assertions or changing the media wire format:

1. **Expose transport-vs-application staleness metrics:** Record `objects_received` and `queue_depth` (`SubscriptionStats`) alongside frame timestamps so diagnostics can separate `ObjectQueue` depth from QUIC in-flight lag.
2. **Bound Quinn unidirectional stream concurrency / receive window** in `moq_native_ietf::quic::Config` (or `crates/realtime` transport config) to a tighter live-media budget (e.g., `max_concurrent_uni_streams` sized to active tracks + recovery headroom rather than 100), OR:
3. **Skip stale subgroups in `forward_subgroups`:** When a newer `group_id` is already available on `SubgroupsReader::latest()`, stop draining an old stalled subgroup stream (reset/drop `SubgroupReader`) so head-of-line QUIC stream FIN waits cannot accumulate behind live.
4. **Do not weaken `live_fanout.rs`:** Keep the existing `SUBSCRIPTION_QUEUE_CAPACITY + 100` assertion intact as the acceptance gate for the separate transport branch.
