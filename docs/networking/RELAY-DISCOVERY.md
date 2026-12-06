# Relay Discovery

Status: PROPOSED. Discovery carries durable, rarely changing hints. A signed advertisement proves authorship only: **it does not prove reachability, honesty or capacity.**

## 1. Constraints
DHT entries are append-only (no update/delete: `dna/integrity/src/lib.rs:241-244`); expiry is enforced only by readers (`:34-36`); existing integrity zomes must not be modified; reachability and load are ephemeral and stay out of the DHT.

## 2. Staged approach
| Stage | Mechanism | DNA change |
|---|---|---|
| 1 | Static relay configuration (config file or CLI) holding relay address plus fingerprint | none |
| 2 | Publisher-listed relays: the publisher's own endpoint advertisement, which already supports an endpoint kind `Relay` with its own cert pin (`crates/protocol/src/endpoint.rs:21-30`) | none expected; verify the kind carries relay fingerprint and expiry |
| 3 | Operator-published `RelayAdvertisement` in a **separate relay-directory DNA** | new DNA only if needed; existing DNA untouched |

Decision: do not extend the existing DNA integrity for relays. If a directory is built, use a separate DNA so the media-session DNA hash does not change.

## 3. RelayAdvertisement (proposed fields)
operator AgentPubKey (the author); relay addresses; fingerprint; relay key; supported ALPN/draft list; capabilities (public relay, private-delegation support); policy (open / allowlist / token); region tag (self-asserted hint); capacity hint (self-asserted); `issued_at`, `expires_at` (≤ 24 h, mandatory, republished); protocol version.

## 4. Client policy
1. Private sessions use only publisher-delegated relays (never DHT-discovered).
2. Order: publisher-signed list, viewer-configured relays, then DHT-discovered (public sessions only).
3. DHT-discovered relays: bounded number fetched per lookup; reject expired or malformed; local deny list; ordering uses locally measured RTT; ties broken with a viewer-local secret seed (R-05), deterministic under a test seed.
4. Region and capacity are hints, never trusted.
5. Optional reputation: local only (success/failure counters, in memory or local file). Any shared reputation is out of scope and unanalysed.

## 5. Reachability
Only measured by connecting (handshake plus MoQ setup) in the realtime plane. A relay that advertises but is unreachable is skipped within the S3 budget and cooled down.

## 6. Spam and Sybil
Anyone can write advertisements. Mitigations: author-based rate limits in validation (requires the separate DNA), reader-side caps, operator allowlists or web-of-trust seeds (unresolved), and the rule that discovery never grants private-session trust.

## 7. Is a separate DNA necessary?
Not for stages 1-2. Stage 3 benefits from one. Recommend deferring it until stages 1-2 prove relay operation; record in OPEN-QUESTIONS (OQ-9).

## 8. Acceptance criteria
With 10,000 attacker advertisements present, a private session never selects one; a public session's selection is bounded in fetch cost; expired entries are never used; no relay-state writes occur to the DHT during delivery.
