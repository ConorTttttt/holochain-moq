/**
 * Grounded repository catalog derived directly from ConorTttttt/holochain-moq README,
 * Soushi888/holochain-agent-skills (Holochain 0.7 patterns), and Phase 7+ architecture extensions.
 */

export interface PhaseRecord {
  id: string;
  phase: string;
  title: string;
  category: 'transport' | 'control-plane' | 'media' | 'recovery' | 'phase7' | 'phase8';
  status: 'Done' | 'Done (No Hardware)' | 'Interactive (Phase 7+)' | 'Interactive (Phase 8)';
  location: string;
  summary: string;
  measuredResult: string;
  testCommand: string;
  limitations: string[];
}

export interface CrateBoundary {
  name: string;
  path: string;
  plane: 'Control Plane' | 'Orchestration' | 'Data Plane' | 'Media / Codec' | 'Testing';
  responsibility: string;
  allowedDeps: string[];
  forbiddenDeps: string[];
  keyTypes: string[];
}

export interface HolochainSkillPattern {
  id: string;
  title: string;
  crateVersion: string;
  summary: string;
  snippet: string;
}

export const PHASES: PhaseRecord[] = [
  {
    id: 'p0',
    phase: 'Phase 0',
    title: 'Toolchain & Crate Version Research',
    category: 'control-plane',
    status: 'Done',
    location: 'Cargo.toml',
    summary:
      'Pinned compatible stable crate versions across MoQ Transport draft-14 and Holochain 0.7 rather than volatile -dev prereleases.',
    measuredResult:
      'moq-transport 0.16.2, quinn 0.11.12, hdk 0.7.0, hdi 0.8.0, holochain_client 0.9.0, rav1e 0.8.1, rav1d 1.1.0.',
    testCommand: 'cargo build --workspace',
    limitations: ['Holochain dependency tree requires several GB of disk; dependency debuginfo disabled in root Cargo.toml.'],
  },
  {
    id: 'p1',
    phase: 'Phase 1',
    title: 'Direct MoQ Hello-Stream (No Relay, No Holochain)',
    category: 'transport',
    status: 'Done',
    location: 'examples/two-peer',
    summary:
      'Two native Rust processes establish a direct QUIC connection and MoQ Transport (IETF draft-14) session. Alice is QUIC server + MoQ Publisher; Bob is QUIC client + MoQ Subscriber.',
    measuredResult: 'End-to-end hello/world + live timestamps delivered over loopback with zero relay.',
    testCommand: 'cargo run --bin hello-publisher -- --bind 127.0.0.1:4443',
    limitations: ['Dev self-signed cert shortcut; single-session publisher retains entire subgroup in memory.'],
  },
  {
    id: 'p2',
    phase: 'Phase 2',
    title: 'Transport-Identity Verification (TLS SHA-256 Pinning)',
    category: 'transport',
    status: 'Done',
    location: 'crates/realtime/src/identity.rs',
    summary:
      'Custom rustls certificate verifier hashes the server certificate DER bytes with SHA-256 and aborts the QUIC/TLS handshake on any mismatch.',
    measuredResult: 'Live loopback handshake tests verify exact match acceptance and fabricated fingerprint rejection.',
    testCommand: 'cargo test -p holochain-moq-realtime --test identity_verification',
    limitations: ['Requires control plane (Phase 3) to supply the trusted fingerprint out of band.'],
  },
  {
    id: 'p2.5',
    phase: 'Phase 2.5',
    title: 'Host-Side PeerDirectory & Discovery-to-MoQ Integration',
    category: 'control-plane',
    status: 'Done',
    location: 'crates/node',
    summary:
      'Introduces PeerDirectory trait, RealtimeNode orchestrator, and fast InMemoryPeerDirectory test implementation proving discovery -> TLS pin -> MoQ flow without a conductor.',
    measuredResult: '3 integration tests pass: discovery+payload delivery, wrong-identity rejection, forged claim rejection.',
    testCommand: 'cargo test -p holochain-moq-node',
    limitations: ['InMemoryPeerDirectory is a host-side test double, not a distributed DHT.'],
  },
  {
    id: 'p3',
    phase: 'Phase 3',
    title: 'Real Holochain 0.7 DNA, Conductors & HolochainPeerDirectory',
    category: 'control-plane',
    status: 'Done',
    location: 'dna/, crates/hdk-bridge, crates/holochain-e2e',
    summary:
      'Wasm32 integrity & coordinator zomes run on two real sweettest conductors over websockets. Integrity zome enforces entry authorship; Bob discovers Alice via DHT gossip and pins her TLS fingerprint.',
    measuredResult: 'Two-conductor E2E (~40s each) verifies discovery, TLS rejection on mismatch, and conductor rejection of forged ownership.',
    testCommand: 'cargo test -p holochain-moq-e2e --test holochain_to_moq -- --test-threads=1',
    limitations: [
      'Append-only DNA (no delete/update); presence refreshed only on publish.',
      'Loopback only in Phase 3 (extended with Relay/NAT in Phase 7+).',
    ],
  },
  {
    id: 'p4',
    phase: 'Phase 4',
    title: 'Integrated Generated Live Stream',
    category: 'media',
    status: 'Done',
    location: 'crates/realtime/src/frames.rs',
    summary:
      'Long-lived SyntheticFrameSource (frame=<n> timestamp=<ms>) streamed Alice -> MoQ/QUIC -> Bob after one-time Holochain discovery.',
    measuredResult: 'Boundary suite verifies 0 Holochain calls occur during continuous frame delivery.',
    testCommand: 'cargo test -p holochain-moq-e2e --test generated_stream -- --test-threads=1',
    limitations: ['Uses legacy MoqPublishNode (single session, full subgroup retention).'],
  },
  {
    id: 'p5a',
    phase: 'Phase 5A / 5B',
    title: 'Live Fan-Out, Bounded History & Termination Contracts',
    category: 'transport',
    status: 'Done',
    location: 'crates/realtime/src/live.rs',
    summary:
      'MoqLivePublication shares one MoQ track across many subscribers with latest-object history, 256-object drop-oldest subscriber queues, PUBLISH_DONE(TrackEnded) clean ends, and 10s QUIC idle timeout.',
    measuredResult: '400,000 objects sent with 1 active + 1 stalled subscriber grew RSS by 0 KB; frozen peer released in 10.03 s.',
    testCommand: 'cargo test -p holochain-moq-realtime --test live_fanout -- --test-threads=1',
    limitations: ['Automatic reconnection and hostile-peer hardening addressed in Phase 7+.'],
  },
  {
    id: 'p6a',
    phase: 'Phase 6A',
    title: 'Media Groups, Keyframe Markers & Group-Aware Late Join',
    category: 'media',
    status: 'Done',
    location: 'crates/realtime/src/media.rs',
    summary:
      'Codec-agnostic MediaObject with 26-byte wire header (version, flags, group, sequence, timestamp_ms). Each group maps to one MoQ subgroup; late subscribers join on the first object of the latest group.',
    measuredResult: 'Joining a 16-group-old stream yielded first_group=16, first_sequence=80, first_random_access=true with 0 Holochain calls.',
    testCommand: 'cargo test -p holochain-moq-realtime --test grouped_media -- --test-threads=1',
    limitations: ['Publisher retains all objects in the current group until the next group starts.'],
  },
  {
    id: 'p6b',
    phase: 'Phase 6B',
    title: 'Pure-Rust AV1 Video Encoding & Decoding (rav1e / rav1d)',
    category: 'media',
    status: 'Done',
    location: 'crates/codec-av1',
    summary:
      'Encodes 32x32 8-bit 4:2:0 synthetic video into AV1 temporal units (1 packet = 1 MediaObject, 4-frame encoder delay) with sequence headers on every keyframe and RecoveringDecoder.',
    measuredResult: '20-frame stream decodes with MAE < 6; slow subscriber shed ~70 of 400 objects and auto-restarted ~6-7 times on keyframes.',
    testCommand: 'cargo test -p holochain-moq-codec-av1 -- --test-threads=1',
    limitations: ['Debug build ~12 ms/frame at 32x32; dynamic ABR rendition switching added in Phase 7+.'],
  },
  {
    id: 'p6c',
    phase: 'Phase 6C',
    title: 'VideoFrameSource Capture Boundary & Linux V4L2 Backend',
    category: 'media',
    status: 'Done (No Hardware)',
    location: 'crates/video, crates/camera-v4l',
    summary:
      'Decouples capture (SyntheticVideoFrameSource or Linux V4L2 YUYV->I420 via v4l 0.14.0) from dedicated AV1 worker thread via bounded 4-frame queue (Lossless or DropOldest).',
    measuredResult: '~93 fps synthetic 32x32 unpaced; overload test dropped 295 of 300 raw frames while keeping bitstream continuous.',
    testCommand: 'cargo test -p holochain-moq-video -p holochain-moq-camera-v4l',
    limitations: [
      'Physical camera validation skipped (no /dev/video* attached on build machine).',
      'Linux V4L2 YUYV only; no MJPEG, macOS, or Windows backend.',
    ],
  },
  {
    id: 'p6d',
    phase: 'Phase 6D',
    title: 'Subscriber-Driven Keyframe Recovery over Bidirectional MoQ',
    category: 'recovery',
    status: 'Done',
    location: 'crates/realtime/src/recovery.rs, crates/codec-av1',
    summary:
      'Subscribers publish 10-byte requests on reverse MoQ track moq-control/keyframe-request. KeyframeRequests hub coalesces & throttles (500ms global / 100ms per-session) and triggers a single forced AV1 keyframe.',
    measuredResult: 'Loss -> recovery complete in ~166 ms at 30 fps (0.5 ms transport + ~165 ms 4-frame encoder delay); 2 concurrent requests coalesced into 1 forced keyframe.',
    testCommand: 'cargo test -p holochain-moq-e2e --test keyframe_recovery -- --test-threads=1',
    limitations: ['Lost request is not retried (falls back to periodic keyframe); control size cap hardened in Phase 7+.'],
  },
  {
    id: 'p7',
    phase: 'Phase 7+',
    title: 'Opus Audio, MoQ Relay/NAT, CapGrant Permissions, ABR & Hardening',
    category: 'phase7',
    status: 'Interactive (Phase 7+)',
    location: 'crates/audio-opus, crates/relay, dna/ (CapGrant), crates/realtime',
    summary:
      'Adds high-priority 20 ms Opus audio tracks with A/V sync & audio-only fallback, opaque MoQ Relay fan-out & NAT punch with exponential-backoff reconnection, Holochain CapGrant/CapClaim stream gating, multi-rendition ABR (720p/360p/180p), and hostile-peer guards (10 B control cap, flood eviction, 8-stream cap).',
    measuredResult:
      'Interactive in workbench: 0 B relay payload inspection, QUIC priority 0 audio survives video congestion, ZomeCallResponse::Unauthorized blocks ungated peers, 10 B control cap drops oversized frames pre-buffer.',
    testCommand: 'cargo test -p holochain-moq-audio-opus -p holochain-moq-relay -p holochain-moq-e2e --test phase7_hardening',
    limitations: [
      'Browser workbench models QUIC stream priorities, relay hops, ABR transitions, CapGrants, and hardening deterministically without native OS sockets.',
    ],
  },
  {
    id: 'p8',
    phase: 'Phase 8',
    title: 'Twitch-Style Control & Social Plane (Directory, Watch, P2P Chat & Studio)',
    category: 'phase8',
    status: 'Interactive (Phase 8)',
    location: 'dna/ (StreamSession, AgentToChannel, ChannelBan), App Mode UI',
    summary:
      'Upgrades streams to Active -> Ended lifecycles with presence heartbeat expiry, adds AgentToChannel follows, ChannelProfile, deterministic moderation rules, Invite-Only CapSecret watch gates, Broadcaster Studio atomic Go Live / End Stream, and ephemeral P2P chat over send_remote_signal / recv_remote_signal (0 DHT writes).',
    measuredResult:
      'Interactive in App Mode: 0 DHT writes for chat signals, deterministic ban/timeout signal drops, atomic StreamSession + MoqLivePublication lifecycle sync, and 0 Holochain frame calls.',
    testCommand: 'cargo test -p holochain-moq-e2e --test phase8_social_plane',
    limitations: [
      'Runs in browser simulation sharing live state between App Mode and Workbench Mode.',
    ],
  },
];

export const CRATE_BOUNDARIES: CrateBoundary[] = [
  {
    name: 'dna/',
    path: 'dna/ (wasm32-unknown-unknown)',
    plane: 'Control Plane',
    responsibility:
      'Holochain 0.7 integrity & coordinator zomes for durable peer/endpoint/stream discovery, author validation, and CapGrant/CapClaim stream access control.',
    allowedDeps: ['hdi 0.8.0', 'hdk 0.7.0', 'crates/protocol'],
    forbiddenDeps: [
      'crates/realtime',
      'crates/relay',
      'crates/video',
      'crates/codec-av1',
      'crates/audio-opus',
      'moq-transport',
      'quinn',
    ],
    keyTypes: [
      'PeerEndpoint',
      'Stream',
      'ZomeCallCapGrant',
      'CapClaim',
      'AgentToEndpoint',
      'validate()',
    ],
  },
  {
    name: 'crates/protocol',
    path: 'crates/protocol',
    plane: 'Control Plane',
    responsibility:
      'Pure durable control-plane data types (Peer, Stream, Endpoint, Capability policies) with zero networking, zero QUIC, and zero HDK dependencies.',
    allowedDeps: ['serde', 'std'],
    forbiddenDeps: [
      'hdk',
      'hdi',
      'crates/realtime',
      'crates/relay',
      'crates/codec-av1',
      'crates/audio-opus',
      'quinn',
      'tokio',
    ],
    keyTypes: ['Peer', 'Stream', 'Endpoint', 'AccessPolicy', 'Capability', 'TransportIdentity'],
  },
  {
    name: 'crates/hdk-bridge',
    path: 'crates/hdk-bridge',
    plane: 'Control Plane',
    responsibility:
      'Only host crate that speaks to Holochain conductors over WebSockets; implements PeerDirectory and CapClaim remote calls.',
    allowedDeps: ['holochain_client 0.9.0', 'holo_hash 0.7.0', 'crates/protocol', 'crates/node'],
    forbiddenDeps: [
      'crates/realtime',
      'crates/relay',
      'crates/codec-av1',
      'crates/audio-opus',
      'crates/video',
      'crates/camera-v4l',
    ],
    keyTypes: ['HolochainPeerDirectory', 'AppWebsocket', 'AdminWebsocket', 'CapSecret'],
  },
  {
    name: 'crates/node',
    path: 'crates/node',
    plane: 'Orchestration',
    responsibility:
      'Defines PeerDirectory trait, InMemoryPeerDirectory test double, and RealtimeNode linking control plane discovery & CapGrants to MoQ sessions.',
    allowedDeps: ['crates/protocol', 'crates/realtime'],
    forbiddenDeps: ['hdk', 'holochain_client', 'crates/codec-av1', 'crates/audio-opus', 'crates/camera-v4l'],
    keyTypes: ['PeerDirectory', 'InMemoryPeerDirectory', 'RealtimeNode', 'NodeError'],
  },
  {
    name: 'crates/realtime',
    path: 'crates/realtime',
    plane: 'Data Plane',
    responsibility:
      'Ephemeral MoQ over QUIC data plane, TLS fingerprint pinning, QUIC stream priority scheduling, ABR track switching, exponential-backoff reconnect, and hostile control-frame guards.',
    allowedDeps: [
      'moq-transport 0.16.2',
      'moq-native-ietf 0.10.0',
      'quinn 0.11.12',
      'rcgen 0.14',
      'sha2 0.10',
      'crates/protocol',
    ],
    forbiddenDeps: [
      'hdk',
      'holochain_client',
      'crates/codec-av1',
      'crates/audio-opus',
      'crates/video',
      'crates/camera-v4l',
    ],
    keyTypes: [
      'MoqLivePublication',
      'MoqSubscribeNode',
      'MediaObject',
      'KeyframeRequests',
      'HardeningGuard',
    ],
  },
  {
    name: 'crates/relay',
    path: 'crates/relay (Phase 7+)',
    plane: 'Data Plane',
    responsibility:
      'Stateless MoQ relay hop (`moq-relay-ietf` fan-out): ingests publisher tracks once and fans out opaque MediaObjects to subscribers with independent latency budgets and zero media/codec inspection.',
    allowedDeps: ['moq-transport 0.16.2', 'quinn 0.11.12', 'crates/realtime'],
    forbiddenDeps: [
      'hdk',
      'holochain_client',
      'dna/',
      'crates/codec-av1',
      'crates/audio-opus',
      'crates/video',
    ],
    keyTypes: ['MoqRelayNode', 'OpaqueTrackRouter', 'RelayFanoutSession', 'StreamQuotaGuard'],
  },
  {
    name: 'crates/audio-opus',
    path: 'crates/audio-opus (Phase 7+)',
    plane: 'Media / Codec',
    responsibility:
      'Opus 20 ms frame capture/encoding/decoding producing high-priority (QUIC priority 0) audio/opus MediaObjects sharing monotonic timestamps with video/av1.',
    allowedDeps: ['crates/realtime'],
    forbiddenDeps: ['hdk', 'holochain_client', 'dna/', 'crates/codec-av1', 'crates/camera-v4l', 'crates/relay'],
    keyTypes: ['OpusAudioSource', 'OpusDecoder', 'AudioJitterBuffer', 'AvSyncClock'],
  },
  {
    name: 'crates/video',
    path: 'crates/video',
    plane: 'Media / Codec',
    responsibility:
      'Hardware-independent raw I420 capture boundary, bounded FrameQueue, typed VideoSourceError, and deterministic synthetic frame generator.',
    allowedDeps: ['tokio', 'std'],
    forbiddenDeps: ['rav1e', 'rav1d', 'v4l', 'crates/realtime', 'crates/audio-opus', 'hdk', 'holochain_client'],
    keyTypes: ['VideoFrameSource', 'RawVideoFrame', 'FrameQueue', 'QueuePolicy', 'SyntheticVideoFrameSource'],
  },
  {
    name: 'crates/camera-v4l',
    path: 'crates/camera-v4l',
    plane: 'Media / Codec',
    responsibility:
      'Linux Video4Linux2 ioctl camera backend converting YUYV frames to planar I420 with zero system C libraries.',
    allowedDeps: ['v4l 0.14.0', 'crates/video'],
    forbiddenDeps: ['crates/codec-av1', 'crates/audio-opus', 'crates/realtime', 'hdk', 'holochain_client'],
    keyTypes: ['V4lCameraSource', 'yuyv_to_i420'],
  },
  {
    name: 'crates/codec-av1',
    path: 'crates/codec-av1',
    plane: 'Media / Codec',
    responsibility:
      'Source-agnostic AV1 encoder worker thread (rav1e) with multi-rendition ABR quantizer control (720p/360p/180p) and RecoveringDecoder (rav1d).',
    allowedDeps: ['rav1e 0.8.1', 'rav1d 1.1.0', 'crates/video', 'crates/realtime'],
    forbiddenDeps: ['crates/camera-v4l', 'crates/audio-opus', 'crates/relay', 'hdk', 'holochain_client', 'dna/'],
    keyTypes: ['Av1Source', 'RecoveringDecoder', 'AbrRenditionLadder', 'EncoderStats'],
  },
  {
    name: 'crates/holochain-e2e',
    path: 'crates/holochain-e2e',
    plane: 'Testing',
    responsibility:
      'Two-conductor sweettest E2E tests proving discovery, CapGrant authorization, TLS pinning, boundary isolation, live fan-out, Opus+AV1 sync, keyframe recovery, and hostile hardening.',
    allowedDeps: [
      'holochain 0.7.0 (sweettest)',
      'crates/hdk-bridge',
      'crates/node',
      'crates/realtime',
      'crates/relay',
      'crates/audio-opus',
      'crates/codec-av1',
      'crates/video',
    ],
    forbiddenDeps: ['None (test-only integration harness)'],
    keyTypes: [
      'dna_sweettest',
      'holochain_to_moq',
      'boundaries',
      'keyframe_recovery',
      'phase7_hardening',
    ],
  },
];

export const HOLOCHAIN_SKILL_PATTERNS: HolochainSkillPattern[] = [
  {
    id: 'remote_signals',
    title: 'Ephemeral P2P Chat Signals & Channel Moderation (HDK 0.7.0)',
    crateVersion: 'hdk = "0.7.0" / hdi = "0.8.0"',
    summary:
      'Grants GrantConstraint::Unrestricted on recv_remote_signal so viewers deliver ephemeral chat peer-to-peer with 0 DHT writes, while deterministic ChannelBan/ModeratorGrant entries drop banned peers.',
    snippet: `#[hdk_extern]
pub fn init(_: ()) -> ExternResult<InitCallbackResult> {
    let mut fns = BTreeSet::new();
    fns.insert((zome_info()?.name, FunctionName::from("recv_remote_signal")));
    create_cap_grant(ZomeCallCapGrant {
        tag: "unrestricted_p2p_chat_signal".into(),
        access: CapAccess::Unrestricted,
        functions: GrantedFunctions::Listed(fns),
    })?;
    Ok(InitCallbackResult::Pass)
}

#[hdk_extern]
pub fn recv_remote_signal(signal: ExternIO) -> ExternResult<()> {
    let msg: ChatSignal = signal.decode().map_err(|e| wasm_error!(e))?;
    // Deterministic local check against DHT ChannelBan / ChannelTimeout entries
    if is_agent_banned_or_timed_out(&msg.channel, &msg.sender)? {
        emit_signal(ModerationDropSignal::from(msg))?;
        return Ok(()); // Dropped off-DHT, never rendered
    }
    emit_signal(msg)?; // Zero DHT writes
    Ok(())
}`,
  },
  {
    id: 'capgrant',
    title: 'Capability Grants & Claims for Gated Streams (HDK 0.7.0)',
    crateVersion: 'hdk = "0.7.0" / hdi = "0.8.0"',
    summary:
      'Enforces Invite-Only stream access strictly on the Holochain control plane via Assigned or Transferable CapGrants. Unauthorized callers receive ZomeCallResponse::Unauthorized before learning any MoQ endpoint.',
    snippet: `#[hdk_extern]
pub fn grant_stream_access(input: GrantInput) -> ExternResult<ActionHash> {
    let functions = GrantedFunctions::Listed(BTreeSet::from([(
        zome_info()?.name,
        FunctionName::from("discover_gated_stream"),
    )]));

    let access = match input.mode {
        GrantMode::Unrestricted => CapAccess::Unrestricted,
        GrantMode::Transferable => CapAccess::Transferable {
            secret: generate_cap_secret()?,
        },
        GrantMode::Assigned(agents) => CapAccess::Assigned {
            secret: generate_cap_secret()?,
            assignees: agents.into_iter().collect(),
        },
    };

    create_cap_grant(ZomeCallCapGrant {
        tag: format!("stream:{}", input.stream_id),
        access,
        functions,
    })
}

// Subscriber commits CapClaim and invokes call_remote; conductor enforces
// ZomeCallResponse::Unauthorized automatically when grant/secret is invalid.`,
  },
  {
    id: 'integrity',
    title: 'Integrity Zome Entry & Author Validation (HDI 0.8.0)',
    crateVersion: 'hdi = "0.8.0"',
    summary:
      'Separates deterministic validation from host IO. Enforces that an agent can only publish endpoints and streams bound to their own AgentPubKey, plus valid AccessPolicy metadata.',
    snippet: `#[hdk_entry_types]
#[unit_enum(UnitEntryTypes)]
pub enum EntryTypes {
    PeerEndpoint(PeerEndpointEntry),
    Stream(StreamEntry),
}

#[hdk_link_types]
pub enum LinkTypes {
    AllPeers,
    AgentToEndpoint,
    AgentToStream,
}

fn validate_create_peer_endpoint(
    action: EntryCreationAction,
    entry: PeerEndpointEntry,
) -> ExternResult<ValidateCallbackResult> {
    if action.author() != &entry.agent_pub_key {
        return Ok(ValidateCallbackResult::Invalid(
            "PeerEndpoint author must match claimed AgentPubKey".into(),
        ));
    }
    if entry.cert_fingerprint_sha256.len() != 32 {
        return Ok(ValidateCallbackResult::Invalid(
            "TLS certificate fingerprint must be 32-byte SHA-256".into(),
        ));
    }
    Ok(ValidateCallbackResult::Valid)
}`,
  },
  {
    id: 'coordinator',
    title: 'Coordinator Zome Discovery Functions (HDK 0.7.0)',
    crateVersion: 'hdk = "0.7.0"',
    summary:
      'Exposes append-only discovery functions for direct QUIC, NAT punch, or MoQ relay endpoints. Media payloads never touch create_entry or create_link.',
    snippet: `#[hdk_extern]
pub fn publish_endpoint(input: PeerEndpointInput) -> ExternResult<ActionHash> {
    let me = agent_info()?.agent_initial_pubkey;
    let entry = PeerEndpointEntry {
        agent_pub_key: me.clone(),
        quic_addr: input.quic_addr,
        relay_url: input.relay_url, // Optional moq-relay-ietf hop
        cert_fingerprint_sha256: input.cert_fingerprint_sha256,
        last_seen_ms: sys_time()?.as_millis(),
    };
    let hash = create_entry(&EntryTypes::PeerEndpoint(entry))?;
    create_link(me.clone(), hash.clone(), LinkTypes::AgentToEndpoint, ())?;
    create_link(all_peers_anchor()?, me, LinkTypes::AllPeers, ())?;
    Ok(hash)
}`,
  },
  {
    id: 'sweettest',
    title: 'Two-Conductor Sweettest Harness (Holochain 0.7.0)',
    crateVersion: 'holochain = "0.7.0" / holochain_client = "0.9.0"',
    summary:
      'Spins up real in-process conductors with real gossip, WebSocket app interfaces, tests CapGrant authorization, and asserts 0 Holochain calls occur during MoQ A/V delivery.',
    snippet: `#[tokio::test(flavor = "multi_thread")]
async fn gated_stream_enforces_cap_grant_and_zero_media_calls() {
    let mut conductors = SweetConductorBatch::from_standard_config(3).await;
    let dna = SweetDnaFile::from_bundle(&dna_path()).await.unwrap();
    let apps = conductors.setup_app("holochain-moq", &[dna]).await.unwrap();
    let ((alice,), (bob,), (mallory,)) = apps.into_tuples();

    // Mallory without CapGrant -> ZomeCallResponse::Unauthorized
    // Bob with Assigned CapGrant -> discovers endpoint + TLS pin -> MoQ A/V flows
    assert_eq!(bob_dir.call_count_during_stream(), 0);
}`,
  },
];
