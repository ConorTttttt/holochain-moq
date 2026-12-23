# Audiovisual integration handoff (Claude networking -> Codex application work)

Status: Sprint 3.6A update appended as section 12 (it supersedes sections 4-7 and 10 where they differ). Code SHA for integration: `0e60714` (Sprint 3.6; see section 13 and the table at the end). Section 12 text that mentions predecessor eviction or the 8 per minute per-pin budget is SUPERSEDED by section 13. The exact reviewed commit is recorded in the
"Reviewed commit" table at the end; do not integrate against any other SHA.
Source of truth is committed code on `fix/network-admission-v2` (PR #16). Examples below are
copied from the real signatures; if they differ from the code, the code wins.

## 1. Ownership

| Area | Owner | Notes |
|---|---|---|
| `crates/realtime/src/{quic_transport,publish,subscribe,live,admission,access}.rs` | Claude | Security-sensitive. Changes need joint review. |
| `crates/realtime/tests/{nf*,admission*}.rs`, `tests/support` | Claude | Regression gate, see section 11. |
| `crates/node/src/reconnect.rs` | Shared | Claude added `jittered_delay_before` only. Codex may extend the reconnect loop; keep the jitter. Its retry classification does NOT yet match section 7 (KNOWN MISMATCH). |
| `crates/app-web/**`, browser watch lifecycle, UI, `crates/app`, `crates/av-reconnect`, `crates/hdk-bridge` | Codex | Released for integration. |
| `crates/screenshare`, `crates/holochain-e2e` | Codex | Released; Claude has not changed them. |
| `crates/protocol`, `dna/`, `dnas/`, root dependency versions | Nobody | Frozen. Directory DNA hash `uhC0kFIGlI4kVuIH3ldBb-qjWA8Jbe2U5xEf9ylEzW9BQ324u27IY`, social `uhC0kvGzdqQD0-sn5KkbXuUa38ZQ7FxnHEgvLzts9xM98AlW9V4YQ`. |

Shared build lock (proposal, not yet agreed by Codex): wrap heavy cargo runs in
`flock /mnt/holochain/build-cache/shared-build.lock cargo ... -j2`, with `TMPDIR` under
`/mnt/holochain`, never `/tmp`.

## 2. Stable interfaces (do not change without joint review)

- `MoqPublishNode::bind(addr, cert_path, key_path, namespace)`, `with_setup_timeout`, `with_accept_wait`.
- `MoqLivePublication::bind_with_access_control(addr, cert, key, namespace, track, keyframe_requests, access)`.
- `AccessControl::new(session_id, self_agent, policy)`, `set_policy`, `epoch`, `registered_count`.
- `MoqSubscribeNode::new_with_pinned_identity(url, namespace, expected)`, `with_admission_proof(session_id, identity)`, `with_setup_timeout`, `connect_with_cancel`, `subscribe_with_cancel(track, cancel)` (cancel reaches the signer and the wait for the announcement; on a public session with no admission configured `cancel` is not polled).
- `AdmissionIdentity::new(agent, signer)`; `AdmissionSigner` = `Arc<dyn Fn(AppSessionId, Challenge) -> BoxFuture<Result<(AgentPubKeyB64, [u8;64])>>>`.
- Error helpers: `is_admission_refused`, `refusal_reason`, `retryable_admission`, `admission_setup_error`, `is_transport_lost`, `quic_transport::SetupError`.
- Close codes: `0x4144` terminal, `0x4146` retryable (deadline/overload), `0x4147` policy changed. Wire format: `ADMISSION-V2-SPEC.md` revision 2.

## 3. Publisher construction

```rust
let access = AccessControl::new(session_id, self_agent_b64, AccessPolicy::private(allowed_agents));
let publication = MoqLivePublication::bind_with_access_control(
    addr, &cert_path, &key_path, namespace, track, keyframe_requests, access.clone(),
)?;
```
The certificate fingerprint (SHA-256 of the complete DER cert) is the transport identity published
through Holochain. The publisher owns `access`; keep the clone to change policy later.

## 4. Subscriber and private admission

```rust
let identity = AdmissionIdentity::new(my_agent_b64, signer); // signer wraps HolochainPeerDirectory::sign_admission_proof
let mut node = MoqSubscribeNode::new_with_pinned_identity(url, namespace, expected_transport_identity)?
    .with_setup_timeout(Duration::from_secs(5))
    .with_admission_proof(session_id, identity);
node.connect_with_cancel(cancel_future).await?;   // transport + WebTransport + MoQ SETUP only
let subscription = node.subscribe_with_cancel(track, cancel_future).await?; // proof is signed and sent inside this phase; cancel covers it
```
`subscribe()` returning `Ok` does NOT mean admitted: a refusal surfaces later, at `recv()`, as an
admission error. To cancel while the signer is slow use `subscribe_with_cancel`; a cancel after `connect_with_cancel` returned does NOT reach the signer unless you use it (or drop the subscription).
Pinning applies on every dial (resumption and 0-RTT are disabled). Build a fresh node per attempt;
a proof is bound to one connection and is never reusable. Public sessions need no identity. An
unpinned node cannot present a proof. `PinnedConnection`/`ChannelBinding` fields are private.
`MoqPublishNode` has no `AccessControl`: it is always unauthenticated and must never carry private media.

## 5. Audio and video tracks

`MoqLivePublication` creates exactly one track per bind (one endpoint, one admission). Audio and video
therefore need two publications, two connections and two admissions. Share ONE `AccessControl` between
them (`bind_with_access_control(..., access.clone())`): one `set_policy` then revokes or closes both
(regression test required, section 11). No protected track is reachable before admission.

## 6. Connection ownership, cancellation, revocation

- Dropping `MoqSubscribeNode`/`MoqSubscription` tears down the connection; the publisher frees the registration and pool slot (tested).
- Cancellation: `connect_with_cancel` cancels only the connect phase. To cancel during signing or admission use `subscribe_with_cancel`, or drop the subscription/node.
  A cancelled subscription reports `SetupError::Cancelled` from the first `recv()` (never `TransportLost`; not auto-reconnected).
  A cancelled or expired connection is never registered later (publisher-side guard, tested).
- Browser watch cancellation belongs to Codex; the only supported hooks are drop and cancel. Do not add a second mechanism inside `crates/realtime`.
- Revocation: `AccessControl::set_policy` closes revoked viewers (`0x4144 hm-admission/revoked`) and
  closes all viewers on public-to-private (`0x4147`). Objects already queued may be delivered for up to the 50 ms close grace.
- Maximum admission age (Sprint 3.6A, fix pass): private connections are closed `0x4145 hm-admission/expired` after `AccessControl::max_admission_age` (default 15 min, clamped 200 ms..24 h, never unlimited; the 200 ms floor is for tests) measured from REGISTER; public sessions have none. It is neither the session lease nor a setup deadline, and renewal is checked against the same in-memory policy (it bounds how long any decision lives; it does not detect a stale list). Viewers use `renewal::RenewingSubscription` (make-before-break, jitter, per-attempt timeout, N attempts per window with one reserved for after expiry, fails closed with `AdmissionRenewalFailed`, keyframe requester follows the swap). A replacement may exceed the per-agent cap (8) only while its predecessor is older than 35% of the age, never above 2 x cap, so up to 4 A/V watches renew together. The server does NOT close a replaced "predecessor" (owner decision: two independent tabs must never terminate one another); the viewer application drops the old connection after the swap and the natural `0x4145` expiry is the backstop; `consumed_by` is accounting only (worst case: another tab consumes this tab's renewal exemption and the renewal is refused near the cap or reserve line, which degrades to break-before-make, never a close). Authenticated predecessor naming is a PROPOSAL only (`RENEWAL-PREDECESSOR-PROPOSAL.md`). **EXPLICIT EXCEPTION needing owner acceptance:** renewal makes one signer (Holochain zome) call per connection per renewal while media flows; no Holochain call happens for media objects or recovery. **Signer bound (enforced, with the limits stated):** the signer budget in `present_proof`: three sliding windows that must all have room - per SESSION id (8 per 60 s, 240 per hour; the key a publisher cannot rotate), per (publisher certificate, session) (8 and 120; additional, lower hourly cap) and process-wide (64 and 960). Sized for at most 4 audio+video watches (8 connections, 2 pins) and a PRODUCTION minimum admission age of 5 minutes (`MIN_ADMISSION_AGE`, 200 ms, is a test floor only; shorter ages are unsupported in production). Derivation: a renewal cycle is 0.65 to 0.75 x age (0.75 minus up to 0.10 jitter) = 195 to 225 s at 300 s, so 16.0 to 18.5 cycles per hour per connection: session 8 x 18.5 + 24 blip reconnects = 172 per hour (cap 240), pin 4 x 18.5 + 12 = 86 (cap 120); at the 15-minute default about 5.3 cycles per hour. Test: `four_av_watches_at_the_five_minute_minimum_age_fit_at_both_jitter_extremes` A hostile publisher that presents a NEW certificate per connection gets no fresh budget (MEASURED, nf_36c_signer_budget: 8 signatures in 30 attempts under 60 s). Limits: it is not a security boundary against a caller that signs directly; there is no per-subscriber fair share, so one reload loop in a process can use up the session budget and make other viewers of the same stream wait (bounded: each waits at most `max_budget_wait` per loss (see the failure-behaviour note in Known limitations) and then fails visibly); the budget is per process. When exhausted it returns the typed retryable `SignerBudgetExhausted { retry_after }` without calling the signer; renewal and reconnect layers wait (not a failed admission), cancellation still wins, and a wait longer than `max_budget_wait` (default 90 s) ends in a visible terminal error, never an hour-long silent sleep. MEASURED: `nf_36c_signer_budget`. The 100 ms spacing is a burst smoother, not a bound. The older redial-gate figures (7 in the first minute, 5-6 per minute, 14-16, 25-30) are UNMEASURED ESTIMATES. The node reconnect layer backs off exponentially after admission-coded closes (1 s doubling to 60 s, reset by a session that lived 10 s, never terminal for 0x4146/0x4147); an age expiry (0x4145) is retried unless it recurs within 5 s of a new session, which is terminal.

## 7. Reconnect and error classification (two phases)

Connect-time (`SetupError` in the error chain): `TransportUnavailable` (retry, jittered), `AdmissionTimeout`
(retry, bounded), `Cancelled` (do not retry), `UnsupportedPeerVersion` (do not retry; actionable message),
`PinMismatch` (our verifier rejected the presented certificate; the ONLY class carrying the "transport identity mismatch" marker; the endpoint may have rotated, so re-resolve the advertisement first, then retry at most once), `AuthRejected` (peer TLS alert or peer admission close at connect time; do not retry blindly). Any TLS alert generated locally other than unsupported-version is reported as `PinMismatch`.
Stream-time (from `recv()`): `0x4144` terminal refusals (`not-allowed`, `invalid-proof`, `wrong-verifier`,
`v1-unsupported`, `version-unsupported`, `revoked`): never retry. `0x4146` (admission deadline, overload, per-source cap, per-agent cap, duplicate connection: all retryable) retry with jitter.
`0x4147` re-admit once. Signer failure (conductor down) and plain transport loss surface as
`TransportLost` and ARE retried, which re-calls the zome signer. Local `AdmissionSetupError`
(identity mismatch, unpinned, self-verify failure) is terminal.
CLOSED (Phase 1 stabilisation, see [PHASE1-STABILISATION.md](../sprint36/PHASE1-STABILISATION.md)): the reconnect loop treats `AuthRejected`, `UnsupportedPeerVersion` and
a typed `AdmissionRefused` as terminal. The next paragraph is kept as history.
KNOWN MISMATCH (historical): `crates/node/src/reconnect.rs` currently retries every `NodeError` except
`AdmissionRefused`, including `AuthRejected`/`UnsupportedPeerVersion`. Codex must not rely on the
reconnect loop for terminal classification until that is reconciled (joint review item).
Do not show transport failures as "access denied".

## 8. Generation fencing and timeline

Each reconnect must carry a new generation in the application layer; discard audio/video objects
from earlier generations. `crates/realtime` fences its own sessions (global `conn_seq`) but does
not know about audio/video generations. Keep audio position = `start_sample / sample_rate` and use
`crates/media-timeline` for skew; arrival time must not drive sync.

## 9. Error classification

| Class | Source | Retry |
|---|---|---|
| Transport unavailable | `SetupError::TransportUnavailable` | yes, jittered |
| Identity mismatch | `SetupError::PinMismatch` ("transport identity mismatch" marker) | re-resolve advertisement, then at most once |
| Authentication rejected | `SetupError::AuthRejected`, `0x4144` not-allowed / invalid-proof / wrong-verifier / revoked | no |
| Admission timeout / overload | `SetupError::AdmissionTimeout`, `0x4146` (also per-source/per-agent caps) | yes, bounded |
| Local cancellation | `SetupError::Cancelled` (connect time or first `recv()`) | no |
| Unsupported peer / legacy v1 | `SetupError::UnsupportedPeerVersion`, `hm-admission/v1-unsupported`, `version-unsupported` | no; show actionable message |

(The section 7 two-phase rules are authoritative; this table is a summary.)

Transport failures are not evidence that access control worked; do not display them as "denied".

## 10. Outstanding security limitations

See `GATE-G1-REPORT.md`, `NF-H-TRANSPORT-NOTES.md`, `NF-H-VERIFICATION.md`, `F05-AND-SIGNING-EXPOSURE.md`.
Notably: per-agent cap of 8 admitted sessions (two publications sharing one `AccessControl` use 2 slots per device, so ~4 devices; anyone able to call the victim's signer can hold all 8); admitted per-source cap 64 (shared by users behind one IPv4/CGNAT, no per-agent cap on public sessions); agent keys can still reach warn-level logs through `NodeError::ConnectionFailed`/`EndpointNotFound`/hdk-bridge `InvalidResponse` text (`reconnect.rs:464`, R14 Low, release gate); no hard pre-admission memory cap (moq-transport buffers without a byte cap), pool
exhaustion from many distinct sources, no maximum admission age, local signing oracle reachable by
holders of app-interface credentials, allowlist visible in the DHT (F-05). This work does not
authorise internet-facing deployment.

## 11. Regression requirements for integration

Before merging any change touching the files in section 1: `admission`, `admission_v2`,
`admission_v2_dos`, `admission_v2_redaction`, `nf1_quic_transport`, `nf_h1_setup`, `live_fanout` and
`reconnect*` test targets pass, and the DNA hashes above are unchanged. `admission_v2_impaired` has a
documented residual flake (see `NF-H-VERIFICATION.md`).

## Reviewed commit

| Item | Value |
|---|---|
| Branch | `fix/network-admission-v2` |
| Code reviewed SHA (3.5B) | `faa19bc69d9ff442187a36d83b61d54efc441ec4` |
| Integration code SHA (3.6A, superseded) | `e8d2a2a` |
| Integration code SHA (3.6) | `0e60714063e1fdf6e2b743b964e7066284c5be7a` on `fix/network-admission-v2`. Independently reviewed (code reading) in rounds up to `0e60714`; hosted real-conductor evidence on `b237c49`. Later commits are docs only (check `git diff 0e60714..HEAD -- crates`). |
| Review | Fresh reviewers A and B, code reading; executed evidence in `NF-H-VERIFICATION*.md`; ledger and open findings in `SPRINT-3.5B-REPORT.md` |
| Cancel-aware subscribe | `MoqSubscribeNode::subscribe_with_cancel(track, cancel)` |

## 12. Sprint 3.6A contract (isolated integration only; NOT release, NOT internet exposure)

Everything here is code on `fix/network-admission-v2` at `e8d2a2a`. Tests are in `SPRINT-3.6A-REPORT.md`.

### 12.1 Cancellation (replaces the 3.5B limitation)
`subscribe_with_cancel(track, cancel)` now observes `cancel` in EVERY phase on public and private sessions:
transport establishment, namespace discovery, signing, admission wait and media reception. A cancelled subscription
ends with `SetupError::Cancelled` from `recv()`; the connection is closed (`hm-setup/cancelled`) and a cancelled or
dropped connection never registers later (tests: `nf_36a_cancel`). Plain `subscribe()` does not take a cancel.
Namespace readiness: `MoqLivePublication` announces during setup before it reads the peer, so a viewer may subscribe
right after connecting. `MoqPublishNode` (test-only) now announces before reading the peer; see its `publish()` doc.

### 12.2 One browser watch = two connections (audio + video)
Each `MoqLivePublication` has one track, one endpoint, one admission. Build ONE `AccessControl` and pass `access.clone()` to
both publications. Each connection is independent: a watch tears both down only because the application passes the SAME cancel
(for example `futures::FutureExt::shared()` over one oneshot) to both `subscribe_with_cancel` calls, or drops both. Cancelling one
leaves the other admitted. One `set_policy` revokes both (`0x4144`). Per-agent cap is 8 admitted sessions: 2 per watch, so 4 watches
per agent; a fifth is refused `0x4146` (retryable) on both connections. Each publication advertises its own endpoint and certificate
fingerprint (transport identity) through the existing directory advertisement. Do not reuse one fingerprint for two live listeners
unless the application owns that choice. Transport identity and Holochain identity stay separate.

### 12.3 Finite admission age and renewal (default 15 minutes)
- Private sessions only. Measured from the moment the viewer is registered. Separate from the session lease (`Session.expires_at`)
  and from the 3 s/5 s connection deadlines. Configure on the publisher with `AccessControl::with_max_admission_age(d)` or
  `set_max_admission_age(&self, d)`. `DEFAULT_MAX_ADMISSION_AGE` = 15 min; zero selects the default; values are clamped to 200 ms..24 h
  (the 200 ms floor exists for tests). There is no unlimited setting.
- Expiry closes the connection with `0x4145` `hm-admission/expired`: retryable ONCE with a fresh proof on a NEW connection.
  A proof is bound to one connection and is never reused. `0x4144` stays terminal; `0x4147` unchanged.
- The viewer cannot read the age from the wire. `RenewalPolicy::max_age` must match the publisher configuration.
- Recommended viewer path: `renewal::RenewingSubscription` (exported from `holochain_moq_realtime`). It starts a replacement
  (make-before-break) at about 65-75% of the age, swaps only after the replacement is admitted and delivered its first object,
  keeps serving the old connection if renewal fails, and fails closed with `AdmissionRenewalFailed` after expiry. Attempts are bounded
  per cycle. `keyframe_requester()` follows the swap. The first object after a swap may repeat the previous one: keep per-generation
  de-duplication in the application (section 8).
- Production viewers that use only `ReconnectingSubscriber` get break-before-make at expiry (a short gap plus a keyframe wait). Codex
  decides whether to adopt `RenewingSubscription`; it has no production caller yet.
- NO server-side break (Sprint 3.6 owner decision): the server never closes a "predecessor". Two tabs of one agent in the same
  scope cannot terminate each other. The overlap ends when the application drops the old connection (`RenewingSubscription` does
  after the swap) or at the natural `0x4145` expiry; a cohort never holds more than 2 x the per-agent cap. `consumed_by` is
  accounting only (see the worst case in the paragraph above and `RENEWAL-PREDECESSOR-PROPOSAL.md`).
- HOLOCHAIN EXCEPTION, NEEDS OWNER ACCEPTANCE: each renewal needs a fresh signature through the application signer, which is a
  Holochain zome call, while media is flowing. Media objects and keyframe recovery still make zero Holochain calls. If the conductor
  is down for longer than the renewal window, a private stream ends. The signer-call bound is enforced by the signer budget in `present_proof`: three sliding windows that must all have room - per SESSION id (8 per 60 s, 240 per hour; the key a publisher cannot rotate), per (publisher certificate, session) (8 and 120; additional, lower hourly cap) and process-wide (64 and 960). Sized for at most 4 audio+video watches (8 connections, 2 pins) and a PRODUCTION minimum admission age of 5 minutes (`MIN_ADMISSION_AGE`, 200 ms, is a test floor only; shorter ages are unsupported in production). Derivation: a renewal cycle is 0.65 to 0.75 x age (0.75 minus up to 0.10 jitter) = 195 to 225 s at 300 s, so 16.0 to 18.5 cycles per hour per connection: session 8 x 18.5 + 24 blip reconnects = 172 per hour (cap 240), pin 4 x 18.5 + 12 = 86 (cap 120); at the 15-minute default about 5.3 cycles per hour. Test: `four_av_watches_at_the_five_minute_minimum_age_fit_at_both_jitter_extremes` A hostile publisher that presents a NEW certificate per connection gets no fresh budget (MEASURED, nf_36c_signer_budget: 8 signatures in 30 attempts under 60 s). Limits: it is not a security boundary against a caller that signs directly; there is no per-subscriber fair share, so one reload loop in a process can use up the session budget and make other viewers of the same stream wait (bounded: each waits at most `max_budget_wait` per loss (see the failure-behaviour note in Known limitations) and then fails visibly); the budget is per process (constants `SIGNER_*` in `admission.rs`). When
  exhausted `present_proof` returns the typed `SignerBudgetExhausted { retry_after }` without calling the signer; the reconnect and
  renewal layers wait (at most `max_budget_wait`, default 90 s, IN TOTAL per loss across repeated `next()` calls, then fail visibly) and do not count it as a failed admission. `ReconnectingSubscriber` exposes the wait additively through `budget_throttle()`; it checks the session-level budget BEFORE dialling (the per-pin window is only known after the dial, so a per-pin refusal can still follow a dial: open limitation).

### 12.4 Reconnect classification (reconciliation, joint item with Codex)
`crates/node/src/reconnect.rs` is shared. Claude changed it: `0x4146`/`0x4147` use capped exponential backoff (1 s up to 60 s),
`0x4145` recurring within 5 s of a new session is terminal, and any session that presented a proof and ended in under 10 s goes through
the same backoff whatever the close code. `ReceiveLimitExceeded` is terminal (no redial). Other `NodeError` classes are still retried,
so the 3.5B mismatch for `AuthRejected` and `UnsupportedPeerVersion` is NOT closed. Codex must not rely on the loop for terminal
classification of those. A joint review is still needed. We did not edit Codex-owned crates.



### 12.3a Known limitations (release blockers)

> Phase 1 stabilisation changed M1, M2 and M3 below without raising any cap. Current behaviour and residual limits are in
> [PHASE1-STABILISATION.md](../sprint36/PHASE1-STABILISATION.md). The original text is kept as history.

These are DOCUMENTED, not fixed. The signer budget bounds Holochain signer calls from the viewer process; it does NOT protect availability and can reduce it under attack.

- **Sizing assumptions (F4).** The caps assume (1) the DEFAULT `RenewalPolicy` only: `validated()` accepts a renew fraction down to 0.5, which exceeds the session cap at a 300 s age (8 x 30 + 24 = 264 > 240); (2) SUCCESSFUL renewals only: retries after `0x4146` can add up to 8 x 4 x 12 = 384 per hour; (3) the 5-minute minimum age is documentation only, because `MIN_ADMISSION_AGE` is 200 ms in code; (4) at the 15-minute default and the 0.65 end of the jitter the figure is 6.2 cycles per hour per connection; (5) the process-wide cap supports about 4 sessions at the 5-minute maximum load. `renew_fraction` is not clamped in this pass.
- **Failure behaviour (F5).** When `retry_after` is larger than `max_budget_wait` (for example the hourly window), `ReconnectingSubscriber` fails at once and `RenewingSubscription` fails at expiry. A full process-wide window also blocks NEW private joins in the process. "A viewer waits at most `max_budget_wait` per loss and then fails visibly" holds only as far as the per-loss deadline is kept: it is cleared when the new session delivers its first object (signing happens in the session task after `establish()` returned), so a refusal that arrives through `recv()` continues the SAME loss deadline.
- **M1 (process-wide window).** The process-wide window (64 per minute, 960 per hour) can be consumed by hostile PRIVATE sessions that the viewer watches. Then every legitimate private renewal and reconnect in the process is refused and, after `max_budget_wait`, the affected streams fail terminally (`AdmissionRenewalFailed` or `Failed`). Recommended follow-up (not implemented): give renewals of connections that delivered media for at least 10 s a reserved share of the global window, or a fair per-session share.
- **M2 (per-session keying couples paths).** Keying the window per session couples relay and direct paths: a hostile relay can exhaust the budget that the honest direct path needs. Recommended follow-up (not implemented): key per (session, Holochain-authored endpoint advertisement) and apply a productive/unproductive split.
- **CI check to add:** `cargo tree -e features -p holochain-moq-app-web --release` (and for `holochain-moq-realtime`) must show no `test-insecure`. Run on this commit with `--locked`: zero occurrences for both packages.

### 12.5 Viewer memory and pool limits
`MoqSubscribeNode::with_receive_limits(ReceiveLimits)`: per-object 16 MiB, per-group 64 MiB / 20 000 objects, per-subscription
64 MiB / 20 000 objects and 64 open subgroups, stall timeout 10 s. A breach closes the connection and `recv()` returns
`ReceiveLimitExceeded`. `MoqPublishNode` (one endless subgroup) and direct `codec-av1` users with unbounded keyframe intervals must
use `ReceiveLimits::unlimited()` or higher limits. Datagram tracks are not covered. Publisher-side admitted pool: per source 64,
per IPv4 /24 256, per IPv6 /48 128, first-session reserve 12.5% with an aggregate cap of 4 per /24 or /48 inside the reserve. A shared
CGNAT /24 can be refused inside the reserve. All numbers are engineering defaults.

### 12.6 Files released to Codex (unchanged from section 1) and shared
Released: `crates/app-web`, `crates/app`, `crates/av-reconnect`, `crates/hdk-bridge`, `crates/screenshare`, `crates/holochain-e2e`,
browser lifecycle and UI. Shared: `crates/node/src/reconnect.rs` (Claude edits listed above; keep them). Claude: `crates/realtime/src/*`
security files and the `nf*`, `admission*`, `ns_readiness_race` tests. Frozen: `crates/protocol`, `dna/`, `dnas/`, root dependency versions.
No build lock was agreed with Codex; Claude uses `flock /mnt/holochain/build-cache/shared-build.lock`.

### 12.7 Still not verified (do not claim)
Real-conductor admission, identity and signing exposure (`REAL-CONDUCTOR-VERIFICATION-PLAN.md`), F-05 mitigation, release-profile memory,
IPv6 beyond unit tests, browser and physical QA, real-QUIC reconnect-gate test through `next()` (needs a dev dependency we may not add).

## 13. Sprint 3.6 changes (supersedes section 12 where different)

- **No predecessor eviction.** The server never closes another connection when a replacement registers. Section 12.3's "server-side break" and the 30 s grace no longer exist. Teardown of the replaced connection is application-owned: `RenewingSubscription` drops the old connection after the swap; every session still ends at its `0x4145` admission age and by `set_policy`. Two independent tabs never close one another. A second tab near the reserve line can consume a renewal exemption and have its own renewal refused (retryable `0x4146`); it never causes a close.
- **Signer budget (replaces the single 8/60 s per (pin, session) rule).** Three windows checked before every signer call: per session id 8 per 60 s and 240 per hour; per (pin, session) 8 per 60 s and 120 per hour; process-wide 64 per 60 s and 960 per hour. An exhausted budget returns `SignerBudgetExhausted{retry_after}` without calling the signer, is retryable, and honours cancel. `ReconnectingSubscriber::with_max_budget_wait` (default 90 s, 65 to 300 s) bounds waiting per loss; `budget_throttle()` exposes the waiting state. These bound signer calls from the viewer process; they do not protect availability (see 12.3a and `NF-H-TRANSPORT-NOTES.md`). Supported minimum admission age for production is 5 minutes (documentation only; the code floor is 200 ms for tests).
- **Reconnect gate** (`crates/node/src/reconnect.rs`, shared): any session that presented a proof and ended in under 10 s backs off exponentially (1 s to 60 s) whatever the close code; `0x4146`/`0x4147` never terminal; `0x4145` recurring within 5 s of a new session is terminal; `ReceiveLimitExceeded` is terminal; `shutdown()` clears waits. `AuthRejected` and `UnsupportedPeerVersion` are terminal as of the consolidated integration (this note previously said they were retried).
- **Reserve renewals** are capped at 2 per source and count against the /24 or /48 aggregate; a mark releases only when a same-source permit drops.
- **Audio and video.** Use ONE `AccessControl` for two publications (works today, tested) or, preferably after approval, one publication with a second audio track on one admitted connection: `AUDIOVISUAL-PUBLICATION-ARCHITECTURE.md`. Do not rely on two endpoints per agent in the directory: it returns one live endpoint per agent.
- **Real-conductor evidence:** `REAL-CONDUCTOR-RESULTS.md` (RC-1..RC-11 passed or recorded expected exposures at `b237c49`). Do not claim invitation privacy.
- **File ownership and build lock:** unchanged from section 12.6, plus: Claude edited `crates/app-web/Cargo.toml` (test-only dev-dependency feature `test-insecure` on `holochain-moq-realtime`) and added one `relax_signer_budget_for_tests()` call in `crates/app-web/src/tests.rs`. Codex must confirm or replace it. Codex has not yet agreed the shared build lock `/mnt/holochain/build-cache/shared-build.lock`; Claude uses it for all heavy local builds.
- **CI check to add:** `cargo tree -e features -p holochain-moq-app-web --release` must not list `test-insecure`.
