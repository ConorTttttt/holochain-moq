# Implementation Roadmap

Status: PROPOSED. Each milestone lists what is proven today versus proposed. **Today proven (by existing repo tests, not re-run here):** direct P2P QUIC/MoQ, pinned fingerprint, private admission (replayable, F-01), reconnect, keyframe recovery. **Nothing below is implemented.**
Prerequisites: CLAUDE.md rule 11 defers relay/NAT; starting M1+ needs an explicit decision. Measurable criteria refer to counts and behaviour; numeric targets are set after the first measurements.

| # | Milestone | Scope | Depends on | Acceptance criteria |
|---|---|---|---|---|
| M0 | Pre-work and decisions | resolve OQ-1 (wire draft), OQ-2/3/5/10; decide D-1; fix doc inaccuracies (admission.rs comment, stale lease/directory docs); F-03 key-log guard; F-01 design | Sprint 2.5 merged | OQ-1 answered with evidence; false comment corrected; key-log guard test passes |
| M1 | Direct internet connectivity | `crates/netpath` pure selector; advertise public/port-mapped candidates; trace `--media-advertise`; observed-address hint | M0 | deterministic plan tests; unreachable direct candidate falls through in budget; zero Holochain calls after S0 |
| M2 | Initial relay (public streams) | `prototypes/relay-poc` → `crates/relay`; static-config relays; viewers label "relayed – unverified" | M0, M1 | RELAY-PROTOTYPE-SPEC F1-F6, A8, A10 |
| M3 | Relay authentication | admission v2, relay-bound proof, namespace claim, delegation (R-04, F-01) | M2 | A1-A5 pass; old context refused cross-way |
| M4 | Decentralised relay discovery | publisher-listed relays (existing `Relay` endpoint kind); optional separate relay-directory DNA | M3 | R-05 criterion in RELAY-DISCOVERY.md §8 |
| M5 | Private relayed broadcasting | object signing (R-01), E2E encryption (R-02), revocation (F-04/R-08), opaque namespaces, allowlist commitment (F-05, DNA change) | M3, D-1 | A9, A11, A12; relay memory capture contains no plaintext; revoked viewer cannot decrypt next epoch |
| M6 | Multi-relay distribution | K=2 active-active, publisher registers on two relays | M4 | viewers on two relays receive identical group ids |
| M7 | Relay failover | viewer failover, reconnect jitter not derived from session_id, storm handling | M6 | R1-R2 within the 22 s bound |
| M8 | Cross-network interoperability | operator-run tests across real NAT types and networks; optional draft upgrade (OQ-2) and interop with other relays | M2+ | documented matrix of measured outcomes; no claim without a run |
| M9 | Load testing | benchmark per BANDWIDTH-AND-SCALABILITY.md §8 | M7 | measured replaces estimated numbers; caps (R-06) set from data |
| M10 | Public deployment preparation | threat model re-review, operator runbook, logging policy, abuse handling | M5, M9 | independent security re-review with no open Critical/High |

## Dependencies on Sprint 2.5 and browser audio
Do not start before Sprint 2.5 lands (UI convergence, bounded staleness, CI, browser audio bridge and playback, A/V sync). Browser audio uses an authenticated local WebSocket path (`crates/app-web/src/video_ws.rs`); relays must not change it. Bounded-staleness work interacts with relay queues (BANDWIDTH §4), so M2 queue defaults should follow the Sprint 2.5 result.

## Relationship to the Network Foundations Sprint
NETWORK-FOUNDATIONS-SPRINT.md (NF-0..NF-7) supersedes M0-M2 and part of M3/M5 above: NF-0 ≈ M0 version checks, NF-1/NF-2 = F-01/F-03 fixes (previously folded into M0/M3), NF-3 ≈ M1 selector, NF-4 ≈ M2, NF-5 ≈ the object-signing part of M5, NF-6 ≈ M8, NF-7 = the private-relay part of M5. Private relay delivery (M5) is out of the initial release. Later milestones M4, M6, M7, M9, M10 are unchanged and follow G3.

## Recommended implementation sequence
1. Owner decisions OD-1..OD-7.
2. NF-0 (verification, docs and comment corrections).
3. NF-1 and NF-2 (P0 security), in parallel with NF-3; rebase on the Sprint 2.5 convergence branch and sequence around Sprint 3 browser audio.
4. Gate G1: independent re-review of Admission v2.
5. NF-4 (public-relay prototype), Gate G2.
6. NF-5, NF-6, Gate G3.
7. NF-7 design review; remaining milestones.
