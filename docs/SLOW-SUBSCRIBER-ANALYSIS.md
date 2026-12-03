# Slow-subscriber staleness

The existing test `a_persistently_slow_subscriber_stays_bounded_and_is_never_more_than_a_queue_stale` uses a paced 2 ms source, one fast subscriber and one subscriber reading every 100 ms. It retains the original age-in-sequence bound (356), monotonicity, generated count, fast subscriber progress, zero fast queue drops and slow overflow count assertions.

## Measurements

| Run | Largest generation-to-delivery sequence gap | Largest delivered frame age | Peak queue after pop | Largest traced stream backlog |
|---|---:|---:|---:|---:|
| Baseline without trace | 342 | 912 ms | 255 objects / 8,670 bytes | Unmeasured |
| Baseline with trace, stopped at first age failure | 360 | 723 ms | 255 objects / 8,391 bytes | 6 streams / 198 media payload bytes |
| Initial candidate repeat without trace | 232 | 517 ms | 151 objects / 5,134 bytes | Unmeasured |
| Initial candidate repeat with trace | 251 | 515 ms | 154 objects / 5,236 bytes | 15 streams / 510 media payload bytes |
| Refined candidate without trace | 253 | 505 ms | 250 objects / 8,500 bytes | Unmeasured |

Frame age measures source timestamp to application delivery on the same host. The test also records source and publication sequence progress, cumulative subscribed objects and bytes, and application queue drops. Track subgroup start and send-header events, publisher completions and matching subscriber receive completions by group ID in the single-track test. The trace backlog counts data streams with a sent MoQ header awaiting receiver completion across both viewers. It tracks media payload bytes when logged and excludes network headers, kernel buffers, QUIC retransmissions and acknowledgements. The QUIC receive limit is configuration, whereas these trace counts are observed behaviour. Comparing different-duration runs gives context about buffering and does not establish a throughput comparison.

A downstream queue of 256 objects can cover a wider span than 256 source frames after MoQ skips groups. Publisher and receiver each retain the latest subgroup in the relevant `SubgroupsReader`, while moq-transport's per-session tasks can still queue work and wait for stream credit. The application reader can additionally wait for a current group's object or FIN. Application depth alone cannot measure sender-to-viewer staleness.

Run with `cargo test --locked -p holochain-moq-realtime --test live_fanout a_persistently_slow_subscriber -- --nocapture`. Add `MOQ_FANOUT_TRACE=1` to include upstream stream and subgroup events. Measure both variants because logging affects the scheduler and the results.

## Candidate correction

Keep the existing object and byte caps. On arrival, evict old application entries when the queue's ingress-time span exceeds 500 ms after reads start or when the original count or byte budget has overflowed. Preserve initial buffering for a short stream that the consumer has yet to read. Keep the newest object available at sparse delivery or clean end. In the subgroup reader, prefer available data from the current group and allow a newer group to replace a stalled read after a 100 ms grace period. Advance in group order and drain the final group after clean end when no successor exists. Each subscriber enforces its own policy. There is no wire change or shared publisher throttle.

Before the initial-buffer refinement, the sequential realtime and native audio transport runs passed including all 13 fanout cases and the fast-viewer assertions. The targeted repeat during concurrent QA and the trace repeat held the sequence gap below 356 but failed the original slow queue overflow count: 751 and 766 evictions, respectively, against required >1,000. Another concurrent repeat recorded 809. The source published more frames than crossed the transport into that subscriber's queue. These results leave the full gate open for load and reproducibility.

The initial candidate made a short AV1 test's deferred second viewer lose frames from the startup buffer. The refinement restores initial buffering while retaining the age budget during consumption. All four real AV1 transport tests, including the deferred two-viewer test, passed after the refinement. All five AV1 keyframe recovery tests and the original sustained-slow assertion also passed in the refined run. The earlier traced and concurrent failures leave transport stress acceptance open.

The candidate bounds the local queued age span during live consumption and removes a subscriber-side head-of-line wait when newer data has arrived. It leaves upstream MoQ publisher pending-task limits and exact QUIC/OS buffering measurements open. A complete end-to-end bound under constrained transport requires a per-session upstream scheduling and cancellation budget, plus measurements under paced, lossy and bandwidth-limited links. Leave the original fanout assertions in place.

## Stress follow-up on 87f40ed

The unchanged fanout test passed all 15 repeats. Six quiet runs used both two and four Tokio workers. Three further runs used four workers with upstream stream tracing. Six CPU-contention runs pinned the test and its two Tokio workers to two logical CPUs, held one of those CPUs busy with a disposable hashing process, and split repeats equally between quiet and traced runs.

| Condition | Pass | Largest sequence gap | Largest delivered age | Peak queue after pop | Peak traced stream backlog |
|---|---:|---:|---:|---:|---:|
| Quiet loopback, two and four workers | 6/6 | 252 | 503 ms | 250 objects / 8,500 bytes | Unmeasured |
| Traced loopback, four workers | 3/3 | 252 | 503 ms | 250 objects / 8,500 bytes | 4 streams / 132 payload bytes |
| Two CPUs with a busy worker, quiet | 3/3 | 253 | 509 ms | 243 objects / 8,064 bytes | Unmeasured |
| Two CPUs with a busy worker, traced | 3/3 | 254 | 511 ms | 234 objects / 7,888 bytes | 6 streams / 204 payload bytes |

The table reports maxima across each set. Every pass includes the original fast-viewer progress and zero application-overflow assertions, and the original slow-viewer eviction assertion. Use `TOKIO_WORKER_THREADS=2` or `4` with the command above. For the contention runs, use `taskset` to pin the test to two allowed CPUs, start a CPU load on the first CPU, and terminate that load after the test. Raw local evidence is under `/tmp/moq-stress-followup-SfHZVi` and `/tmp/moq-stress-cpu-c_0e6xgo`.

The earlier overflow-count failure did not reproduce under these tested loads. This closes the repeatable loopback CPU stress check for this candidate. Lossy and bandwidth-limited links, upstream task limits and aggregate QUIC buffering remain outside these measurements.

## Impaired slow path follow-up

Set `MOQ_FANOUT_IMPAIRED=1` on the same fanout command. The test starts a loopback UDP forwarder for the slow viewer only and processes real QUIC end to end. The forwarder delays downstream packets by a nominal 10 ms, paces them at 4 Mbit/s, and drops every hundredth received downstream datagram. The upstream and fast-viewer paths remain direct at the application level. The relay caps its queue at 64 datagrams and logs observed packet and byte counters. The original test assertions remain in force.

| Dependency | Impaired passes | Largest sequence gap | Largest delivered age | Max application queue |
|---|---:|---:|---:|---:|
| Locked moq-transport 0.16.2 | 0/4 | 406 | 812 ms | 88 objects / 2,841 bytes |
| Local cancellation patch | 4/4 | 258 | 515 ms | 247 objects / 8,364 bytes |

Each set included one traced run. The local patch also passed all 13 original fanout tests. Each patched impaired run dropped 21 packets intentionally. The largest relay backlog was 9 datagrams and 1,338 bytes, with zero queue-overflow drops in the relay. The pinned runs terminated at the first assertion failure, so their observed application queue peaks reflect shorter runs.

The trace shows a delayed group 127 arriving after group 137 had advanced the receiver. The older subgroup had lost its local reader, so its object write returned `ServeError::Cancel`. The dependency interpreted that subgroup-local result as terminal for the whole subscription. The publisher and direct viewer continued while the affected viewer drained older queued objects. The compatible 0.16.4 source inspected for this review retains the relevant cancellation propagation. [moq-transport 0.16.4 source](https://docs.rs/crate/moq-transport/0.16.4/source/src/session/subscriber.rs)

The [prototype patch](../patches/moq-transport-0.16.2-subgroup-cancellation.patch) handles cancellation at the subgroup object writer. Errors from acquiring the track writer and genuine session failure still propagate. This preserves the existing wire format. It also preserves the distinction between cancelling a unidirectional media stream and ending a subscription in the [MoQ transport specification](https://datatracker.ietf.org/doc/html/draft-ietf-moq-transport-18#section-11.4.1).

Apply the patch to a disposable copy of the registry's 0.16.2 crate and use a disposable checkout for Cargo's temporary lockfile:

```bash
patch -d /path/to/disposable/moq-transport-0.16.2 -p1 < patches/moq-transport-0.16.2-subgroup-cancellation.patch
MOQ_FANOUT_IMPAIRED=1 TOKIO_WORKER_THREADS=4 cargo test \
  --config 'patch.crates-io.moq-transport.path="/path/to/disposable/moq-transport-0.16.2"' \
  -p holochain-moq-realtime --test live_fanout a_persistently_slow_subscriber -- --nocapture
```

The prototype is an independently reviewable backport. The branch still resolves the published dependency by default, so impaired-path acceptance requires an approved dependency fix. Absolute upstream buffering, more severe loss and sustained bandwidth overload remain open. Local raw evidence is under `/tmp/moq-impaired-fanout-QZidXg` and `/tmp/moq-impaired-prototype-QHsjtE`.
