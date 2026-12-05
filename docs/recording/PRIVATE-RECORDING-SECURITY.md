# Private recording security

## Authority and rights

Recording starts disabled for every broadcast, including invite-only sessions. Only the authenticated publisher owner may opt in for that publication. The UI identifies the recording state and selected sources before private capture begins. Capture of additional participants or system audio requires explicit source and policy confirmation. If required consent is absent, leave private recording disabled.

| Action | Authority |
| --- | --- |
| Watch live | Existing private session admission and watch ownership. Live credentials expire with their live scope. |
| Capture publisher source | Authenticated publisher owner, explicit per-session opt-in and applicable consent policy. Viewer and moderator roles confer no in-app capture ability. |
| Play private recording | Independently verified durable grant binding issuer, recipient key, package digest, lifetime, policy generation and Stream right. |
| Retain managed offline | An independent verified ManagedOffline grant. Cache ciphertext with offline expiry and key custody policy. Use available trusted local time policy. Where expiry cannot be enforced acceptably, disallow private offline grants. |
| Export plaintext | Separate Export right and explicit owner policy. Off by default for private recordings. Confirm destination and make the persistence consequence clear. |
| Produce or redistribute a clip, highlight or recording | Separate creator and redistribution approval, binding the exact derivative digest and intended audience. A playback or export grant does not issue recipient grants, publish to a catalogue or relicense content. |

Publisher identity proves authorship of the recording provenance statement. It is not a copyright adjudication, participant consent, downstream grant or review approval. Record those decisions through the existing application policy surfaces or leave dependent release disabled.

## Isolation and key custody

- Private capture requires a verified authenticated encrypted spool before enabling the tap. Store journal, segments, temp files, caches and previews in that domain, including during mux, recovery and packaging. Use a reviewed encrypted filesystem or a reviewed local library with per-recording keys. A muxer that needs seekable plaintext must receive a bounded in-memory or authenticated seekable view. Never write unencrypted fallback files. Raw keys stay in user-bound protected storage through configured platform/lair-backed custody after platform acceptance.
- Generate fresh Core content keys and nonces under the reviewed package contract. Separate spool, package, grant wrapping, creator signing and transport identities. Verify recipient encryption-key ownership, expiry and generation through the accepted Holochain identity adapter before wrapping a key. On wrong issuer, recipient, digest, scope, epoch or unknown schema, fail closed. No assumption of licence or payment is derived from transport.
- Keep all private metadata and immutable package pointers out of public discovery unless separately approved for minimal exposure. The public DHT carries no media, keys, wrapped grants, plaintext digests, private thumbnails or allowlists. Persistent hosts hold ciphertext and minimal opaque metadata. Ciphertext lengths, timing and host access can expose correlations. Use separate packages per visibility/authorization policy, optional reviewed padding and a minimal retention surface.
- Keep the app control and diagnostics origin-protected and loopback under the existing delivery model. Exclude keys, grants, credentials, private IDs, participant lists, filenames, titles, temporary locations and decoded payloads from logs, crash artifacts and telemetry. Production integration must review backup restore permissions and encrypted key recovery explicitly.

## Revocation, deletion and attack cases

A private withdrawal or revocation blocks future grants, transfer authorization and managed decryption on refreshed policy. On revocation, invalidate any cached grants and remove managed references where policy permits. Reissuing a restricted audience after a key exposure requires a new package with new encryption keys and verified permissions. Existing authorized plaintext, offline caches before refresh, and untrusted copies can persist. The application cannot prevent an admitted viewer from using external capture. State these limits in product copy.

| Risk | Required acceptance evidence |
| --- | --- |
| Live token used for recording retrieval | Prove rejected before key release, including private manifest and CDN/storage handle leakage cases. |
| Former viewer, moderator or signer attempts to record or share | Enforce owner binding for capture and independently verified release/grant scopes, including identity rotation. |
| Storage host sends wrong bytes, stale manifest or false custody claim | Fail integrity checks before decode and confirm availability separately with independently verified retrieval. |
| Interrupted private write, disk exhaustion or reboot | Persistent artifacts are encrypted, only complete segments recover, and the live stream continues without recorder blocking. |
| Unauthorized account opens existing library or backup | Exercise user/key isolation, safe path handling and missing-key failure on each target platform. |
| Revoked or wrong-context grant | Reject mismatch and replay across owner, package, recipient or policy generation. Explain the offline window from verified grant policy. |
| Data ends up in crash reports, public catalogue or DHT | Inspect sanitized logs, allowed storage paths, temporary files and all publication metadata under controlled test conditions. |

The direct authenticated grant channel remains required in the initial design. CORE-009 research does not authorize a DHT mailbox exception.

[Media Core architecture](https://github.com/ConorTttttt/holochain-media-core/blob/9027a1026dff0bf62f655dfbbb99ec54fd0a44f9/docs/architecture.md) · [CORE-009 research](https://github.com/ConorTttttt/holochain-media-core/blob/9027a1026dff0bf62f655dfbbb99ec54fd0a44f9/docs/ASYNCHRONOUS-PRIVATE-DELIVERY.md)
