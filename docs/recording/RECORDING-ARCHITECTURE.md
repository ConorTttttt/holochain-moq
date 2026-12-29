# Live recording architecture

Design for a publisher-owned recorder at MoQ baseline `516fafa273fca0c25f2fcda9c96298e6b2cc9c1b`. The first milestone records to the publisher's local library. Media Core supplies the future durable packaging, integrity, discovery and retrieval contracts after their respective integration gates pass.

## Capture and ownership

The authorized publish controller creates one recorder for a publication, after the local owner explicitly enables recording and the recorder reserves quota. Bind the recorder to the publisher agent, publication ID and capture generation. Snapshot the private/public policy at start. Treat changes to the owner, clock generation, track configuration or visibility as hard boundaries. A transition to private visibility ends the current segment and stops recording until the publisher explicitly authorizes the private policy.

Tap immutable encoded objects at the publisher boundary, before live fanout. `publish_av` already composes independent video and audio publication sinks. `publish_audio` already constructs the encoded audio object. An application-owned adapter around the existing `MediaPublication` interface can forward the original object to live delivery and offer retained bytes to a disk worker. Existing screenshare uses `MoqLivePublication`; its current publication is video-first. Introduce the audio tap on the coordinated native A/V path once that path exists. A tap archives the publisher's source rendition independently of each viewer's playback, intentional queue drops and transport reconnects. It leaves the native wire format, admission and release cadence intact. [A/V pipeline](../../crates/av-session/src/lib.rs) · [Opus publication](../../crates/audio-transport/src/lib.rs) · [Screenshare publisher](../../crates/screenshare/src/lib.rs)

Capture a single configured primary rendition initially. Record original timestamps, sequence, keyframe/dependency information, track parameters and the source epoch. The worker obtains AV1 initialization from the chosen encoder's sequence header and Opus initialization from the encoder configuration, including measured pre-skip or lookahead, channels and sample rate. A video-only publication has a video-only file. Native packet framing stays on the wire. The mux adapter writes AV1 access units and raw Opus payloads using their container mappings.

Use a bounded nonblocking offer. Proposed pilot limits are 32 MiB and two seconds of queued source media, 4 GiB per active capture, and 1 GiB free-space reserve. Admit only if every bound fits, with tested override limits for fleet deployments. Charge retained payload references as full bytes. The writer has one independently cancellable task. On saturation, stall, disk failure or quota exhaustion, detach the tap and mark the recording incomplete at its last durable boundary. Live publication, renewal, stop and recovery stay under the existing owner and have no recorder I/O in their critical path. A local recorder status can report counts and reason codes.

## Timing and container

Map audio sample positions and video capture PTS through the same explicit publisher `MediaTimeline` relationship used by live playback. Normalize each local epoch to signed integer microseconds before mux timebase conversion. Packet arrival and system clock are useful for diagnostics. Presentation time follows the publisher timeline. Keep any negative preroll distinguishable from timeline zero, and account for Opus pre-skip exactly once. Validate monotonic per-track media positions and checked conversions. Gate the pilot to configurations whose decode and presentation ordering is known. Any future reordered codec requires proper DTS/PTS support before recording.

If trustworthy alignment is absent, preserve video-only recording in the pilot. Future separate-track recovery may expose unaligned streams with an explicit status. Never infer the relationship by independently rebasing each first packet. A capture restart or source discontinuity gets a new epoch with fresh init and alignment. Replay displays a gap when the epoch relationship is unknown. [MediaTimeline](../../crates/media-timeline/src/lib.rs)

| Option | Decision |
| --- | --- |
| Matroska, AV1 and Opus | Pilot mezzanine. The standard mappings support both codecs and independently readable local segments. Close a segment at a verified random-access position. Let the mux library produce the container and validate its output. |
| WebM | Candidate browser derivative after exact mux/profile, decode, seek and parser compatibility is demonstrated on target Chromium and Firefox builds. |
| Fragmented MP4 | Candidate interoperability derivative where exact AV1/Opus browser and native player tests pass. Leave conversion or transcode to the application adapter. |
| HLS | Video app delivery choice for verified, authorized assets. It remains an application-level derivative, produced outside the live publishing path. |

Start with a target segment duration of two seconds and a hard ceiling of eight seconds or 32 MiB. Extend to the next actual random-access point within those bounds. Require an independently decodable start and sufficient Opus preroll for seeking. A source configuration that exceeds the bound or fails to emit random access ends the recording as incomplete. Validate file headers, codec configuration, monotonic timeline, first keyframe and terminal offsets before a segment becomes recoverable. Browser and hardware support for the exact output remain unverified. [Matroska specification](https://datatracker.ietf.org/doc/rfc9559/) · [Matroska codec mappings](https://www.matroska.org/technical/codec_specs.html) · [WebM container](https://www.webmproject.org/docs/container/) · [AV1 ISO media binding](https://aomediacodec.github.io/av1-isobmff/v1.3.0.html)

## Replay and derivatives

Show local items only after finalization or explicit recovery as incomplete. Gate seek on the closed segment index and decoder configuration, then decode forward from the previous independent keyframe and apply audio preroll, with the view starting at the chosen presentation point. Downloaded managed assets use the authorized verified storage reader. On missing bytes, show unavailable ranges and retry bounded fetches.

A highlight is initially an authorized library-local time-range bookmark. A distributable clip is a new package with its own creator provenance and explicit approval. It refers to the verified parent digest and times only when that relationship may be disclosed. Preserve keyframe boundaries or create a tested transcoded derivative for frame-accurate cuts. Parent withdrawal blocks new application-mediated derivative issuance under current policy. Existing authorized exports may persist. A clip cannot broaden the parent's permitted access without a separately verified redistribution decision.

Read the [lifecycle](RECORDING-LIFECYCLE.md), [Media Core integration](MEDIA-CORE-INTEGRATION.md) and [private recording policy](PRIVATE-RECORDING-SECURITY.md) for the proposed durable handoff.
