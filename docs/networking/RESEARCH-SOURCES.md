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
| (see section below: now FETCHED) | | | |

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
- Full draft-16 compliance of 0.16.2 is not verified; only the negotiated ALPN and SETUP shape are. See pass 2 below.
- Pinned quinn assumed to lack multipath and NAT traversal; the quinn changelog was not checked.
- Library message support does not imply relay support.

## Primary-source verification pass 2 (FETCHED 2026-12-05 from rfc-editor.org info pages unless noted)
| RFC | Title | Status | Date |
|---|---|---|---|
| 8445 | ICE | Proposed Standard | Jul 2018 |
| 8489 | STUN | Proposed Standard | Feb 2020 |
| 8656 | TURN | Proposed Standard | Feb 2020 |
| 4787 | NAT Behavioral Requirements for Unicast UDP | BCP 127 | Jan 2007 |
| 5128 | State of P2P Communication across NATs | Informational | Mar 2008 |
| 6888 | Common Requirements for CGNs | BCP (BCP number shown as 127 on page, suspect; unverified) | Apr 2013 |
| 9298 | Proxying UDP in HTTP (CONNECT-UDP) | Proposed Standard | Aug 2022 |
| 9484 | Proxying IP in HTTP (CONNECT-IP) | Proposed Standard | Oct 2023 |
| 9000 | QUIC transport (section 9 text not read) | Proposed Standard | May 2021 |
| 9001 | Using TLS to Secure QUIC | Proposed Standard | May 2021 |
| 8446 | TLS 1.3 (section 7.5 exporters read) | Proposed Standard | Aug 2018 |
| 5705 | TLS Keying Material Exporters | Proposed Standard | Mar 2010 |
| 9605 | SFrame | Proposed Standard | Aug 2024 |
| 9420 | MLS | Proposed Standard | Jul 2023 |
| 10069 | Managing Multiple Paths for a QUIC Connection | Proposed Standard | Nov 2026 |

- RFC 9000 s7.2: the client sets the first Initial's Destination Connection ID to "an unpredictable value", at least 8 bytes. It is client-chosen. RFC 9001 s5.2: Initial secrets derive from a fixed public salt and that DCID; Initial packets have no confidentiality. That the DCID travels in an unencrypted long-header field is an inference, not a quoted passage.
- RFC 8446 s7.5: `TLS-Exporter(label, context, length) = HKDF-Expand-Label(Derive-Secret(Secret, label, ""), "exporter", Hash(context), length)`.
- draft-ietf-quic-address-discovery: -00 2025-03-03; -01 approved 2026-08-15; no RFC number. draft-seemann-quic-nat-traversal: -00 2023-07-10 ... -03 2026-10-08, -04 2026-11-02 (latest); individual draft; placed on the IETF-127 QUIC agenda 2026-11-09.
- draft-ietf-moq-transport-23 (partly read): AUTHORIZATION_TOKEN setup option 0x03, MAX_AUTH_TOKEN_CACHE_SIZE 0x04, message parameter 0x03; alias types DELETE/REGISTER/USE_ALIAS/USE_VALUE; errors incl. EXPIRED_AUTH_TOKEN 0x18, MALFORMED_AUTH_TOKEN 0x16. s15.3 names Privacy Pass and Common Access Tokens, replay protection is the token scheme's job, relays must check token scope for namespace publishing. Sections 8.9, 9.1.3, 9.1.4, 9.19.2 NOT read.
- Related drafts from search results only: draft-ietf-moq-privacy-pass-auth-02 (Mar 2026, possibly lapsed), draft-ietf-moq-c4m-02 (CAT for MOQT, Nov 2026). Not read as full documents.
- RFC 8392 (CWT) and RFC 9052 (COSE): NOT fetched.
- **Hole-punching success measurements: NOT fetched** (Ford/Srisuresh/Kegel 2005 PDF unreadable; others not attempted). No success rate is cited anywhere in this research.

## Pinned stack verification (source-verified in the local cargo registry and Cargo.lock)
- Cargo.lock: moq-native-ietf 0.10.0 :5183, moq-transport 0.16.2 :5209, web-transport 0.10.9, web-transport-quinn 0.11.12 :9809, quinn 0.11.9 :6684, quinn-proto 0.11.14 :6704, rustls 0.23.45 :7372, ring 0.17.14. TLS provider: ring (moq-native-ietf tls.rs:56; repo subscribe.rs:94). aws-lc present in lock; which crate pulls it: unverified.
- ALPN/version (OQ-1): moq-transport `setup/mod.rs:21-23` ALPN `moqt-16`; `setup/client.rs:5-23` setup payloads carry parameters only, no version list ("From draft-16, version negotiation is performed via ALPN only"). Version constants 11-14 and 16 are defined (`version.rs:20-32`) but only used by tests. moq-native-ietf `quic.rs:310-314` server offers `h3` and `moqt-16`; `quic.rs:614-619` client sets one ALPN by URL scheme (https → h3, moqt → moqt-16); web-transport-quinn ALPN is `h3`. The repo dials `https://` (`crates/realtime/src/path.rs:44`, `crates/node/src/node.rs:370`), so its media path is h3 + WebTransport CONNECT carrying protocol `moqt-16`. Full draft-16 compliance is NOT established; only that the negotiated identifier and SETUP shape are draft-16.
- TLS exporter: quinn 0.11.9 `connection.rs:605-610` exposes `export_keying_material`; quinn-proto `crypto/rustls.rs:201-208` delegates to rustls. Runtime behaviour not executed. `web_transport_quinn::Session` derefs to `quinn::Connection` (`session.rs:532`), but the repo and moq receive the generic `web_transport::Session` whose inner `quinn::Session` is private (`web-transport-0.10.9/src/quinn.rs:109-110`); the exporter is therefore not reachable from the code that handles admission without a change to moq-native-ietf or a wrapper. Not experimentally verified.

## Relay and E2E sources (pass 2, FETCHED 2026-12-05 unless noted)
- moq-relay-ietf 0.8.1 (2026-11-10) MIT OR Apache-2.0; deps moq-transport ^0.17, moq-native-ietf ^0.11: https://crates.io/api/v1/crates/moq-relay-ietf ; repo https://github.com/cloudflare/moq-rs (draft-18 only).
- moq-transport 0.17.1 (2026-11-10) deps web-transport-quinn ^0.11.8: https://crates.io/api/v1/crates/moq-transport/0.17.1/dependencies. Declared draft of 0.17.x/0.16.5: NOT established.
- moq-dev/moq relay 0.17.19 (2026-12-02), JWT, clustering, `moq-e2ee`: https://github.com/moq-dev/moq. IETF draft and ALPN unknown.
- draft-ietf-moq-c4m-02 (CAT for MOQT, Informational, expires 2027-05-06): https://datatracker.ietf.org/doc/draft-ietf-moq-c4m/ (parameter named AUTHENTICATION in that text; name drift vs transport-23).
- draft-ietf-moq-secure-objects-01 (2026-07-06, SFrame-based): https://datatracker.ietf.org/doc/draft-ietf-moq-secure-objects/ (search snippets; not read in full).
- Local pinned-crate facts: object `extension_headers` in subgroup/fetch data; AUTHORIZATION_TOKEN parameter ids and error codes defined; no token parsing in 0.16.2 (SV).
