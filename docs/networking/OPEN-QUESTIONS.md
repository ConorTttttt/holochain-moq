# Open Questions

| ID | Question | Owner / how to resolve |
|---|---|---|
| OQ-1 (answered) | Which MoQ draft is on the wire? | `moqt-16` via ALPN, draft-14 not negotiable in 0.16.2; full compliance unverified; docs stale. Source-verified, not experimentally observed |
| OQ-2 | Do moq-transport 0.17.x / newer versions target draft-18+ and remain compatible with quinn/moq-native-ietf? | Source review of crate releases |
| OQ-3 | Does pinned quinn 0.11.9 offer multipath / NAT-traversal hooks? (quinn changelog not checked) | Research Stage 2 |
| OQ-4 | Does `--media-advertise` reach the published endpoint end to end? | Source trace, Stage 4/5 |
| OQ-5 | Does the AUTHORIZATION TOKEN parameter exist in pinned moq-transport? | Source check |
| OQ-6 | Hole-punching success rates by NAT type (no sourced figures) | Literature search; do not invent numbers |
| OQ-7 (answered) | Is the connection-id challenge safe? | **No**: the client chooses the DCID and the proof has no verifier binding (NETWORK-THREAT-MODEL.md F-01). Exploit not demonstrated; reachability of the attack in direct mode [U] |
| OQ-8 | How do LAN/private candidates reach peers without the DHT (R-09)? | design needed |
| OQ-9 | Is a separate relay-directory DNA needed, and who curates it? | defer past static/publisher-listed relays |
| OQ-10 (partly answered) | quinn exporter? | quinn 0.11.9 exposes `export_keying_material`, but it is unreachable from the generic `web_transport::Session` that admission code holds; needs moq-native-ietf change. Not run |
| OQ-11 | Nonce delivery channel for admission v2 under the pinned moq-transport | prototype spike |
| D-1 (decided) | Allowlists/tokens to relays | publisher-issued capabilities, see ADMISSION-V2-SPEC.md §11; OD-4/OD-5 rulings pending |
| OD-1 | Approve owned QUIC endpoint wrapper (exporter, key log, caps)? | owner |
| OD-2 | No legacy-v1 acceptance window? (recommended) | owner |
| OD-3 | Issuer certificate via v1-labelled zome signature or new coordinator function? | owner |
| OD-4 | Rule-3 ruling for opaque revocation bytes on a MoQ track | owner |
| OD-5 | Rule-2 ruling for background capability refresh through Holochain | owner |
| OD-6 | Capability format: custom compact vs CAT (draft-ietf-moq-c4m) | owner |
| OD-7 | Is a moq-transport/moq-native-ietf upgrade in scope? | owner after NF-0 |
| OQ-12 | Does the viewer know its own agent key before signing? | NF-2 spike |
| OQ-13 | Can the high-level publisher API set object extension headers? | NF-5 spike |
| OQ-14 | Are AUTHORIZATION_TOKEN bytes exposed to application code in 0.16.2? | NF-4 spike |
| OQ-15 | Sprint 2.5 branch carries the same F-01 defect (owner-reported, not inspected here) | confirm when rebasing |
| OQ-16 | Raw-QUIC close-code surfacing, rustls disabled-resumption constructor, `local_agent` equals zome agent, MoQ setup within pre-admission stream limits | NF-1/NF-2 tests |
| OQ-17 (answered) | Does a resumed connection run the pin verifier? | **No** (runtime-verified, F-11) |
