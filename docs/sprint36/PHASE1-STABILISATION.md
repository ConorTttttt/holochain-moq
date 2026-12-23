# Phase 1: integration stabilisation and security closure

Base: `integration/sprint36-media-performance` (#27) at `a6ddaf66133f7db1ff4d1d8bddc6f18736c4474f`.
Branch: `fix/sprint36-phase1-stabilisation`. Test counts and CI links for the final revision are in the pull request.
Nothing here approves a release, a merge or a public deployment.

## 1. Security closure

Status words: **Fixed** (code changed, regression test), **Owner decision** (needs approval, not changed),
**Accepted residual** (documented limit; the owner may still choose otherwise).

| Finding | Severity | Root cause | Action | Status |
|---|---|---|---|---|
| M1: a few hostile private sessions use up the process-wide signer window | Medium | The window was first come, first served | Each session has a guarantee (4 per minute, 60 per hour). Use above it is borrowed from what is left after 8 guarantees. No cap was raised | Fixed for up to 8 sessions, for the first 60 signatures per hour of each |
| M2: a hostile relay uses up the session window the direct path needs | Medium | Both paths share one window | A relay dialled after a failed direct attempt gets at most 6 of 8 per minute and 180 of 240 per hour. A refusal limited to one path is retried after at most 15 s | Fixed within the session window (see the residual below) |
| M3: an old budget deadline fails a later, unrelated loss | Medium | Only the first object of a new session cleared it | A session that lasted 10 s also ends the previous loss. Budget refusals and short sessions keep the deadline | Fixed |
| A viewer that dials while the publisher stops could abort the publisher's whole process | High (existed since #16) | Dropping the server removed quinn's server config; quinn-proto 0.11.14 unwraps it for a connection received but not yet accepted, and the panic poisons the endpoint lock | A config that refuses new connections is installed instead | Fixed |
| A typed admission refusal could be classified as retryable during setup | Medium | Two classifiers disagreed | Both treat it as terminal | Fixed |
| The session list poll held the app lock across a conductor call, so a slow DHT read stopped live video and audio | High (existed before) | `GET /api/sessions` awaited discovery under the lock both media sockets need | The lock is released before the call | Fixed |
| A connection attempt had no time limit (a directory call may never answer) | Low | Only the gaps between attempts were bounded | 40 s per attempt; a hang ends the reconnection visibly | Fixed |
| The control page could be framed by another site (clickjacking) | Medium (existed before) | No framing headers | `X-Frame-Options: DENY` and `frame-ancestors 'none'` on every response | Fixed |
| Agent keys in warning logs and diagnostics (R14) | Low | Error texts included them | Removed from peer, bridge and invalid-input texts. `Debug` output of the typed errors still has them | Fixed |
| An audio socket waited for the app lock before closing | Low | Cancellation not observed while waiting | It now is, as for video | Fixed |
| The share form did not say that the allowlist is public | Medium | Missing text | Stated next to the field | Fixed (text only) |
| F-05: private allowlists are readable by every network member, permanently | Medium | `Session.allowed` is a public entry | None. Hiding it needs a DNA or invitation design | Owner decision |
| Signing oracle: whoever reaches the conductor admin port can be admitted as the user | Medium | The zome signs any 32-byte challenge; app credentials cover all functions | None. See section 2 | Owner decision |
| A viewer of ended private session A may be shown public session B of the same publisher, labelled as A | Low | Namespace and track are constants and a public publisher never sees the session id | None. A per-session namespace is a wire convention | Owner decision |
| More than 8 sessions signing in one hour are not all guaranteed; tabs of one session share its window; budgets are per process | Low | Fixed budgets | Documented in `admission.rs` | Accepted residual |
| A hostile relay plus other hostile sessions that borrow the whole pool can still make the direct path wait in the process-wide window | Low | Relay signatures count against the session's guarantee | Documented in `admission.rs` | Accepted residual |
| With five sessions at the documented maximum load (172 per hour each) some are refused although the 960 ceiling has room | Low | Price of the M1 guarantee | Documented. The documented design load is 4 such sessions | Accepted residual |
| "Lasted 10 s" is measured until the caller notices the loss and does not prove admission | Low | The viewer gets no admission acknowledgement | Documented. Signature caps hold regardless | Accepted residual |
| A same-/24 renewer can occupy reserve marks; a second tab can use a renewal exemption | Low | No authenticated predecessor name | `RENEWAL-PREDECESSOR-PROPOSAL.md` | Accepted residual |
| Any local tab or process can read state and stop a share | Low | Loopback trust model | None | Accepted residual |

Unchanged and checked by reading and by existing tests: admission v1 is refused, both ends bind the proof to the TLS exporter
and the certificate, the full-certificate pin is checked in TLS and again before signing, session tickets and 0-RTT are off,
and `0x4144` is terminal.

## 2. Threat model update

| Attack | Boundary | Control | Residual risk | Treatment |
|---|---|---|---|---|
| Publisher closes sessions to force signatures | Viewer process to its conductor | Session, pin and process ceilings; exponential redial gate | A stream can wait up to 90 s and then fail visibly | Accept |
| Several hostile sessions starve a good one | Between watched sessions | Fixed guarantee per session | More than 8 sessions; budget per process | Accept, revisit before many-session viewers |
| Hostile relay drains the direct path | Between paths of one session | Fallback share | The relay may still cost 6 signatures a minute | Accept |
| Proof forwarded or replayed to another publisher | TLS channel | Exporter and certificate binding, role, session id | None known | Keep tests |
| Local process uses the conductor admin port to sign | Host user account | Loopback bind, origin check, domain-separated context | Full impersonation of that agent on a shared host | Owner decision: split the app credential (helps against a stolen credential only), dedicated OS user |
| Passive network member reads the allowlist | DHT | None. **Private means access-controlled, not hidden** | Invitees, publisher, times, addresses and certificate fingerprints are visible and permanent | Owner decision |
| Web page drives the local control page | Browser origin | Host and Origin guard, no framing, per-watch bearer token | A browser extension or local process | Accept |
| Revoked or expired viewer keeps receiving | Publisher registry | Policy re-check under lock at registration, close on revocation, maximum admission age (15 min) | Objects already queued, for up to 50 ms | Accept |
| Resource use before admission | Publisher socket | 256 handshakes, 128 sessions, 8 per source, 3 s and 5 s deadlines, 128 KiB receive window | Distributed sources can fill the pool; `moq-transport` has no byte cap of its own | Accept for isolated use; release gate for internet exposure |
| Terminal refusal hidden as a connectivity failure | Reconnect loop | Typed causes only, refusals stop at once | None known | Keep tests |

## 3. Architectural decision: audio and video publication

Status: **PROPOSED, needs owner approval. Not implemented.**

Decision: one publication and one QUIC endpoint carry video on `Session.track` and audio on `<Session.track>.audio`, under a single
admission. The options and interfaces are in
[AUDIOVISUAL-PUBLICATION-ARCHITECTURE.md](../network-foundations/AUDIOVISUAL-PUBLICATION-ARCHITECTURE.md) (Option B).

Why: the directory returns one live endpoint per agent, so a second endpoint cannot be found. One admission gives both tracks the
same expiry and revocation and halves the number of signatures.

Compatibility: the DNA, the `Session` record, ALPN and packet framing stay as they are. Old viewers do not ask for the audio track.
A new viewer on an old publisher gets no audio track, and the implementation must report that as "no audio" and keep the video:
today a failed subscribe ends the session. The track name is a new wire convention, which is why approval is needed.

Conditions before implementation: settle how a viewer of A is kept from B (section 1); close the audio socket when the video ends
even if audio keeps arriving (`audio_ws.rs` waits for an empty queue, unreachable today); share receive limits so that audio
groups cannot evict video; check length and collisions of the derived name.

Today production always reports "no audio track", so audio cannot be attached to the wrong session.

## 4. Compatibility

- `dna/`, `dnas/`, `crates/protocol/`, root `Cargo.toml` and `Cargo.lock`: no difference from #27. Both DNA hashes were recomputed.
- Relative to #7, #21 added a direct `web-transport-quinn =0.11.12` dependency and admission v2. Private streams therefore need both
  ends upgraded; an old and a new peer refuse each other with a terminal error. Public streams interoperate.
- No media framing, codec id, close code, ALPN or HTTP body changed on this branch.
- New Rust API: `MoqSubscribeNode::as_relay_fallback`, `App::shared_node`, `NodeError::AttemptTimedOut`, `SIGNER_GUARANTEED_*`,
  `SIGNER_FALLBACK_*`, `SIGNER_FAIR_SESSIONS`. `NodeError` is not `non_exhaustive`, so an outside exhaustive match must add the variant.
- Live encoder, hardware decoding and the browser worker keep their previous defaults.

## 5. Reliability findings

Local host: 4 cores, no IPv6. "Load N" means N busy loops beside the test. Counts are failed runs / runs.

| Failure | Class | Evidence | Result |
|---|---|---|---|
| Publisher process aborts when a viewer redials during shutdown | **Production defect**, not a regression of #27 | 2/111 runs of the screenshare suite ended in SIGABRT; a deterministic test aborts on the old code every time | Fixed; 0/147 afterwards |
| Audio quality below target under load (`audio_transport`) | Test defect plus host overload | Load 8: 15/15 before. The score counted concealment frames as received audio | Score uses received frames, same thresholds. At least 600 of 700 must be received and 300 scored. Final test: idle 0/10, load 4 0/8, load 8 0/8. An earlier version failed 1/8 at load 8 (62 packets really skipped), so it is **not immune to overload** |
| Audio concealment-cap case ends in a lost transport | **Unresolved** | Not reproduced in any of the runs above | Watch. Likely the fixed 300 ms linger plus 500 ms drain under starvation |
| Fast viewer asks for a keyframe during slow-viewer overload (`recovery_transport`) | **Unresolved** | Not reproduced: idle 0/25, load 4 0/8, load 8 0/8. The fast viewer has the same 256-object queue as the slow one, so a starved host can overflow it too; then asking for a keyframe is correct behaviour. Whether that happened is not recorded | Watch |
| Publisher memory grows over 400 000 objects (`retention`, once by 249 MiB) | **Production defect confirmed** (existed before); that it caused this failure is likely, not shown | The test itself: idle 0/20, load 4 0/4, load 8 0/4. See "Publisher memory" below | **Open**, owner decision |
| SVT packet handoff took 630 ms | **Not tested** | These tests skip here: `libSvtAv1Enc.so.2` is missing | Needs a host with the library |
| Sharer restart test cannot rebind its address (hosted run 51213411252) | Test defect | The port is held for QUIC's closing period: 3090 ms measured once, about 110 ms otherwise. The test allowed 2 s | The test waits up to 6 s and reports the bind error. A real user who restarts a share on the same fixed port at once can meet the same delay |
| `an_abandoned_watch_records_why` | Test defect (existed before) | 1/25 idle. Fails every time when the gap between two log events is widened | Waits for the second event; 0/60 |
| `nf_h35_fixes`: two cases fail locally | Environment | They bind `[::]:0`; this host has no IPv6 | Unchanged; evidence comes from hosted CI |
| `dna_sweettest` process ends in SIGSEGV after its tests passed (hosted 47581674345 on `a1c50dc`, 51222584271 on `ad4f173`) | **Unresolved**; unsafe exit of the test conductor suspected | See "Crash at exit" below | Open |
| `social_dna_persists_across_conductor_restart`: `get_links response channel dropped` (hosted 47670469629, 51222584271) | **Root cause found**: defect in kitsune2, set off by the test helper | See "Restart failure" below | Test fixed, 5/5 locally (2/2 complete runs failed before). **The kitsune2 defect remains** |
| `v2_viewer_vs_v1_publisher_shows_upgrade_hint`: proof not seen by the fake publisher | **Unresolved** | One failure in a full local workspace run, then 0/140 alone. The refusal itself was right; the fake publisher read no proof and hid the reason. Whole file again: idle 0/4, load 4 0/6, load 8 0/6 | Watch. The fake publisher now prints the reason |
| Directory discovery, screenshare E2E crash | **Unresolved** | Not reproduced. The SIGABRT above shows no link to the SIGSEGV at exit | Watch |

### Restart failure

A traced local failure shows the chain. The request of the restarted node arrives at its peer. The peer has no access decision for the
node's new address, treats it as blocked, drops the request, and the caller gives up after the 60 s request timeout.

The decision is missing because kitsune2 0.5.1 keeps an index of agents by address and overwrites it with **whichever record is written
last, not the newest** (`core_known_peers.rs`). `exchange_peer_info` in Holochain's test kit inserts the records from before and after the
restart together, in random order. A small program against the locked version confirms it: order old, new is granted; new, old is not.
That explains why it failed at random. The hosted logs have the same error and duration but not the trace, so the match there is inferred.

The test now hands over only the current records; its checks and time limits are unchanged. **Product risk:** the same could happen if a
stale and a current record of one agent arrive together or at the same time from the network. That was not observed. Such a peer stays
blocked until a newer record arrives. kitsune2 0.5.4 has the same code, so an upgrade does not help; it should be reported upstream.

### Publisher memory

`moq-transport` 0.16.2 starts one task for every group a session sees and puts no limit on them (`serve_subgroups`). A task that cannot open
a stream keeps its group. A viewer that gives the publisher no new streams therefore makes it hold the whole stream from then on.
Live objects were counted exactly with a temporary test; process memory hides part of it. One object of 4,000 bytes per group, evenly
paced at about 300 groups per second:

| Viewer | Groups sent | Objects still held |
|---|---|---|
| Reads normally | 4,000 | 1 |
| Connected, accepts no more streams | 8,000 | **7,901** |

That is the full media rate: a 5 Mbit/s stream would cost about 2 GB an hour for each such viewer (calculated, not measured). When groups
are sent in bursts, as the `retention` test does, a session skips most of them: 1 held for a normal viewer, 4,791 and 28,125 of 100,000
for a frozen one in two runs. That test can therefore fail when its viewer is starved, but only sometimes.

- The memory is released when the connection closes. By configuration a frozen viewer is closed after 10 s without a sign of life.
- A connected one is not closed on a public stream. A private session ends at its admission age (15 minutes by default).
- By reading, an honest viewer on a link slower than the stream takes the same path. This was not measured.
- By reading, unsubscribing without closing the connection does not release what is already waiting.

**High** for streams that untrusted viewers can reach and a release blocker there; Medium for isolated tests. It existed before this branch.
Not fixed here: the publisher needs a limit and a policy for viewers that fall behind, or a changed `moq-transport` (protected lock
file). See decision 8.

### Crash at exit

Both crashes came after `test result: ok`, on the two slowest of 11 compared hosted runs (`dna_sweettest` took 1276 s and 1314 s, 613 to
929 s elsewhere) with identical test programs. One is from 5 December, so this kind of crash existed before this branch.

By reading: dropping a `SweetConductor` only starts its shutdown and nobody waits for it, and the SQLite worker threads are never joined.
A process can therefore exit while they still work, and OpenSSL, which SQLCipher uses, frees its state at exit. That would fit a slow
host. It is **not proven**: there is no core file. An experiment kept
`dna_sweettest` alive for 8 s after its exit handlers, where OpenSSL cleans up. All 12 tests passed and it did not crash, but **392 SQLite
threads were still alive** then, all idle. A crash would need one of them to be working at that moment, which was not reproduced. The production conductor is a separate process, so
this path is only in the tests; whether a real conductor can crash the same way at shutdown was not examined.

### Notes

The abort needs a dial that quinn has received but the accept loop has not taken at the moment the server stops. Sessions that finished
their handshake but were never taken can also keep the port open for up to 5 s after a stop. That is unchanged. A dial caught in quinn's
queue at that moment gets no answer and runs into its 10 s connect timeout if other viewers keep the endpoint alive. Agent keys in
directory mismatch errors can still reach local diagnostics; only the errors for submitted allowlists are left out.

## 6. Release gates

| Gate | Status |
|---|---|
| Protected paths, DNA hashes, supply-chain pins, workflow policy | PASS |
| Independent reviews: no open Critical or High finding | PASS. Code reading by separate review agents, not by people. The last one covered everything after the earlier reviews, in two passes. Its Medium findings (a credential plan that could have cut off a second instance, and a memory measurement that understated the growth) and Low findings were corrected; those last text corrections were not reviewed again |
| Linux workspace and frontend in hosted CI | PASS (`4863505`, run 51373843452) |
| Browser QA in hosted CI | PASS (`4863505`, run 51373843538) |
| Holochain E2E in hosted CI | The result for the final revision is in the pull request. Failed on `ad4f173` (run 51222584271, both failures explained in section 5 as far as known); passed on `bc7a25a` and `de1b472` (run 51230961147). A pass does not close either finding |
| Windows native build and tests | **BLOCKED**, waiting for the owner. Upstream replaced the pinned archive. Verification and a proposed pin: [LIBSODIUM-WINDOWS-PIN.md](LIBSODIUM-WINDOWS-PIN.md) |
| Publisher memory limit per viewer | **OPEN DEFECT**, see section 5 |
| Physical camera, microphone, hardware codecs, A/V skew | NOT RUN |
| Real networks between machines, relays, IPv6 outside hosted CI | NOT RUN |
| Private-session metadata confidentiality | NOT PROVIDED by design; owner decision |
| Owner approval, merge, release | NOT REQUESTED here |

## 7. Decisions for the owner

The options, recommendations and compatibility are in [OWNER-DECISIONS.md](OWNER-DECISIONS.md), with the same numbers. None is
implemented beyond the signer model already on this branch, and none is approved.

1. Accept the signer fair-share model for isolated testing. It protects eight sessions; a ninth can be starved.
2. Approve one endpoint with separate video and audio tracks, after decision 5.
3. Keep the allowlist disclosure and approve a separate design for private lists.
4. Approve splitting the app credential. Listing the functions in one credential gains almost nothing, because the app uses all of them.
5. Approve one namespace per session.
6. Authorise the proposed Windows libsodium pin.
7. Approve an assessment of a Holochain upgrade (0.7.0 lacks later security fixes).
8. Approve a limit for viewers that fall too far behind.
