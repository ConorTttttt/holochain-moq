# Research Sources

Evidence classes: **standard**, **draft**, **implementation**, **repo**.
"Verified" = fetched this session by the protocol researcher; "from memory" = NOT re-fetched, must be verified before citing.
Retrieved: 2026-12-05.

## IETF drafts and standards
| Item | Version / date | Class | Verification | URL |
|---|---|---|---|---|
| MoQ Transport | draft-ietf-moq-transport-23, updated 2026-11-02, WG document, not an RFC | draft | fetched; change log partly readable (-17..-20, -22/-23 deltas not itemised) | https://datatracker.ietf.org/doc/draft-ietf-moq-transport/ , https://datatracker.ietf.org/doc/html/draft-ietf-moq-transport-23 |
| Multipath QUIC | RFC 10069 (was draft-ietf-quic-multipath-21), updated 2026-11-07 | standard | datatracker page only | https://datatracker.ietf.org/doc/draft-ietf-quic-multipath/ |
| QUIC Address Discovery | draft-ietf-quic-address-discovery-01, 2026-08-15, expires 2027-02-16 | draft | fetched | https://datatracker.ietf.org/doc/draft-ietf-quic-address-discovery/ |
| QUIC NAT traversal | draft-seemann-quic-nat-traversal-04, 2026-11-02, individual submission, not WG-adopted | draft | fetched | https://datatracker.ietf.org/doc/draft-seemann-quic-nat-traversal/ |
| MoQ relay DoS considerations | draft-englishm-moq-relay-dos (individual, 2026-07) | draft | search result | https://datatracker.ietf.org/doc/draft-englishm-moq-relay-dos/ |
| QUIC RFC 9000/9001/9002 (migration: 9000 §9) | standard | from memory | https://www.rfc-editor.org/ |
| MASQUE RFC 9298 (CONNECT-UDP), RFC 9484 (CONNECT-IP) | standard | from memory | |
| ICE RFC 8445, STUN RFC 8489, TURN RFC 8656, RFC 4787, RFC 5128, RFC 6888 | standard / informational | from memory | |

No NAT hole-punching success-rate figures have been sourced. None may be quoted until sourced.

## Implementations
| Item | Finding | URL |
|---|---|---|
| cloudflare/moq-rs | README says main targets draft-18 (a search snippet said draft-14; treated as stale) | https://github.com/cloudflare/moq-rs |
| Cloudflare relay service | draft-18 recommended, also 16 and 14; matrix modified 2026-11-15. Draft-14 mode lacks SUBSCRIBE_NAMESPACE, FETCH, GOAWAY | https://developers.cloudflare.com/moq/feature-matrix/index.md |
| moq-dev/moq | moq-lite/hang plus IETF compatibility (draft unspecified); moq-relay with JWT auth, clustering | https://github.com/moq-dev/moq |
| crates.io moq-transport | 0.17.1 (2026-11-10), 0.17.0, 0.16.5, 0.16.4, 0.16.3, 0.16.2 (pinned, 2026-08-29). Draft targeted by 0.17.x NOT checked | https://crates.io/api/v1/crates/moq-transport |

## Repo pins (Cargo.toml / Cargo.lock)
moq-transport =0.16.2, moq-native-ietf =0.10.0, quinn 0.11.9, quinn-proto 0.11.14, quinn-udp 0.5.15, rustls 0.23.45, web-transport 0.10.9, web-transport-quinn 0.11.12. Workspace comment: "Cloudflare's moq-rs, IETF draft-14 branch".
moq-transport 0.16.2 `src/setup/version.rs` defines drafts 11, 12, 13, 14, 16 (no 15, 17+). `src/message/mod.rs` includes Subscribe, Fetch, SubscribeNamespace, Publish, PublishNamespace, GoAway, MaxRequestId. moq-native-ietf 0.10.0 `src/quic.rs` offers WebTransport and raw-QUIC ALPN.

## Caveats
- Draft-16 behaviour behind the 0.16.2 constants not verified. Treat draft-14 as the only tested target.
- Pinned quinn assumed to lack multipath and NAT traversal; the quinn changelog was not checked.
- Library message support does not imply relay support.
