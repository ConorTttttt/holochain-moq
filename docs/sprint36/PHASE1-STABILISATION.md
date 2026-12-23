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
| Local process uses the conductor admin port to sign | Host user account | Loopback bind, origin check, domain-separated context | Full impersonation of that agent on a shared host | Owner decision: limit the app credential to the functions it uses (helps against a stolen credential only), dedicated OS user |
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
| Audio quality below target under load (`audio_transport`) | Test defect plus host overload | Load 8: 15/15 before. The score counted concealment frames as received audio. Received audio alone was 20 to 24 dB | Score uses received frames, same thresholds, minimum of received frames added. Idle 0/10, load 4 0/8, load 8 1/8 (62 of 700 packets really skipped). **Not immune to overload** |
| Audio concealment-cap case ends in a lost transport | **Unresolved** | Not reproduced in any of the runs above | Watch. Likely the fixed 300 ms linger plus 500 ms drain under starvation |
| Fast viewer asks for a keyframe during slow-viewer overload (`recovery_transport`) | **Unresolved** | Not reproduced: idle 0/25, load 4 0/8, load 8 0/8 | Watch |
| Publisher memory grows over 400 000 objects (`retention`) | **Unresolved** | Not reproduced: idle 0/20, load 4 0/4, load 8 0/4, original 20 MiB limit | Watch |
| SVT packet handoff took 630 ms | **Not tested** | These tests skip here: `libSvtAv1Enc.so.2` is missing | Needs a host with the library |
| Sharer restart test cannot rebind its address (hosted run 51213411252) | Test defect | The port is held for QUIC's closing period: 3090 ms measured once, about 110 ms otherwise. The test allowed 2 s | The test waits up to 6 s and reports the bind error. A real user who restarts a share on the same fixed port at once can meet the same delay |
| `an_abandoned_watch_records_why` | Test defect (existed before) | 1/25 idle. Fails every time when the gap between two log events is widened | Waits for the second event; 0/60 |
| `nf_h35_fixes`: two cases fail locally | Environment | They bind `[::]:0`; this host has no IPv6 | Unchanged; evidence comes from hosted CI |
| `dna_sweettest` process ends in SIGSEGV after its 12 tests passed (hosted run 51222584271, `ad4f173`) | **Unresolved** | Happens at process exit, after conductor shutdown. The same workflow passed on `bc7a25a` and `a6ddaf6`; its DNA tests do not use the changed QUIC or signer code. The eight binaries after it did not run | Open, not claimed as environmental |
| `social_dna_persists_across_conductor_restart`: `get_links response channel dropped` (same run) | **Unresolved** | A Holochain host-call timeout inside the test conductor; five other tests in the file passed | Open; matches the known social restart timeout |
| `v2_viewer_vs_v1_publisher_shows_upgrade_hint`: proof not seen by the fake publisher | **Unresolved** | One failure in a full local workspace run. Then 0/140 alone and 0/5 in the full file on this branch, and the same on `a6ddaf6`, idle and at load 8 | Watch |
| Social restart timeout, directory discovery, screenshare E2E crash | **Unresolved** | Not reproduced or not run locally | Watch. The crash above ends in SIGABRT; no link to the earlier SIGSEGV is shown |

The abort needs a dial that quinn has received but the accept loop has not taken at the moment the server stops. Sessions that finished
their handshake but were never taken can also keep the port open for up to 5 s after a stop. That is unchanged. A dial caught in quinn's
queue at that moment gets no answer and runs into its 10 s connect timeout if other viewers keep the endpoint alive. Agent keys in
directory mismatch errors can still reach local diagnostics; only the errors for submitted allowlists are left out.

## 6. Release gates

| Gate | Status |
|---|---|
| Protected paths, DNA hashes, supply-chain pins, workflow policy | PASS |
| Independent reviews A to D: no open Critical or High finding | PASS (code reading by separate review agents, not by people) |
| Linux workspace and frontend in hosted CI (`ad4f173`, run 51222587395) | PASS |
| Browser QA in hosted CI (`ad4f173`, run 51222580662) | PASS |
| Holochain E2E in hosted CI | **FAIL** on `ad4f173` (run 51222584271, two unresolved failures above); passed on `bc7a25a` (run 51213407780) |
| Windows native build and tests | **BLOCKED**: upstream replaced `libsodium-1.0.22-stable-msvc.zip` (signed 2026-12-21). The signature verifies, the reviewed SHA-256 pin does not match. The owner must review the new archive and update the pin |
| Physical camera, microphone, hardware codecs, A/V skew | NOT RUN |
| Real networks between machines, relays, IPv6 outside hosted CI | NOT RUN |
| Private-session metadata confidentiality | NOT PROVIDED by design; owner decision |
| Owner approval, merge, release | NOT REQUESTED here |

## 7. Decisions for the owner

1. Review the new libsodium archive and update the Windows pin, or move to an immutable copy.
2. Accept the signer guarantee (4 per minute, 60 per hour for up to 8 sessions) and the relay fallback share. The caps are unchanged.
3. Approve or reject one endpoint with video and `<track>.audio` (section 3).
4. Keep private allowlists public in the DHT, or start a design for local lists and invitations.
5. Limit the conductor credential of the app to the functions it uses.
6. Accept that a viewer of an ended session can be shown a later public session of the same publisher, or approve a per-session namespace.
