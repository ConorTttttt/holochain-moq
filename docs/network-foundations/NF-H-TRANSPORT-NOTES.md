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
