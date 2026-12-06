# NAT Traversal Strategy

Status: PROPOSED. Nothing is implemented: the repo has no STUN, ICE, UPnP, NAT-PMP, hole punching, address discovery, migration or multipath (CURRENT-NETWORKING-AUDIT.md §2). Selection policy S0-S6 lives in INTERNET-STREAMING-ARCHITECTURE.md §3 and is not repeated.

## 1. Standards and drafts (see RESEARCH-SOURCES.md for versions, dates and verification state)
| Item | Status | Use here |
|---|---|---|
| QUIC RFC 9000 §9 migration | standard [U, from memory] | client-initiated; needs reachable peer; not NAT traversal. Later optimisation |
| Multipath QUIC RFC 10069 | standard (datatracker page) | not used v1; quinn 0.11.9 support unverified (OQ-3) |
| QUIC address discovery, draft-ietf-quic-address-discovery-01 | WG draft, expires 2027-02-16 | not usable with pinned stack; v1 uses an app-level observed-address reply from the relay |
| QUIC NAT traversal, draft-seemann-quic-nat-traversal-04 | individual draft, not WG-adopted | experiment only |
| ICE 8445, STUN 8489, TURN 8656, RFC 4787/5128/6888 | standards [U, from memory] | reference only; CLAUDE.md rule 12 forbids new stacks without a missing capability |
| MASQUE 9298/9484 | standards [U] | later fallback for HTTPS-shaped networks; still needs UDP; no fanout |

No hole-punching success rates are quoted: none were sourced (OQ-6). Design must not depend on punching.

## 2. Strategy by network type
| Network | v1 approach | Needs |
|---|---|---|
| LAN | advertise interface addresses in the realtime plane; race | interface enumeration |
| Public host (IPv4/IPv6) | advertise public address (`--media-advertise`, plumbing untraced, OQ-4) | none |
| Consumer NAT, endpoint-independent | optional port mapping (igd-next/portmapper, present only as Holochain transitive deps) isolated behind a feature flag in a new crate | feature-flagged dep |
| Endpoint-dependent NAT / CGNAT | relay | relay |
| UDP blocked | unsupported; reported as "no UDP path". TCP/443 fallback would be a second transport (rule 17), needs explicit approval | decision |
| Address change | full reconnect (reconnect.rs rediscovers per attempt); migration later | none v1 |
| Multi-interface | advertise all, race; no multipath | none v1 |

Private and link-local addresses must not be written to the DHT (R-09); they travel only in the realtime plane or behind consent. This affects S1 (LAN): LAN candidates need an out-of-DHT exchange or local-network discovery, which is an open design item (OQ-8).

## 3. Observed address (v1)
The relay returns the source address it observes on the authenticated relay session (small app-level reply). It is a hint, never an identity. Punching, if ever attempted, runs as optional stage S5 over an established relay path with make-before-break, and requires a custom UDP socket arrangement with quinn: non-trivial and unvalidated.

## 4. Acceptance criteria
- Selector (pure) produces identical stage plans for identical inputs.
- A forced-unreachable direct candidate falls to relay within the S2 budget.
- With punching disabled, every scenario in §2 that is not "UDP blocked" yields a connection or a named failure.
- No Holochain call occurs after S0.
Tests use the existing black-hole simulation pattern (`crates/node/tests/nat_relay_e2e.rs`) plus synthetic candidates; real NAT hardware tests are future work and unmeasured.
