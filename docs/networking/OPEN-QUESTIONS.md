# Open Questions

| ID | Question | Owner / how to resolve |
|---|---|---|
| OQ-1 | Which MoQ draft is negotiated on the wire (comment says 14, crate ALPN is moqt-16)? | Operator-run controlled handshake with logging, or reading moq-transport session setup code; no run in this round |
| OQ-2 | Do moq-transport 0.17.x / newer versions target draft-18+ and remain compatible with quinn/moq-native-ietf? | Source review of crate releases |
| OQ-3 | Does pinned quinn 0.11.9 offer multipath / NAT-traversal hooks? (quinn changelog not checked) | Research Stage 2 |
| OQ-4 | Does `--media-advertise` reach the published endpoint end to end? | Source trace, Stage 4/5 |
| OQ-5 | Does the AUTHORIZATION TOKEN parameter exist in pinned moq-transport? | Source check |
| OQ-6 | Hole-punching success rates by NAT type (no sourced figures) | Literature search; do not invent numbers |
| OQ-7 (answered) | Is the connection-id challenge safe? | **No**: the client chooses the DCID and the proof has no verifier binding (NETWORK-THREAT-MODEL.md F-01). Exploit not demonstrated; reachability of the attack in direct mode [U] |
| OQ-8 | How do LAN/private candidates reach peers without the DHT (R-09)? | design needed |
| OQ-9 | Is a separate relay-directory DNA needed, and who curates it? | defer past static/publisher-listed relays |
| OQ-10 | Does quinn 0.11 expose TLS exporter (`export_keying_material`)? | source check |
| OQ-11 | Nonce delivery channel for admission v2 under the pinned moq-transport | prototype spike |
| D-1 | How do allowlists/access tokens reach relays without breaking rule 3? | human decision |
