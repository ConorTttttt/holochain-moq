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
| F-05: private allowlists are readable by every network member, permanently | Medium | `Session.allowed` is a public entry | Private sessions now publish an empty list; the publisher keeps the real one ([decision 3](OWNER-DECISIONS.md)). Older lists stay readable | Fixed later (2026-12-29) |
| Signing oracle: whoever reaches the conductor admin port can be admitted as the user | Medium | The zome signs any 32-byte challenge; app credentials cover all functions | None. See section 2 | Owner decision |
| A viewer of ended private session A may be shown public session B of the same publisher, labelled as A | Low | Namespace and track are constants and a public publisher never sees the session id | One namespace per session, checked by the viewer (decision 5, approved 2026-12-29) | Fixed for upgraded publishers |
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
| Passive network member reads the allowlist | DHT | The record names no invitee (since 2026-12-29). **The session itself is not hidden** | Lists from older versions, publisher, times, addresses and certificate fingerprints are visible and permanent | Accepted residual |
| Web page drives the local control page | Browser origin | Host and Origin guard, no framing, per-watch bearer token | A browser extension or local process | Accept |
| Revoked or expired viewer keeps receiving | Publisher registry | Policy re-check under lock at registration, close on revocation, maximum admission age (15 min) | Objects already queued, for up to 50 ms | Accept |
| Resource use before admission | Publisher socket | 256 handshakes, 128 sessions, 8 per source, 3 s and 5 s deadlines, 128 KiB receive window | Distributed sources can fill the pool; `moq-transport` has no byte cap of its own | Accept for isolated use; release gate for internet exposure |
| Terminal refusal hidden as a connectivity failure | Reconnect loop | Typed causes only, refusals stop at once | None known | Keep tests |

## 3. Architectural decision: audio and video publication

Status: **Approved by the owner on 2026-12-29. Implemented in `crates/realtime` only; no application uses it yet.** Two separate connections remain an option: see decision 2 in
[OWNER-DECISIONS.md](OWNER-DECISIONS.md).

Decision: one publication and one QUIC endpoint carry video on `Session.track` and audio on `<Session.track>.audio`, under a single
admission. The options and interfaces are in
[AUDIOVISUAL-PUBLICATION-ARCHITECTURE.md](../network-foundations/AUDIOVISUAL-PUBLICATION-ARCHITECTURE.md) (Option B).

Why: the directory returns one live endpoint per agent, so a second endpoint cannot be found. One admission gives both tracks the
same expiry and revocation and halves the number of signatures.

Compatibility: the DNA, the `Session` record, ALPN and packet framing stay as they are. Old viewers do not ask for the audio track.
A new viewer on an old publisher gets no audio track, and the implementation must report that as "no audio" and keep the video:
today a failed subscribe ends the session. The track name is a new wire convention, which is why it needed approval.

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
| Publisher memory grows over 400 000 objects (`retention`, once by 249 MiB) | **Production defect confirmed** (existed before); that it caused this failure is likely, not shown | The test itself: idle 0/20, load 4 0/4, load 8 0/4. See "Publisher memory" below | **Fixed**, limits to be confirmed by the owner. The test's failure itself was never reproduced |
| SVT packet handoff took 630 ms | **Not tested** | These tests skip here: `libSvtAv1Enc.so.2` is missing | Needs a host with the library |
| Sharer restart test cannot rebind its address (hosted run 51213411252) | Test defect | The port is held for QUIC's closing period: 3090 ms measured once, about 110 ms otherwise. The test allowed 2 s | The test waits up to 6 s and reports the bind error. A real user who restarts a share on the same fixed port at once can meet the same delay |
| `an_abandoned_watch_records_why` | Test defect (existed before) | 1/25 idle. Fails every time when the gap between two log events is widened | Waits for the second event; 0/60 |
| `p1_distinct_source_pool_pressure_and_recovery`: 42 refusals counted instead of 40 | **Unresolved**, existed before | Alone on an idle host: 4 of 14 runs on `1a608ff`, 1 of 14 with the memory fix. The count of refusals, or of connections the clients saw, is one or two above the expected number. A repeated first packet of a refused client may be counted twice; not proven | Open. The test's figures were not relaxed |
| Same test: 129 connections held instead of 128 (hosted job 162907184703) | Test timing | Filling the pool took 3034 ms, longer than the 3 s handshake deadline. A slot expired and a later source took it: 129 over time, not at once | The test uses a 12 s deadline; its figures are unchanged |
| `cancellation_wins_over_the_signing_wait` (hosted 51384923940 on `1a608ff`) | Test defect (existed before) | The test assumed that viewer A signs before viewer B. Forcing B first gives the same error every time: B had signed and was closed by the publisher before the cancel came | B now starts after A has signed; same checks |
| `nf_h35_fixes`: two cases fail locally | Environment | They bind `[::]:0`; this host has no IPv6 | Unchanged; evidence comes from hosted CI |
| A Holochain test program dies after its tests passed: `screenshare` (hosted 47581674345 on `a1c50dc`), `dna_sweettest` (51222584271 on `ad4f173`), later `holochain_to_moq` and `screenshare` again | Test-only exit race between OpenSSL and SQLCipher worker threads; reproduced outside the test programs | See "Crash at exit" below | Exit cleanup turned off in the test programs |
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

**Before the fix:**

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
- An honest viewer on a link slower than the stream takes the same path.
- By reading, unsubscribing without closing the connection does not release what is already waiting.

It was **High** for streams that untrusted viewers can reach, and existed before this branch.

**Fix.** Each viewer now reads a track of its own (`crates/realtime/src/viewer_track.rs`). It gets one group at a time, the next one when the
one before is written. The others wait in a queue: above 2 s or 16 MiB only the newest is kept. If one group is still not written after 30 s, the
connection is closed with the existing retryable code, never as an admission refusal, and everything it held is released. The send buffer that
quinn keeps for each viewer is limited to 1 MiB instead of 10 MB; the review of the fix found that gap. Limits and reasons: decision 8.

**A second defect, fixed with it: slow viewers were disconnected at random.** With several groups waiting, `moq-transport` and quinn can send a newer
group before an older one, without any packet loss. The receiving side then cancels the whole subscription, reported as a lost connection.
Handing over one group at a time keeps the order.

Measured over real QUIC, at most 2 MB/s, slow link limited to 0.4 MB/s without packet loss (`tests/viewer_backlog.rs`; all its tests fail on
the old code):

| Viewer | Before | After |
|---|---|---|
| Accepts no more streams | 2,282 of 2,371 groups held after 8 s, growing | At most 583 to 593 held, constant; closed after 30 s and released. The normal viewer beside it received over 90 % of the groups |
| Honest, slow link, groups of 4,000 bytes | 1,808 held after 8 s and 3,501 after 15 s; in 3 of 5 runs disconnected | About 610 held, constant; connected in 3 of 3 runs, with gaps |
| Honest, slow link, groups of 100,000 bytes | Disconnected (1 of 1 run) | About 43 held, constant; connected in 3 of 3 runs, with gaps |

Limits of the fix: the byte limit is checked between groups, so one group can exceed it. The newest group is not counted, because the
publication holds it anyway. Real slow networks were not tested.

**Known, not changed:** on a slow link, many small groups are written but never reach the application, probably because quinn sends the
open streams in turn and the receiver only takes the latest group. A viewer received 203 to 754 of about 4,550 groups. The old code did the same.

### Packet loss ends the subscription

**Fixed after this report**, see decision 9 in [OWNER-DECISIONS.md](OWNER-DECISIONS.md). The text below describes the state before the fix.

**High, existed before, not fixed.** When a lost packet lets a group arrive after a newer one, the receiving `moq-transport` 0.16.2 cancels the
whole subscription (`serve/subgroup.rs`: the writer for an older group has no reader, so the first write fails). The viewer sees a lost
connection and has to reconnect. Measured with a temporary test that is not in the
repository; loss (random, towards the viewer) and a 50 ms round trip were simulated on one host:

| Stream | Loss | Subscriptions ended |
|---|---|---|
| One 200-byte group every 20 ms (like audio) | none | 0 of 5 in 30 s |
| The same | 1 % | **5 of 5, after 2.8 to 6.1 s** |
| One 10 kB group every 33 ms (every frame a keyframe) | 1 % | **5 of 5, after 0.1 to 5.3 s** |
| One 60 kB group every 200 ms | 1 % | 0 of 5 in 35 s |

Audio sends one packet per group and is hit hardest. On private streams each reconnect also costs a signature. This blocks use on real
networks. The last row does not mean that video is safe: a longer round trip or a burst of losses can still set it off (by reading).
The publisher cannot fully prevent it: the receiver has to ignore a late group instead. See decision 9.

### Crash at exit

Four hosted runs from 5 to 29 December ended with SIGSEGV or a glibc heap error ("double free or corruption", "munmap_chunk(): invalid
pointer") after `test result: ok`, in three different test programs.

Dropping a `SweetConductor` only starts its shutdown and nobody waits for it, and the SQLite worker threads are never joined. The program
can therefore exit while they still close their databases. OpenSSL, which SQLCipher uses, then frees its per-thread state in an exit
handler while those threads use or free the same state.

A C program with the locked OpenSSL and SQLCipher versions and the same thread pattern crashed in 33 of 250 runs, with the same messages.
Joining the threads first, or `OPENSSL_INIT_NO_ATEXIT`, gave 0 of 250 each. 13 of 14 core files had the crashing thread in OpenSSL's exit
or thread cleanup. The crash itself was not captured in a hosted test program: no core file was kept.

The test programs now create conductors through `tests/common/conductors.rs`, which sets that option first.

### Notes

The abort needs a dial that quinn has received but the accept loop has not taken at the moment the server stops. Sessions that finished
their handshake but were never taken can also keep the port open for up to 5 s after a stop. That is unchanged. A dial caught in quinn's
queue at that moment gets no answer and runs into its 10 s connect timeout if other viewers keep the endpoint alive. Agent keys in
directory mismatch errors can still reach local diagnostics; only the errors for submitted allowlists are left out.

## 6. Release gates

| Gate | Status |
|---|---|
| Protected paths, DNA hashes, supply-chain pins, workflow policy | PASS |
| Independent reviews: no open Critical or High finding | **NOT MET**: the packet-loss defect (High, existed before) is open. In the changes themselves none is open. Code reading by separate review agents, not by people. The memory fix was reviewed in several passes; two High findings (quinn's send buffer, groups sent out of order) led to changes |
| Linux workspace and frontend in hosted CI | The result for the final revision is in the pull request. Passed on `4863505` (run 51373843452); failed on `1a608ff` in one test with a race, see section 5 |
| Browser QA in hosted CI | PASS (`1a608ff`, run 51384923931); final revision in the pull request |
| Holochain E2E in hosted CI | The result for the final revision is in the pull request. Failed on `ad4f173` (run 51222584271, both failures explained in section 5 as far as known); passed on `bc7a25a` and `de1b472` (run 51230961147). A pass does not close either finding |
| Windows native build and tests | PASS with the approved pin (`1a608ff`, run 51384923882). Details: [LIBSODIUM-WINDOWS-PIN.md](LIBSODIUM-WINDOWS-PIN.md) |
| Publisher memory limit per viewer | Implemented and tested; **the owner has to confirm the limits** (decision 8) |
| Viewers stay connected when packets are lost | Fixed after this report with a patched `moq-transport`; see decision 9. Tested with simulated loss only |
| Physical camera, microphone, hardware codecs, A/V skew | NOT RUN |
| Real networks between machines, relays, IPv6 outside hosted CI | NOT RUN |
| Private-session metadata confidentiality | NOT PROVIDED by design; owner decision |
| Owner approval, merge, release | NOT REQUESTED here |

## 7. Decisions for the owner

The options, recommendations and compatibility are in [OWNER-DECISIONS.md](OWNER-DECISIONS.md), with the same numbers. Only 6 is
approved. 8 was requested and is implemented. Of the others only the signer model is on this branch.

1. Accept the signer fair-share model for isolated testing. It protects eight sessions; a ninth can be starved.
2. Approve one endpoint with separate video and audio tracks, after decision 5.
3. Allowlists: decided and implemented on 2026-12-29, see decision 3.
4. Approve splitting the app credential. Listing the functions in one credential gains almost nothing, because the app uses all of them.
5. Approve one namespace per session.
6. Windows libsodium pin: **approved and applied**.
7. Approve an assessment of a Holochain upgrade (0.7.0 lacks later security fixes).
8. Confirm the limits for viewers that fall too far behind.
9. Approve a change to `moq-transport` so that packet loss does not end a subscription.
