# Audio and video publication architecture (Sprint 3.6 Task 6)

Decision: the owner chose option B (one shared connection) on 2026-12-29. Option A (two connections) remains a possible later choice. See
decision 2 in [OWNER-DECISIONS.md](../sprint36/OWNER-DECISIONS.md).

Implemented in `crates/realtime` (tests: `tests/shared_tracks.rs`), with these differences from section 3:
- `bind_with_tracks` takes the primary track by name and the others as `TrackSpec { name, priority }`. The publication keeps writing the
  primary track itself and returns a `TrackHandle` for each other one. There is no `recovery` flag: recovery is always the primary track's.
- `subscribe_tracks_with_cancel` returns one `MoqSubscription` for each track. As with admission, `TrackAbsent` is reported by the first
  `recv()`, because the subscribe call returns before the publisher answers.
- `RenewingSubscription` still renews a single track. No application uses it.

Status of the rest: EVALUATION AND INTERFACE PROPOSAL. Code facts were read from commit
`5139eb4` (PR #16); statements marked INFERRED were not confirmed by a test. No DNA, `crates/protocol` or dependency change
is proposed. Codex owns the browser and application audio code; this document only defines what the networking layer
must provide.

## 1. What the code does today (read, not executed)

| Fact | Evidence |
|---|---|
| A `Session` carries exactly one `namespace` and one `track`; there is no audio field. | `crates/protocol/src/session.rs:72-100` |
| An agent's endpoint advertisements are returned newest first; there is no field that distinguishes a video endpoint from an audio endpoint, and `Endpoint` is `{kind, address, transport_identity}`. | `dna/coordinator/src/lib.rs:118-134`, `crates/protocol/src/endpoint.rs:38-43` |
| Stream advertisements collapse to one per stream id; the first publisher owns the id. | `dna/coordinator/src/lib.rs:182-250` |
| `MoqLivePublication` binds one QUIC endpoint and creates exactly one track. One bind means one endpoint, one admission registry slot and one fingerprint. | `crates/realtime/src/live.rs:226-243` |
| `MoqSubscribeNode::subscribe_inner` runs transport setup, signing, admission and subscription for ONE track per connection. | `crates/realtime/src/subscribe.rs:228-` |
| Codex's published design (`docs/sprint3/LIVE-AUDIO-INTEGRATION.md` on `feat/sprint3-live-audiovisual-integration`) asks for optional audio "under the same admitted namespace and endpoint" and for one media epoch per admitted connection. | that document, rows "Track publication" and "Admitted subscriber" |

Consequence: a second publication with its own endpoint (the 3.5B and 3.6A "two publications" pattern) is NOT discoverable
through the current directory without further convention, because both advertisements belong to the same agent, the viewer
takes the newest live one, and nothing says which endpoint carries which track. INFERRED: viewers would resolve only one of them.

## 2. Options

### A. Two publications, two endpoints, two admissions (current networking capability)
- Works inside `crates/realtime` today (shared `AccessControl`, tested in `nf_36a_cancel`).
- Needs an authenticated way to advertise the second endpoint. Without a DNA change the only carrier is an additional
  `EndpointAdvertisement` for the same agent, which the directory cannot label.
- A watch uses two QUIC connections, two admissions, two cap slots, and two renewal cycles; tab and sibling interactions grow.
- Association of audio to video rests on a naming convention and on out-of-band identity of the two fingerprints. Weak.

### B. One publication, two tracks, one endpoint, one admission (RECOMMENDED)
- One QUIC endpoint, one certificate fingerprint, one directory endpoint advertisement and one `Session` record, exactly as today.
- Video stays in `Session.track`. Audio is a second track in the SAME namespace with a name derived from the video track
  by a documented rule, for example `<Session.track>.audio`. No `Session` change, so no DNA hash change.
- Authentication and association come for free: both tracks are served only to a connection that has been admitted, over one
  pinned TLS channel. A viewer cannot obtain the audio track without the same proof that gates video, and one `set_policy`
  or one 0x4145 expiry ends both.
- One connection per watch: one cap slot (instead of two), one renewal cycle, one jitter, no sibling or tab pairing problem
  between audio and video. Two independent tabs are still two connections and stay independent (see
  `RENEWAL-PREDECESSOR-PROPOSAL.md`).
- Matches Codex's stated design and its "one media epoch for the connection".
- Cost: new realtime API on files Claude owns.

### C. Audio inside the video track
Rejected. CLAUDE.md requires separate audio and video tracks and forbids combining them into one payload.

## 3. Recommended interfaces (Option B), exact signatures to be implemented

Publisher (`crates/realtime/src/live.rs`, Claude):
```rust
impl MoqLivePublication {
    /// Existing constructors are unchanged and create one track.
    pub fn bind_with_tracks(
        addr, cert, key, namespace,
        tracks: &[TrackSpec],            // first = primary video track; at most 4
        keyframe_requests: KeyframeRequests,   // applies to the track flagged `recovery`
        access: Option<AccessControl>,
    ) -> Result<(Self, Vec<TrackHandle>)>;
}
pub struct TrackSpec { pub name: String, pub recovery: bool }
// TrackHandle: the same object-writing surface as today's single-track handle, one per track.
```
Subscriber (`crates/realtime/src/subscribe.rs`, Claude):
```rust
impl MoqSubscribeNode {
    /// Subscribe to several tracks of one namespace over ONE admitted connection.
    /// Proof, admission, cancel and renewal apply once to the connection.
    pub async fn subscribe_tracks_with_cancel(
        &mut self, tracks: &[&str], cancel: impl Future<Output = ()> + Send + 'static,
    ) -> Result<MoqSubscriptions>;       // one MoqSubscription-like receiver per track, one shared lifecycle
}
```
Rules the implementation must follow:
1. Track names: `Session.track` for video; audio name `<track>.audio`. Both must pass the existing name validation and be announced
   in the same `tracks_writer` before the peer is read (namespace readiness contract, section 12.1 of the handoff).
2. A track that is announced but absent for a viewer (audio disabled) is reported as `TrackAbsent` from the subscribe call, not as a
   transport error, so the application can fall back to video only. A late-joining audio track is NOT supported in the first iteration.
3. Admission, receive limits, subgroup budget and cancel are per connection. `ReceiveLimits` budgets must be shared across the tracks
   (a hostile publisher must not get N times the budget). Per-track ceilings stay as today.
4. Revocation, 0x4145 expiry and cancel end all tracks of the connection together; `RenewingSubscription` must renew the
   multi-track connection as a unit and keep the first-object rule per track.
5. Keyframe recovery stays on the video track's reverse control track; audio never triggers recovery.
6. The application keeps ownership of generation fencing, `crates/media-timeline` skew and audio sample clock (handoff section 8).

## 4. Test requirements (all must exist and pass before Codex integrates)
- Real QUIC, private session: one proof admits both tracks; both deliver; a non-allowlisted agent gets neither track.
- `set_policy` revoking the agent ends both tracks with 0x4144; public to private ends both with 0x4147.
- Cancel in each phase ends both tracks with `Cancelled` and leaves no registration (extend `nf_36a_cancel`).
- Renewal at a short age: both tracks switch together, no gap above a stated bound, signer calls per cycle equal swaps, task counts return to baseline.
- Receive limits: a hostile publisher flooding the audio track cannot exceed the shared per-subscription budget; a stalled front on one track does not affect the other.
- Audio-absent publisher: `TrackAbsent`, video continues.
- Per-agent cap accounting: one slot per watch; a fifth watch refused only after eight connections.
- Regression: all existing single-track tests unchanged, DNA hashes and `crates/protocol` unchanged.

## 5. Security notes and limits
- Advertising: nothing new is advertised; the existing authenticated endpoint advertisement and transport identity cover both tracks.
- The audio track name is public in the DHT only as a derivable convention, not as extra data. It reveals no allowlist.
- Option B does not fix F-05 or the signing oracle. It reduces the number of signer calls per watch by half (one per renewal, not two).
- Multi-track on one connection concentrates both tracks behind one QUIC connection, so head-of-line behavior is per stream
  and should be unchanged. INFERRED; verify with an impaired-path test before relying on it for latency.
- Option A remains available as a fallback inside `crates/realtime`; it needs a directory convention before it can be discovered
  and is not recommended.

## 6. Approval requested
Approve implementing Option B in `crates/realtime` (Claude-owned files), with an independent review and the tests in section 4.
Codex provides the application-side consumer (`subscribe_tracks_with_cancel`) and the audio track naming rule in its own code.
