# Internet-Wide Streaming Architecture (revised after security review, Gate C)

Status: **PROPOSED**. Nothing here is implemented or tested. Source: relay-architect specialist report, reconciled by the lead against CURRENT-NETWORKING-AUDIT.md. Items marked [U] were not independently verified. Revised after the independent security review (NETWORK-THREAT-MODEL.md). Detail documents: NAT-TRAVERSAL-STRATEGY.md, MOQ-RELAY-ARCHITECTURE.md, RELAY-DISCOVERY.md, PRIVATE-RELAY-SECURITY.md, BANDWIDTH-AND-SCALABILITY.md, RELAY-PROTOTYPE-SPEC.md, IMPLEMENTATION-ROADMAP.md.

CLAUDE.md rule 11 defers relay and NAT traversal. Implementing any of this needs explicit approval to start that work.

## 1. Principles
- Holochain publishes signed candidate addresses and relay hints only. Probing, selection and failover run in the realtime plane with zero Holochain calls during delivery or recovery (rules 1-3).
- **Path kinds have different trust properties (corrected after review R-03):**
  - `Direct` (LAN, public, port-mapped, punched): the QUIC session ends at the publisher and is pinned to the publisher's fingerprint. Authenticity and confidentiality come from that session.
  - `MoqRelay`: TLS terminates at the relay. The viewer pins the relay, not the publisher. Authenticity requires publisher-signed objects (R-01); confidentiality for private sessions requires object-level encryption (R-02). Neither exists today.
  - `TurnLike` UDP relay (optional later): keeps publisher pinning, but has no fanout.
- **Hard rule (owner decision, supersedes the earlier per-session opt-in):** private sessions never use a MoQ relay in the initial release, including a user-selected relay. Private relay delivery requires a separately reviewed end-to-end encryption and key distribution design (NF-7).
- **Public relayed streams are labelled "relayed – unverified"** until object signing exists.
- No mandatory operator. At least one reachable relay is still required for CGNAT-to-CGNAT users, so "no mandatory central infrastructure" means "no mandatory operator".

## 2. Scenario matrix
| Scenario | Mechanism | New code or dependency |
|---|---|---|
| LAN | advertise interface addresses, race candidates | interface enumeration |
| Public IPv4/IPv6 | advertise public address; `--media-advertise` exists (end-to-end plumbing untraced, OQ-4) | none |
| IPv6 | client already binds `[::]` with IPv4 fallback; advertise both; dial IPv6 first, IPv4 250 ms later | none |
| Consumer NAT, endpoint-independent | port mapping (UPnP/NAT-PMP/PCP) via igd-next/portmapper (present in lock only as Holochain transitive deps), isolated in a new crate | feature-flagged dep |
| Endpoint-dependent NAT and CGNAT | relay required; hole punching best-effort only | relay |
| UDP blocked | unsupported in v1; report "no UDP path". TCP/443 fallback would be a second transport (rule 17) and needs explicit approval | none / approval |
| Address change | v1: full reconnect (reconnect.rs rediscovers per attempt). Later: QUIC migration (RFC 9000 §9 [U]) | none for v1 |
| Multiple interfaces | advertise all, race. Multipath (RFC 10069) not used in v1; quinn 0.11.9 support unverified (OQ-3) | quinn upgrade later |
| Interruption | state machine below; publisher restart = new cert, new advertisement, new session | none |

Address discovery (v1): relay returns the observed source address in an app-level reply. QUIC address discovery (draft-ietf-quic-address-discovery-01) and QUIC NAT traversal (draft-seemann-quic-nat-traversal-04, individual draft) are not available in the pinned stack. Hole punching is deferred as a gated experiment; the relay path must always work. No success rates are cited because none are sourced (OQ-6).

## 3. Deterministic connection selection
Candidates sorted by fixed key (kind rank, family rank, address). The only randomness is relay choice, seeded from session_id. Stages move forward only.

| Stage | Budget | Action |
|---|---|---|
| S0 RESOLVE | before media | fetch and filter advertisements (only point Holochain is called); none valid → FAIL(no_candidates) |
| S1 LAN | 1.5 s | private/link-local/same-subnet candidates |
| S2 DIRECT_PUBLIC | 3 s | public, advertised and port-mapped candidates |
| S3 RELAY_PROBE | 4 s | up to 3 relays: publisher-listed, then viewer-configured, then DHT-discovered |
| S4 RELAY_SESSION | 5 s | SUBSCRIBE on relay; failure marks relay bad for this namespace and tries next |
| S5 PUNCH | 6 s, off by default | upgrade relay → direct, make-before-break |
| S6 BACKOFF | 1,2,4,8,16 s | deterministic jitter from session_id, re-enter S0; then FAIL(unreachable) naming the last failed stage |

Rules: refusal close code 0x4144 is terminal; fingerprint mismatch drops the candidate for the session; the existing 22 s establish bound is the outer limit (stage budgets sum to 13.5 s). The lead has not yet reconciled this against `node.rs`/`select.rs` (existing direct-first, relay-fallback logic is the base).

Interface sketch (proposed): `PathKind`, `Candidate{addr,kind,fingerprint,expires_at}`, pure `PathSelector::plan(cands, policy)` taking no clock or RNG, in a new `crates/netpath`.

## 4. State split
| Holochain (durable, slow) | Realtime plane (ephemeral) |
|---|---|
| Peer, endpoint and relay-hint entries; RelayAdvertisement; StreamAdvertisement and lease; allowlists | winning path, RTT, relay failure counters, relay session and namespace state, reflexive addresses, health probes, queues, admission replay cache, keyframe requests, media |

Never in the DHT: media, load, viewer lists, quickly changing addresses, failover state. Entries cannot be updated or deleted, so republish only when the stable address set changes.

## 5. Alternatives (relay implementation)
| Option | For | Against | Verdict |
|---|---|---|---|
| A. Own simple relay on moq-transport 0.16.2 | same library, full control of relay-bound admission and bounded queues | we own the code; pinned crate relay support uncertain (message support ≠ relay support) | recommended v1, after OQ-1 |
| B. Adopt moq-rs / moq-dev relay | existing code, clustering, JWT | draft-18 / unspecified vs our pin; JWT ≠ AgentPubKey admission | interop target later |
| C. Upgrade to newer draft | ecosystem alignment, GOAWAY, SUBSCRIBE_NAMESPACE | draft still moving (-23); wire-breaking | separate task after OQ-1/2 |
| D. TURN-like UDP relay | preserves end-to-end TLS and admission | no fanout; new protocol | small-audience fallback only |
| E. MASQUE (RFC 9298/9484 [U]) | HTTP-shaped traversal | needs UDP, needs H3 stack, no fanout | later |

Not adopted: libp2p, PeerKit, iroh (iroh is in the lock only via Holochain; adopting it adds a second transport, rule 17).

## 6. Dependency and DNA changes
- v1 selector and relay: no new external deps. Optional port-mapping and interface-enumeration behind a feature flag in a new crate, outside protocol/realtime/Holochain layers.
- New crates proposed: `crates/netpath`, `crates/relay`.
- RelayAdvertisement is a new DNA entry type. This is a DNA change (version bump, migration note). Static-config relays need no DNA change and are the recommended first stage.

## 7. Risks (original list; superseded by NETWORK-THREAT-MODEL.md for security)
1. Draft ambiguity (OQ-1), 0.17.x target unknown (OQ-2).
2. Admission challenge not channel-bound (OQ-7); a relay-bound proof needs a new ADMISSION_CONTEXT label and a transmitted random nonce.
3. **Private streams via relays are not confidential in v1**: the relay sees plaintext objects. Private streams stay direct or use a relay the publisher trusts to hold the allowlist.
4. DHT entries are permanent; malicious relay advertisements only expire. Clients need local deny lists and mandatory short expiry (e.g. 24 h).
5. Relays see viewing metadata.
6. Publisher crash leaves a stale relay registration until idle timeout.
7. Relay DoS (draft-englishm-moq-relay-dos) must be read before finalising limits.

## 8. Relay design
See MOQ-RELAY-ARCHITECTURE.md.

## 9. Gate C: required prerequisites for relay v1 (from security review)
1. F-01 fix: specified in ADMISSION-V2-SPEC.md (TLS exporter + verifier fingerprint binding in the existing 32-byte challenge; no DNA change). Exporter reachability needs an owned endpoint wrapper (OD-1).
2. R-04 addressed by D-1 capabilities (ADMISSION-V2-SPEC.md §11), no relay-bound proof of the earlier kind.
3. R-01 ephemeral media signing key certified by AgentPubKey (for attributable streams).
4. F-03 key-log guard.
5. R-06 resource limits with concrete numbers (to be chosen from the benchmark plan, not invented).
6. F-06 separate pool and deadline for unadmitted connections.
The initial relay serves only public streams, labelled unverified until NF-5. Prerequisites are re-expressed as work packages in NETWORK-FOUNDATIONS-SPRINT.md.

### Gate C checklist
| Check | Result |
|---|---|
| No unsupported protocol claims | Draft ambiguity recorded (OQ-1); NAT draft marked individual; RFC items from memory marked [U] |
| Clear trust boundaries | Path kinds split; B1-B6 in threat model |
| Confidentiality guarantees and limits | Relayed private streams NOT confidential; rule above |
| Deterministic fallback | S0-S6 in §3; relay selection seed now viewer-local secret for DHT-discovered relays (R-05), still deterministic under a test seed |
| Bounded resources | Defaults in MOQ-RELAY-ARCHITECTURE.md; numbers pending (R-06) |
| Publisher admission preserved | Yes, with v2 context required; current proof is replayable (F-01) |
| No unnecessary DNA change | Stage 1 uses static relays and the existing `Relay` endpoint kind; no DNA change |
| No interference with Sprint 2.5 | Documentation only; no code touched |

Relay selection note: the earlier "seeded from session_id" idea is replaced by a viewer-local secret seed for DHT-discovered relays; session_id is public and can be ground (R-05). Reconnect jitter likewise must not derive from session_id alone (R-06).
