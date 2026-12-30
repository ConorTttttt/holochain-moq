# NF-H transport notes: what the pinned stack can and cannot bound before admission

Scope: `crates/realtime/src/quic_transport.rs` (owner: transport). Pinned versions: quinn 0.11.9 /
quinn-proto 0.11.14, moq-transport 0.16.2, web-transport-quinn 0.11.12. All numbers below are
engineering defaults pending benchmark, not measurements.

## NF-H1 setup deadlines and error classes

| Phase | Bound | Error class (`SetupError`) |
|---|---|---|
| QUIC + TLS + WebTransport CONNECT + exporter (client) | `ClientEndpoint::connect_timeout`, default 10 s | `AdmissionTimeout` |
| MoQ SETUP exchange (client) | `MOQ_SETUP_TIMEOUT` 5 s (`MoqSubscribeNode::with_setup_timeout`) | `AdmissionTimeout` |
| MoQ SETUP exchange (publisher side, `MoqPublishNode`) | same 5 s (`with_setup_timeout`); on expiry close 0x4146 `hm-admission/deadline` | `AdmissionTimeout` |
| Waiting for any peer (`MoqPublishNode::connect`) | unbounded by default; `with_accept_wait(d)` | `AdmissionTimeout` |
| Pin mismatch / TLS alert / peer closes 0x4144 | immediate | `AuthRejected` (text keeps the marker `transport identity mismatch`) |
| TLS alert 120 (no_application_protocol) | immediate | `UnsupportedPeerVersion` |
| Refused at `Incoming` (pool, pending cap, per-source), I/O, QUIC failure | immediate | `TransportUnavailable` (retryable) |
| Caller cancels (`connect_with_cancel`, `establish_moq_client`) | immediate | `Cancelled` |

`establish_moq_client` closes the connection with the fixed reason `hm-setup/aborted` on every failure
path (forced after the close grace), and dropping the future drops all in-flight handshakes. Tests
(`tests/nf_h1_setup.rs`) assert that the server side sees the connection close after a timeout and after
a cancel, and that a publisher node stays usable after a timed-out peer.

## NF-H2 what is and is not enforceable

Facts established from the pinned sources:

* **moq-transport control messages** carry a 16-bit length (`message/mod.rs`), so one control message is
  at most 65 535 bytes.
* **Request IDs** are a *lifetime* budget, not an outstanding-request limit: moq-transport 0.16.2 sends
  `MAX_REQUEST_ID` once in SETUP (default 100) and never raises it, a peer's ids advance by 2, and ids are
  not reused after an unsubscribe. SUBSCRIBE / PUBLISH_NAMESPACE bookkeeping is a `HashMap` keyed by request
  id, so state per session is bounded by that number, not by bytes. `SessionConfig { max_request_id }` is
  public and can only be chosen at session creation, so there is no "small before admission, larger after":
  `accept_moq` / `accept_publisher` advertise `SESSION_MAX_REQUEST_ID = 64` for the whole session (about 32
  viewer requests; a viewer needs about 3 per subscription, tested with 10 subscribe/unsubscribe cycles on
  one admitted session; 16 fails at the 8th cycle). A long-lived viewer that re-subscribes more than that
  must reconnect (a fresh session). `live.rs` and `MoqPublishNode` both use `accept_moq`/`accept_publisher`.
* **Object payloads** (data streams) are written by moq-transport into in-memory serve caches as they are
  read, with no per-object or per-session byte cap. moq-transport reads continuously, which returns flow
  control credit to the peer. Therefore **QUIC receive windows are not a memory cap** for anything
  moq-transport has read: they only bound data quinn holds that the application has not yet read.
  This is the existing limitation "hostile peers can still cause moq-transport object buffering".
* quinn per-stream and connection windows (64 KiB / 256 KiB pre-admission, 1 MiB admitted) do bound what
  an unadmitted peer can have in flight toward a *non-reading* application and are tested.

Enforceable bounds added (transport layer):

1. **Pre-admission receive budget** (`PreAdmissionLimits::preadmission_rx_budget`, 128 KiB of UDP payload
   including handshake): a watchdog polls `Connection::stats().udp_rx.bytes` every 20 ms and closes an
   unadmitted connection (code 0x4146 `hm-admission/overload`) once exceeded; it stops as soon as the
   permit is admitted or dropped. This bounds what moq-transport can buffer for an unadmitted peer to
   roughly the budget plus what the peer can deliver while the check is pending: link rate x (20 ms
   interval + any timer or scheduling delay of the runtime), NOT one receive window. It is an
   approximation, not a hard cap. A legitimate pre-admission exchange (TLS,
   H3 SETTINGS, MoQ SETUP, announce, ~200-byte proof) is a few KiB.
2. **Request-id budget** 64 per session (above) caps SUBSCRIBE/announce state per session.
3. Existing: handshake deadline 3 s, admission deadline 5 s (carried in `AcceptedSession`, enforced by the
   admission owner), pending-handshake cap, Retry for unvalidated sources under pressure or from a busy
   source, pre-admission pool 128, per-IPv4/IPv6-/64 8, per-IPv6-/48 32, admitted pool separate.
   Admitted sessions are capped per source too (`max_admitted_per_source` 64 per IPv4 / IPv6 /64,
   `max_admitted_per_v6_48` 128), so one host cannot fill the 1024-session pool; excess admissions are
   closed 0x4146 `hm-admission/overload`. A session that is accepted but never taken by the application
   (`ServerEndpoint::accept`) is closed 0x4146 `hm-admission/deadline` at its admission deadline and its
   pool slots are released.
4. **Receive windows**: server per-stream 64 KiB / connection 256 KiB pre-admission (1 MiB admitted);
   client per-stream 2 MiB / connection 8 MiB (the client receives the media; about 5x the bandwidth-delay
   product of 40 Mbit/s at 300 ms RTT). Engineering defaults, not benchmarked.

Oversize admission objects: the transport cannot see object boundaries. Bound = rx budget + stream window
(64 KiB). The exact object size check (`MAX_PROOF_OBJECT_BYTES`, bounded proof read) is in `admission.rs`.

Residual limits (not solved here):

* **Pool exhaustion from many distinct sources** (botnet, or spoofed sources that complete Retry) can
  fill the 128-slot pre-admission pool for up to the handshake/admission deadlines; unauthenticated peers
  cannot be told apart from legitimate ones before admission. Mitigations in place: short deadlines,
  Retry, per-source and /48 caps, separate admitted pool (admitted viewers are unaffected). Possible
  future mitigations: reserve capacity for previously admitted agents, relay-issued tokens, per-source rate limits.
* The rx budget is polled and counts UDP payload bytes (QUIC overhead included).
* **Admitted sessions are bounded, but not by a byte cap.** What is bounded: the number of admitted
  sessions (1024 total, 64 per IPv4/IPv6-/64, 128 per IPv6-/48), request ids per session (64), per-stream
  and connection receive windows for data quinn has not yet handed to moq-transport (64 KiB / 1 MiB), and
  the session's lifetime by the admission/revocation machinery. What is not bounded: the bytes
  moq-transport buffers from an admitted peer once it has read them (object payloads have no per-object or
  per-session cap), and a public session admits any peer within the source caps. A hostile *admitted*
  viewer (public session) can therefore still cause moq-transport buffering up to what its link delivers
  until it is closed; the mitigation is closing it (revocation, `SessionCloser::close`), not a transport cap.

## NF-H6 follow-up: "RSS does not recover" is allocator retention, not a leak

Harness: `tests/nf_h6_measure.rs` (now also records `mallinfo2` in-use and free heap bytes and the tokio
alive-task count per 100 ms, and RSS after `malloc_trim(0)`), driven by `nf-h6-measure.sh`;
`hold`, N=50, per-source cap raised to 64, 6-14 waves against one publisher process, debug build,
glibc 2.43. Free RAM was >= 3.2 GiB (script aborts below 2.5 GiB).

| Run | RSS baseline -> after last wave | heap in use (idle) | heap free-but-retained | RSS after `malloc_trim(0)` | alive tasks |
|---|---|---|---|---|---|
| default, 6 waves (300 conns) | 15.2 -> 26.7 MiB | 3.2 -> 4.4 MiB | 1.6 -> 7.1 MiB | 23.1 MiB | 4 -> 4 |
| `MALLOC_ARENA_MAX=1`, 6 waves | 15.0 -> 21.5 MiB | 3.2 -> 4.5 MiB | 0.1 -> 2.0 MiB | 20.7 MiB | 4 -> 4 |
| `MALLOC_ARENA_MAX=1`, 14 waves (700 conns) | 15.0 -> 22.1 MiB (wave 12 -> 14: +4 KiB) | 4.2 (w1) -> 4.8 MiB, flat from wave ~12 | 2.1 MiB flat | 21.4 MiB | 4 -> 4 |

Reading: with the default multi-arena glibc allocator the freed memory is retained per thread arena (free
heap grows ~1 MiB per wave, RSS follows); with one arena RSS and in-use heap both plateau (no growth over the
last waves), so there is no per-connection growth. Live heap objects grow ~1.2 MiB once (warm-up of
connection tables, hash-map capacity, buffers) and then stay flat. Alive tokio tasks return to the baseline of 4,
registered viewers return to 0. Conclusion: allocator retention plus bounded warm-up; no code change.
Mitigation for operators who care about RSS: `MALLOC_ARENA_MAX=1` (or 2), or a non-glibc allocator.

Deterministic regression (object counts, not RSS):
`quic_transport::tests::held_then_closed_connections_leave_no_live_objects` runs three waves of 16 held
connections plus one admitted-then-closed session and asserts `ServerEndpoint::open_connections() == 0`,
no pending handshakes, an idle limiter (no pending / pre-admission / admitted / per-source / per-/48 slot), and
the tokio alive-task count at or below the pre-test baseline.

## Sprint 3.6A: R1 (admitted pool), R2 (viewer memory), P1 (pre-admission pool)

Labels: MEASURED = observed in a test in this repo on loopback, debug build, shared host (swap was
exhausted, so no release-profile run was made); ESTIMATED = derived from a MEASURED figure by arithmetic.

### R1 - many distinct sources filling the admitted pool: MITIGATED (not solvable without authentication)
Options weighed:
* *Reserve for proven agents on private sessions*: a private session already admits only allow-listed agents
  after proof, so a botnet cannot occupy its admitted pool; the exposure is a PUBLIC session, where there is no
  identity to reserve for. Not applicable.
* *Per-session caps*: the pool is already per publication; a lower cap just moves the limit.
* *Fairness across sources + /24 aggregate*: chosen.
Implemented in `PreAdmissionPermit::admit` (pool 1024):
1. per-source cap 64 per IPv4 / IPv6 /64 (existing), per IPv6 /48 128 (existing);
2. NEW per-IPv4 /24 cap 256 (`max_admitted_per_v4_24`): one network block cannot hold more than a quarter of the pool
   however many addresses it spreads over;
3. NEW first-session reserve 12.5% (`admitted_first_session_reserve_permille` = 125, i.e. 128 of 1024): once the pool is
   within the reserve of full, only a source that holds NO admitted session may still join. Heavy sources stop at 896.
Refusals are `0x4146 hm-admission/overload`, with counters `refused_admitted_per_source`, `..._per_prefix`,
`..._per_v4_24`, `..._reserve`.
Effect on a shared NAT (one IPv4 address): unchanged while the pool is below 896 (tested: 14 of 14 users admitted in a
16-slot pool whose reserve starts at 14); a NAT user who joins once the pool is above that line is refused if his
NAT already holds a session.
CORRECTION (3.6A fix pass 2): the earlier "14 /24 blocks" estimate was wrong. Honest limit: the heavy part of the
pool (896 of 1024) can be filled from only about 4 /24 blocks (256 each) or 14 addresses (64 each), and the 128
reserve slots from about 128 further addresses. The reserve therefore now also counts NEWCOMERS AT THE AGGREGATE
LEVEL: inside the reserve a newcomer is admitted only if its IPv4 /24 (or IPv6 /48) holds fewer than
`admitted_reserve_aggregate_cap` (4) admitted sessions, so one block supplies at most 4 reserve slots and draining 128
needs about 32 distinct blocks. IPv6 is the weak spot the caps alone leave open: ONE /48 holds 2^16 /64 "newcomers"
(128 admitted per /48 is the only other cap); the aggregate check is what stops a single /48 from supplying the whole
reserve. An attacker with a few dozen /24 or /48 blocks and 128+ addresses still fills the pool; nothing short of
authentication prevents that. A RENEWAL of a same-source session that is still registered (`admit_renewal`) is exempt
from the reserve (it is not a newcomer) but not from any other cap.
Tests: `r1_reserve_keeps_room_for_new_sources_and_v4_24_caps_a_block` (limiter), `r1_reserve_is_not_drained_by_fresh_addresses_in_four_v4_24_blocks` and `r1_reserve_is_not_drained_by_fresh_64s_in_eight_v6_48_blocks` (limiter; each states its expected outcome), `r1_renewal_of_a_same_source_session_is_exempt_from_the_reserve_but_not_from_other_caps`, `r1_distinct_loopback_sources_over_real_quic`
(real QUIC from 127.0.1.2 / .3 / .4 via `ClientEndpoint::new_pinned_bound`: the heavy source stops at 7 of 8, a second
source gets in, a third finds the pool full).

### P1 - distinct-source pre-admission pool pressure: MEASURED (default limits)
`quic_transport::tests::p1_distinct_source_pool_pressure_and_recovery`, 168 distinct source addresses (127.0.2.1-168), each
holding one TLS-complete connection with no CONNECT: pool 128, per-source cap 8, handshake deadline 3 s.
(The figures below were measured at 3 s. The test now uses 12 s, so that a slow host fills the pool before slots expire.)

| What | Value | Label |
|---|---|---|
| connections held at once | 128 (= pool) | MEASURED |
| refused with `refused_pool` | 40 (= 168 - 128) | MEASURED |
| time to fill | about 1.0 s | MEASURED |
| a legitimate viewer from a fresh address while full | refused | MEASURED |
| legitimate viewer admitted again | about 4 s after the fill (a 2 s refused probe, then 2.05 s of retries; the pool drains as the 3 s handshake deadlines fire) | MEASURED |
So one attacker controlling >= 128 source addresses denies new pre-admission for about one handshake deadline per
refill, repeatedly; already ADMITTED viewers are unaffected (separate pool). Mitigations in place: deadlines, Retry for
unvalidated sources (an attacker needs real return paths), per-source/-48 caps. Open: no per-network /24 cap on the
PRE-admission pool (only on admitted), so one /24 can hold 128 pre-admission slots with 16 addresses x 8.

### R2 - hostile pinned publisher growing viewer memory: MITIGATED with an explicit, configurable ceiling
What the pinned stack exposes (moq-transport 0.16.2): the subscriber's `serve::Track` state keeps EVERY received
chunk of an object and EVERY object of a subgroup/group until that group is finished and dropped, independent of how
fast the application reads; `SubgroupReader::read_next` additionally concatenates the whole object. There is no
moq-transport setting for a receive budget. The viewer's `ObjectQueue` (256 objects / 32 MiB, drop-oldest) bounds only
what is queued for the application, not what moq-transport retains.
Implemented (`subscribe.rs`): `ReceiveLimits { max_object_bytes 16 MiB, max_group_bytes 64 MiB, max_group_objects 20 000, max_subscription_bytes 128 MiB, max_subscription_objects 40 000 }`,
`MoqSubscribeNode::with_receive_limits`, `ReceiveLimits::unlimited()`. The forwarder reads chunk by chunk, checks the
DECLARED object size first, then the running object, group and object-count totals; on a breach it fails with
`ReceiveLimitExceeded` and closes the connection (`hm-viewer/receive-limit`) - the only way to release moq-transport's
retained memory. Overshoot before the check: what arrived since the last chunk was read (at most the client receive
windows, 2 MiB per stream / 8 MiB per connection - ESTIMATED from the configured windows). NOTE: these windows do NOT
bound retention - moq-transport reads continuously and returns flow-control credit - they only cap the overshoot. Stream and subgroup tracks
are covered; datagram tracks are not (one datagram is at most one QUIC packet).
MEASURED (`tests/nf_r2_viewer_memory.rs`, viewer in its own child process, glibc `mallinfo2`/VmRSS):

| Hostile publisher | Viewer ceiling | Viewer RSS (start -> end, KiB) | Heap in use (KiB) | Outcome |
|---|---|---|---|---|
| one object declaring 48 MiB | default (16 MiB object) | 15 768 -> 16 248 | 3 158 -> 3 155 | refused at the declared size, 0 bytes delivered, connection closed |
| one object declaring 48 MiB | unlimited | 15 620 -> 68 216 (peak 117 372) | 3 159 -> 56 112 | 48 MiB delivered; peak is about 2.4 x the object (retained chunks + the concatenated copy) |
| 128-byte objects, endless subgroup | `max_group_objects` 5 000 | 15 800 -> 20 304 | 3 159 -> 3 173 | closed after 2 867 objects (viewer-side count when the closing connection stopped delivery) |
| same | `max_group_bytes` 1 MiB | 15 768 -> 21 500 | 3 160 -> 3 183 | closed after 3 138 objects (401 664 bytes) |
| same | unlimited | 15 684 -> 118 164 | 3 160 -> 108 805 | 49 259 objects (6.3 MB of payload) = about 2.2 KiB of heap per 128-byte object |
Conclusion: bytes alone do not bound memory (a 13-17x multiplier for tiny objects), hence the object-count limit; the
default per-group bound is therefore about min(64 MiB payload, 20 000 objects x 2.2 KiB = 44 MiB) per subscription
(ESTIMATED from the measured per-object cost). Not covered: many concurrent subscriptions/sessions (each has its own
ceiling; the session count is the publisher's/application's choice), and a publisher that legitimately uses one
never-ending subgroup (the Phase-1 `MoqPublishNode` hello stream) will be cut at 20 000 objects unless the application
raises the limit.
Release profile: NOT measured - the host had swap exhausted (4095/4095 MiB) and ~3 GiB available; the NF-H6 hold test and
these figures are debug-build numbers.

### 3.6A fix pass 2 (R1 reserve, R2 budget and surfacing, renewal)
* **R2 / M3 per-subscription budget.** `forward_subgroups` now reads every subgroup in its own task and accounts bytes
  and objects across ALL of them (`max_subscription_*`, released as objects are handed to the application queue);
  delivery stays in subgroup arrival order. Deterministic in-process tests (`subscribe::budget_tests`): a stalled
  subgroup at the front of the order cannot hide a flood on the next ones (trips `subscription objects`); without a
  budget the same flood is buffered silently. MEASURED with a moq-transport PUBLISHER (`tests/nf_r2_viewer_memory.rs`,
  60 subgroups held open and stalled mid-object): the viewer heap grows by well under 1 MiB with or without the budget,
  because moq-transport streams only the newest subgroup and drops unread older ones. So the bypass is NOT reproducible
  with the only publisher implementation in this repo; the budget is defence in depth against a wire-level hostile
  publisher that opens many subgroup streams itself (not exercised over real QUIC: it would need a hand-written
  publisher). Stream-mode tracks deliver groups in order on one QUIC stream, so only the current group can grow.
* **R2 / M5 surfacing.** A breach is latched and `recv()` returns `ReceiveLimitExceeded` (downcastable, not a
  `TransportLost`). The reconnect layer treats any non-transport-loss error as TERMINAL (`ReconnectError::Subscription`,
  state `Failed`, no redial): a publisher that blows the ceiling will do so on every session, so there is no backoff
  loop to tune (`crates/node/tests/reconnect_receive_limit.rs`). The R2 tests assert both the error text and the close
  the publisher observed (`code=0 reason=hm-viewer/receive-limit`).
* **L7.** `MoqPublishNode` (one never-ending subgroup) and direct codec users of `MoqSubscribeNode` need
  `ReceiveLimits::unlimited()` or higher limits: the defaults cut a single-subgroup stream at `max_group_objects`.
* **P1.** The pool-pressure test now asserts the MEASURED figures exactly (128 held, 40 refused with `refused_pool`).
* **Admission age.** See `AUDIOVISUAL-INTEGRATION-HANDOFF.md`: a renewal replacement is exempt from the first-session
  reserve when a same-source predecessor is registered; each predecessor is consumed by exactly one replacement; the
  overlap counter counts only after the pool admitted the session.

### 3.6A fix pass 3
* **M-1 subgroup cap.** Each subgroup of a subscription costs a task, a channel and a retained reader even when it is
  EMPTY (which costs nothing against the byte/object budget). `ReceiveLimits::max_subscription_subgroups` (default 64)
  caps the feeds that are open or not yet delivered; exceeding it is a distinct `ReceiveLimitExceeded`
  (`subscription subgroups`). Test: `subscribe::budget_tests::endless_new_subgroups_behind_a_stalled_one_stay_bounded_and_end_in_a_breach`.
* **L-4 budget defaults.** The per-subscription budget is now 64 MiB / 20 000 objects (equal to the per-group ceilings,
  was 128 MiB / 40 000). Basis: the earlier MEASURED worst cases - about 2.4 x the payload for big objects (64 MiB ->
  about 150 MiB) and about 2.2 KiB per small object (20 000 -> about 44 MiB). Not re-measured for the concurrent reader.
* **M-2 renewal exemption (Sprint 3.6 revision 2).** The server NO LONGER closes a replaced "predecessor" (owner decision:
  two independent tabs must never terminate one another). `consumed_by` remains as ACCOUNTING only: each old session grants
  at most one overlap or reserve exemption; never more than 2 x the per-agent cap per agent; every session dies at its
  natural `0x4145` age. Because nothing is evicted, renewals could drain the first-session reserve, so in the transport
  limiter (`quic_transport.rs`) a renewal inside the reserve region is exempt ONLY while the source holds an OPEN admitted
  session, at most `RESERVE_RENEWALS_PER_SOURCE` = 2 at once per source, and the renewals inside the reserve of one /24 (/48)
  count against the aggregate reserve cap (4). A newcomer from another block is still admitted (test
  `m2_reserve_renewals_are_capped_per_source_and_need_an_open_session`). Worst case with two tabs in one scope: tab B
  consumes tab A's exemption and A's renewal is refused near the cap or reserve line; that is a refusal of the renewal,
  not a close, and it can be SUSTAINED (A keeps its old connection until its natural expiry, then must reconnect
  break-before-make, and can be refused again while the pool stays at the reserve line), not only a short gap.
* **L-2.** The registry compares sources exactly like the limiter (`SourceKey`: IPv4-mapped IPv6 is IPv4, IPv6 by /64).
* **Aggregate reserve cap trade-off (accepted).** The reserve admits a newcomer only if its /24 or /48 holds fewer than
  4 admitted sessions. Behind CGNAT, or inside one large organisation sharing a /24, a legitimate NEW user can therefore
  be refused once the pool is inside the reserve and the block already holds 4 sessions. Accepted: the reserve is the last
  12.5% of a nearly full pool, and the alternative (no aggregate check) lets one /48 drain it.
* **M-3 gate scope and the signing limiter.** The reconnect close gate (backoff 1 s doubling to 60 s, reset by a session
  that lived 10 s) now applies to ANY session that presented a proof and ended before proving healthy, whatever the close
  code (including code 0 or a dropped connection). The 100 ms signing spacing lives in `admission::present_proof`, just
  before the signer call, keyed by (publisher certificate fingerprint, session id) in a process-global table; it delays
  signatures only (it is reached after QUIC and MoQ setup succeeded, once per connection) and does not limit redials; the
  gate does.
* **L-3 / L-5.** The breach is latched before the connection is closed, so `recv()` cannot report a breach as a plain
  loss. `LiveStats::accepted_total()` (cumulative accepted sessions) and `LiveStats::transport_counters()` expose the
  numbers the tests assert on. `AccessControl::peak_admitted()` is a high-water mark of REGISTRATIONS (it also counts one
  that the pool refused an instant later), not an exact admitted count.

### 3.6A fix pass 4
* **N-1 scope.** A renewal exemption may only be taken from a session of the SAME publication: every registration carries a
  scope id (one per `MoqLivePublication`). Audio and video of one watch share one `AccessControl`, never consume each other's
  exemption, and are revoked together by one `set_policy`. Nothing is ever closed because of a replacement. Paused-time tests:
  `access::scope_tests`.
* **N-2 stalled front.** When the subgroup cap (64) is full and a NEW subgroup arrives: if nothing has reached the
  application for `subgroup_stall_timeout` (10 s) the subscription fails (`subscription subgroups`, a hostile no-progress
  pattern); otherwise the OLDEST (stalled) feed is dropped and counted as a loss and the new one is admitted. Memory stays
  bounded (at most the cap of feeds ever exist). A lossy live stream (audio: one group per packet) therefore keeps
  delivering. Tests: burst of 300 finished subgroups, stalled front plus 200 healthy groups, and the hostile pattern.
* **L-a/L-d (superseded by Sprint 3.6).** The server no longer closes a "predecessor" at all (owner decision: two tabs
  must never terminate one another); the close deadline machinery was removed. `consumed_by` is accounting only.
* **L-b / signer bound (Sprint 3.6, revised).** The enforced bound is the signer budget in `present_proof`: three sliding windows that must all have room - per SESSION id (8 per 60 s, 240 per hour; the key a publisher cannot rotate), per (publisher certificate, session) (8 and 120; additional, lower hourly cap) and process-wide (64 and 960). Sized for at most 4 audio+video watches (8 connections, 2 pins) and a PRODUCTION minimum admission age of 5 minutes (`MIN_ADMISSION_AGE`, 200 ms, is a test floor only; shorter ages are unsupported in production). Derivation: a renewal cycle is 0.65 to 0.75 x age (0.75 minus up to 0.10 jitter) = 195 to 225 s at 300 s, so 16.0 to 18.5 cycles per hour per connection: session 8 x 18.5 + 24 blip reconnects = 172 per hour (cap 240), pin 4 x 18.5 + 12 = 86 (cap 120); at the 15-minute default about 5.3 cycles per hour. Test: `four_av_watches_at_the_five_minute_minimum_age_fit_at_both_jitter_extremes` A hostile publisher that presents a NEW certificate per connection gets no fresh budget (MEASURED, nf_36c_signer_budget: 8 signatures in 30 attempts under 60 s). Limits: it is not a security boundary against a caller that signs directly; there is no per-subscriber fair share, so one reload loop in a process can use up the session budget and make other viewers of the same stream wait (bounded: each waits at most `max_budget_wait` per loss (see the failure-behaviour note in Known limitations) and then fails visibly); the budget is per process. It covers `establish` retries, reconnects and renewals. MEASURED: `nf_36c_signer_budget` (each close code, a dropped connection and 30 rotated certificates: 8 signatures).
  The 100 ms spacing is a burst smoother, NOT a bound (it is not a security boundary and is keyed per pin and session).
  The older per-minute figures (about 7 in the first minute; 5-6 per minute for a 10 s hold; 14-16 mixed; 25-30 with
  `establish`) are UNMEASURED ESTIMATES of the redial gate alone, retained only for context.
* **Test honesty.** The reconnect wiring is tested through `ReconnectingSubscriber::on_session_lost` (the method `next()`
  calls) with a counting signer and paused time; a real-QUIC run through `next()` needs an ed25519 key, i.e. an
  `ed25519-dalek` dev-dependency in `crates/node` (already in the workspace lock; Cargo.toml was off limits).
* **Pass 5.** The subgroup-feed accounting has ONE owner: `FeedAcct` (budget first, then its own counters; saturating
  arithmetic; `Drop` releases whatever it still holds when the feed AND its reader task are gone), so dropping a feed
  while chunks still arrive cannot leak or underflow the budget (multi-thread test: the budget returns to exactly 0). The
  stall clock starts when the cap FIRST becomes full (or at the last delivery, whichever is later): an idle period before
  a burst is not a stall.


## Known limitations (release blockers)

> M1, M2 and M3 were changed after this note; see [PHASE1-STABILISATION.md](../sprint36/PHASE1-STABILISATION.md).

These are DOCUMENTED, not fixed. The signer budget bounds Holochain signer calls from the viewer process; it does NOT protect availability and can reduce it under attack.

- **Sizing assumptions (F4).** The caps assume (1) the DEFAULT `RenewalPolicy` only: `validated()` accepts a renew fraction down to 0.5, which exceeds the session cap at a 300 s age (8 x 30 + 24 = 264 > 240); (2) SUCCESSFUL renewals only: retries after `0x4146` can add up to 8 x 4 x 12 = 384 per hour; (3) the 5-minute minimum age is documentation only, because `MIN_ADMISSION_AGE` is 200 ms in code; (4) at the 15-minute default and the 0.65 end of the jitter the figure is 6.2 cycles per hour per connection; (5) the process-wide cap supports about 4 sessions at the 5-minute maximum load. `renew_fraction` is not clamped in this pass.
- **Failure behaviour (F5).** When `retry_after` is larger than `max_budget_wait` (for example the hourly window), `ReconnectingSubscriber` fails at once and `RenewingSubscription` fails at expiry. A full process-wide window also blocks NEW private joins in the process. "A viewer waits at most `max_budget_wait` per loss and then fails visibly" holds only as far as the per-loss deadline is kept: it is cleared when the new session delivers its first object (signing happens in the session task after `establish()` returned), so a refusal that arrives through `recv()` continues the SAME loss deadline.
- **M1 (process-wide window).** The process-wide window (64 per minute, 960 per hour) can be consumed by hostile PRIVATE sessions that the viewer watches. Then every legitimate private renewal and reconnect in the process is refused and, after `max_budget_wait`, the affected streams fail terminally (`AdmissionRenewalFailed` or `Failed`). Recommended follow-up (not implemented): give renewals of connections that delivered media for at least 10 s a reserved share of the global window, or a fair per-session share.
- **M2 (per-session keying couples paths).** Keying the window per session couples relay and direct paths: a hostile relay can exhaust the budget that the honest direct path needs. Recommended follow-up (not implemented): key per (session, Holochain-authored endpoint advertisement) and apply a productive/unproductive split.
- **CI check to add:** `cargo tree -e features -p holochain-moq-app-web --release` (and for `holochain-moq-realtime`) must show no `test-insecure`. Run on this commit with `--locked`: zero occurrences for both packages.
