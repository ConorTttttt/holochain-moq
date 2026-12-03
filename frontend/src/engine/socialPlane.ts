/**
 * Phase 8: Twitch-Style Control & Social Plane (Pure TypeScript Engine)
 *
 * Models durable Holochain 0.7 control-plane state (StreamSession Active -> Ended lifecycle,
 * presence heartbeats, AgentToChannel follows, ChannelProfile, CapGrant gating, and
 * deterministic moderation integrity rules) alongside ephemeral P2P chat via Holochain
 * remote signals (`send_remote_signal` / `recv_remote_signal` with `GrantConstraint::Unrestricted`
 * on `recv_remote_signal`, 0 DHT writes).
 *
 * Media bytes never touch this plane — MoQ over QUIC carries all AV1 video & Opus audio.
 */

import {
  ALICE_AGENT_KEY,
  ALICE_CERT_SHA256,
  BOB_AGENT_KEY,
  CapGrantType,
  CapabilityCheckOutcome,
  MALLORY_AGENT_KEY,
  StreamAccessPolicy,
  VALID_CAP_SECRET,
  evaluateCapabilityAccess,
} from './controlPlane';

export type StreamLifecycleStatus = 'Active' | 'Ended' | 'Expired';

export type StreamCategory =
  | 'All'
  | 'Systems & Rust'
  | 'Audio & DSP'
  | 'Holochain & P2P'
  | '3D & Graphics'
  | 'Security & QUIC';

export const STREAM_CATEGORIES: StreamCategory[] = [
  'All',
  'Systems & Rust',
  'Audio & DSP',
  'Holochain & P2P',
  '3D & Graphics',
  'Security & QUIC',
];

export const HEARTBEAT_TTL_MS = 30_000;

export const KAITO_AGENT_KEY = 'uhCAk5f2e8a1b4c7d903e6f1a2b5c8d0e3f4a7b9c1d2e5f8';
export const MAYA_AGENT_KEY = 'uhCAk8a1c3e5f7b9d204a6c8e0f2b4d6a8c0e2f4b6d8a0c2';
export const DEVON_AGENT_KEY = 'uhCAk2d9b7f5e3c1a806d4b2f0e8c6a4d2b0f8e6c4a2d0b8';
export const NORA_AGENT_KEY = 'uhCAk6c4e2a0f8d6b402c0e8a6f4d2b0c8e6a4f2d0b8c6e4';

export const AVATAR_PRESETS = [
  {
    id: 'alice',
    label: 'Studio Headphones',
    url: '/src/assets/images/avatar_broadcaster_alice_1796250132554.jpg',
  },
  {
    id: 'dev',
    label: 'Minimal Knit',
    url: '/src/assets/images/avatar_broadcaster_dev_1796250132450.jpg',
  },
] as const;

export interface ChannelSocialLink {
  label: string;
  url: string;
}

export interface UpcomingBroadcast {
  id: string;
  title: string;
  category: Exclude<StreamCategory, 'All'>;
  scheduledForIso: string;
  accessPolicy: StreamAccessPolicy;
  /** Clearly marked as Proposed Future Extension (not yet in durable Social DNA) */
  proposedExtension: true;
}

export interface ChannelProfile {
  agentPubKey: string;
  handle: string;
  displayName: string;
  bio: string;
  avatarUrl: string | null;
  avatarInitials: string;
  avatarAccent: string;
  bannerAccent?: string;
  bannerTagline?: string;
  channelRules?: string[];
  /** Proposed Future Extension — not part of baseline durable Social DNA */
  socialLinks?: ChannelSocialLink[];
  /** Proposed Future Extension — not part of baseline durable Social DNA */
  upcomingSchedule?: UpcomingBroadcast[];
}

export type StreamQualityOption = 'video-720p' | 'video-360p' | 'video-180p';

export interface StreamChannel {
  agentPubKey: string;
  profile: ChannelProfile;
  streamId: string;
  title: string;
  description?: string;
  category: Exclude<StreamCategory, 'All'>;
  tags: string[];
  status: StreamLifecycleStatus;
  viewerCount: number;
  followerCount: number;
  startedAtMs: number;
  endedAtMs: number | null;
  lastHeartbeatMs: number;
  thumbnailUrl: string;
  certFingerprintSha256: string;
  accessPolicy: StreamAccessPolicy;
  capGrantType: CapGrantType;
  capSecret: string;
  assignedAgents: string[];
  isLocalBroadcaster: boolean;
  featured?: boolean;
  availableQualities?: StreamQualityOption[];
}

export type ModerationActionKind =
  | 'assign_moderator'
  | 'revoke_moderator'
  | 'timeout_user'
  | 'ban_user'
  | 'unban_user'
  | 'delete_message';

export interface ModerationValidationResult {
  valid: boolean;
  code: 'Valid' | 'InvalidCommit:ModerationUnauthorized' | 'InvalidCommit:CannotBanOwner';
  reason: string;
}

export interface ChannelModerationRecord {
  id: string;
  channelAgentKey: string;
  targetAgentKey: string;
  targetHandle: string;
  kind: 'ban' | 'timeout';
  issuedByAgentKey: string;
  issuedByHandle: string;
  reason: string;
  issuedAtMs: number;
  expiresAtMs: number | null;
}

export interface RemoteChatMessage {
  id: string;
  channelAgentKey: string;
  senderAgentKey: string;
  senderHandle: string;
  senderRole: 'Broadcaster' | 'Moderator' | 'Viewer';
  text: string;
  timestampMs: number;
  deleted: boolean;
  deletedByHandle?: string;
  signalTransport: 'send_remote_signal';
}

export interface DroppedChatSignal {
  id: string;
  channelAgentKey: string;
  senderAgentKey: string;
  senderHandle: string;
  attemptedText: string;
  reasonCode: 'ModerationDrop:SenderBanned' | 'ModerationDrop:SenderTimedOut';
  detail: string;
  timestampMs: number;
}

export interface SocialAuditEvent {
  id: number;
  timestampMs: number;
  plane: 'Holochain DHT' | 'Remote Signal (Off-DHT)' | 'Integrity Zome';
  action: string;
  detail: string;
}

function prependAudit(
  existing: SocialAuditEvent[],
  event: SocialAuditEvent
): SocialAuditEvent[] {
  return [event, ...existing].slice(0, 24);
}

export interface ModeratorActivityEntry {
  id: number;
  timestampMs: number;
  channelAgentKey: string;
  actorHandle: string;
  scope: 'durable_policy' | 'temporary_session';
  action: string;
  targetHandle?: string;
  detail: string;
}

export interface LocalChatFilterPrefs {
  hideDeleted: boolean;
  blockedKeywords: string[];
  showSystemEvents: boolean;
}

export interface FormValidationResult {
  valid: boolean;
  errors: Record<string, string>;
}

export interface SocialPlaneState {
  nowMs: number;
  localAgentKey: string;
  channels: StreamChannel[];
  followedChannelKeys: string[];
  recentlyViewedChannelKeys: string[];
  unlockedChannelKeys: string[];
  moderatorsByChannel: Record<string, { agentPubKey: string; handle: string }[]>;
  bansByChannel: Record<string, ChannelModerationRecord[]>;
  slowModeSecondsByChannel: Record<string, number>;
  lastChatSentAtByChannelAgent: Record<string, number>;
  chatByChannel: Record<string, RemoteChatMessage[]>;
  droppedSignals: DroppedChatSignal[];
  moderatorActivityLog: ModeratorActivityEntry[];
  chatFilterPrefs: LocalChatFilterPrefs;
  auditLog: SocialAuditEvent[];
  holochainControlOps: number;
  remoteSignalsDelivered: number;
  dhtChatWrites: number; // Strictly 0 — chat stays off the DHT via remote signals
  nextEventSeq: number;
}

export function createInitialSocialPlaneState(startMs = 1764711600000): SocialPlaneState {
  const channels: StreamChannel[] = [
    {
      agentPubKey: ALICE_AGENT_KEY,
      profile: {
        agentPubKey: ALICE_AGENT_KEY,
        handle: 'alice_moq',
        displayName: 'Alice Chen',
        bio: 'Systems engineer building holochain-moq — dual-plane P2P video over IETF MoQ draft-14 & Holochain 0.7.',
        avatarUrl: '/src/assets/images/avatar_broadcaster_alice_1796250132554.jpg',
        avatarInitials: 'AC',
        avatarAccent: '#2563eb',
        bannerAccent: '#1d4ed8',
        bannerTagline: 'Dual-plane P2P streaming · Holochain 0.7 + IETF MoQ draft-14',
        channelRules: [
          'Keep discussion focused on P2P media, Holochain, and QUIC engineering.',
          'Never post private keys, CapSecrets, or credentials in live chat.',
          'Respect moderator actions — durable bans propagate on the Social DNA.',
        ],
        socialLinks: [
          { label: 'GitHub Repo', url: 'https://github.com/ConorTttttt/holochain-moq' },
          { label: 'Holochain Skills', url: 'https://github.com/Soushi888/holochain-agent-skills' },
        ],
        upcomingSchedule: [
          {
            id: 'sched-alice-1',
            title: 'QUIC Congestion Control & ABR Ladder Stress Test',
            category: 'Systems & Rust',
            scheduledForIso: '2026-12-05T18:00:00Z',
            accessPolicy: 'Public',
            proposedExtension: true,
          },
          {
            id: 'sched-alice-2',
            title: 'Private Maintainer Review: Social DNA Moderation Schema',
            category: 'Holochain & P2P',
            scheduledForIso: '2026-12-07T20:00:00Z',
            accessPolicy: 'Invite-Only',
            proposedExtension: true,
          },
        ],
      },
      streamId: 'stream-alice-phase8-01',
      title: 'Building holochain-moq Phase 8: AV1 + Opus ABR & Remote Signal Chat',
      description:
        'Live engineering session testing real WebCodecs capture, 26-byte MediaObject framing, reverse keyframe recovery, and clean Holochain/MoQ plane boundaries.',
      category: 'Systems & Rust',
      tags: ['Rust', 'MoQ', 'AV1', 'Opus'],
      status: 'Active',
      viewerCount: 142,
      followerCount: 1284,
      startedAtMs: startMs - 42 * 60_000,
      endedAtMs: null,
      lastHeartbeatMs: startMs - 4_000,
      thumbnailUrl: '/src/assets/images/stream_thumb_rust_moq_1796250131282.jpg',
      certFingerprintSha256: ALICE_CERT_SHA256,
      accessPolicy: 'Public',
      capGrantType: 'Unrestricted',
      capSecret: VALID_CAP_SECRET,
      assignedAgents: [BOB_AGENT_KEY],
      isLocalBroadcaster: true,
      featured: true,
      availableQualities: ['video-720p', 'video-360p', 'video-180p'],
    },
    {
      agentPubKey: KAITO_AGENT_KEY,
      profile: {
        agentPubKey: KAITO_AGENT_KEY,
        handle: 'kaito_dsp',
        displayName: 'Kaito Mori',
        bio: 'Modular synth performer & real-time Opus 20ms low-latency audio tinkerer.',
        avatarUrl: '/src/assets/images/avatar_broadcaster_dev_1796250132450.jpg',
        avatarInitials: 'KM',
        avatarAccent: '#0d9488',
        bannerAccent: '#0f766e',
        bannerTagline: '20ms Opus priority-0 live modular synthesis',
        channelRules: [
          'Audio feedback and DSP patch questions welcome.',
          'No spam or unsolicited link drops.',
        ],
        socialLinks: [
          { label: 'Patch Notes', url: 'https://github.com/ConorTttttt/holochain-moq' },
        ],
        upcomingSchedule: [
          {
            id: 'sched-kaito-1',
            title: 'Opus FEC & Jitter Buffer Resilience Workshop',
            category: 'Audio & DSP',
            scheduledForIso: '2026-12-06T16:30:00Z',
            accessPolicy: 'Public',
            proposedExtension: true,
          },
        ],
      },
      streamId: 'stream-kaito-opus-09',
      title: 'Live 20ms Opus Modular Patch & QUIC Priority-0 Jitter Buffer Jam',
      description:
        'Testing uninterrupted Opus audio stream priority 0 while intentionally throttling video bandwidth across the MoQ ladder.',
      category: 'Audio & DSP',
      tags: ['Opus', 'Modular', 'DSP', 'Low-Latency'],
      status: 'Active',
      viewerCount: 89,
      followerCount: 840,
      startedAtMs: startMs - 78 * 60_000,
      endedAtMs: null,
      lastHeartbeatMs: startMs - 6_000,
      thumbnailUrl: '/src/assets/images/stream_thumb_synth_opus_1796250130828.jpg',
      certFingerprintSha256:
        '3e:19:4b:82:f1:0a:7c:55:2d:91:e4:60:8b:3f:12:4c:9a:70:d2:e1:5f:44:8c:10:6b:29:a5:77:f0:11:3d:88',
      accessPolicy: 'Public',
      capGrantType: 'Unrestricted',
      capSecret: VALID_CAP_SECRET,
      assignedAgents: [ALICE_AGENT_KEY, BOB_AGENT_KEY],
      isLocalBroadcaster: false,
      featured: true,
      availableQualities: ['video-720p', 'video-360p', 'video-180p'],
    },
    {
      agentPubKey: MAYA_AGENT_KEY,
      profile: {
        agentPubKey: MAYA_AGENT_KEY,
        handle: 'maya_dht',
        displayName: 'Maya Lindqvist',
        bio: 'Holochain 0.7 DNA architect researching CapGrants, opaque MoQ relays, and zero-trust P2P rooms.',
        avatarUrl: null,
        avatarInitials: 'ML',
        avatarAccent: '#4f46e5',
        bannerAccent: '#4338ca',
        bannerTagline: 'Zero-trust CapGrant admission & opaque MoQ relay topology',
        channelRules: [
          'Invite-only session: do not redistribute temporary invite tokens.',
          'All moderation rules are validated deterministically.',
        ],
        socialLinks: [],
        upcomingSchedule: [
          {
            id: 'sched-maya-1',
            title: 'Assigned CapGrant Revocation & Re-Keying Walkthrough',
            category: 'Holochain & P2P',
            scheduledForIso: '2026-12-08T19:00:00Z',
            accessPolicy: 'Invite-Only',
            proposedExtension: true,
          },
        ],
      },
      streamId: 'stream-maya-capgrant-04',
      title: 'Private Design Review: Holochain CapGrant Gating & E2E MoQ Relays',
      description:
        'Invite-only architecture walkthrough verifying opaque relay fan-out and Holochain capability-based stream admission.',
      category: 'Holochain & P2P',
      tags: ['Holochain', 'CapGrant', 'Invite-Only', 'Relay'],
      status: 'Active',
      viewerCount: 24,
      followerCount: 615,
      startedAtMs: startMs - 19 * 60_000,
      endedAtMs: null,
      lastHeartbeatMs: startMs - 5_000,
      thumbnailUrl: '/src/assets/images/stream_thumb_holo_dht_1796250132485.jpg',
      certFingerprintSha256:
        '9c:72:04:d1:a8:5e:11:f0:43:b2:69:88:1d:e7:3a:50:c4:21:9b:6f:08:7e:4a:33:d5:12:80:be:4c:61:f9:2a',
      accessPolicy: 'Invite-Only',
      capGrantType: 'Transferable',
      capSecret: VALID_CAP_SECRET,
      assignedAgents: [BOB_AGENT_KEY],
      isLocalBroadcaster: false,
      featured: false,
      availableQualities: ['video-720p', 'video-360p'],
    },
    {
      agentPubKey: DEVON_AGENT_KEY,
      profile: {
        agentPubKey: DEVON_AGENT_KEY,
        handle: 'devon_poly',
        displayName: 'Devon Alvarez',
        bio: 'Indie graphics programmer streaming procedural WebGPU terrain passes over direct QUIC.',
        avatarUrl: null,
        avatarInitials: 'DA',
        avatarAccent: '#d97706',
        bannerAccent: '#b45309',
        bannerTagline: 'Procedural WebGPU shaders & AV1 keyframe tuning',
        channelRules: [
          'Keep shader critiques constructive.',
        ],
        socialLinks: [],
        upcomingSchedule: [],
      },
      streamId: 'stream-devon-terrain-12',
      title: 'Procedural Alpine Terrain & Custom AV1 Keyframe Tuning in Rust',
      description:
        'Tuning low-latency AV1 encoder quantizers on high-motion procedural terrain geometry.',
      category: '3D & Graphics',
      tags: ['WebGPU', '3D', 'Shaders', 'AV1'],
      status: 'Active',
      viewerCount: 63,
      followerCount: 512,
      startedAtMs: startMs - 105 * 60_000,
      endedAtMs: null,
      lastHeartbeatMs: startMs - 8_000,
      thumbnailUrl: '/src/assets/images/stream_thumb_gamedev_3d_1796250132429.jpg',
      certFingerprintSha256:
        '51:a8:e2:34:0c:9f:77:1b:62:d4:80:2e:5a:c1:93:07:b8:4f:16:e9:2c:73:a0:45:1d:8e:6b:f2:39:c4:01:7a',
      accessPolicy: 'Public',
      capGrantType: 'Unrestricted',
      capSecret: VALID_CAP_SECRET,
      assignedAgents: [],
      isLocalBroadcaster: false,
      featured: false,
      availableQualities: ['video-360p', 'video-180p'],
    },
    {
      agentPubKey: NORA_AGENT_KEY,
      profile: {
        agentPubKey: NORA_AGENT_KEY,
        handle: 'nora_quic',
        displayName: 'Nora Halvorsen',
        bio: 'Protocol security researcher fuzzing QUIC stream quotas and MoQ control tracks.',
        avatarUrl: null,
        avatarInitials: 'NH',
        avatarAccent: '#0f766e',
        bannerAccent: '#115e59',
        bannerTagline: 'IETF MoQ draft-14 hardening & adversarial fuzzing',
        channelRules: [
          'Responsible disclosure only — do not attack live community relays.',
        ],
        socialLinks: [],
        upcomingSchedule: [
          {
            id: 'sched-nora-1',
            title: 'Fuzzing Reverse Keyframe Coalescing Under Packet Loss',
            category: 'Security & QUIC',
            scheduledForIso: '2026-12-09T17:00:00Z',
            accessPolicy: 'Public',
            proposedExtension: true,
          },
        ],
      },
      streamId: 'stream-nora-fuzz-07',
      title: 'IETF MoQ Draft-14 Relay Interop & 10-Byte Control Cap Fuzzing',
      description:
        'Testing adversarial 64 KB control payload rejection and per-session stream quota enforcement.',
      category: 'Security & QUIC',
      tags: ['QUIC', 'Fuzzing', 'Hardening'],
      status: 'Active',
      viewerCount: 37,
      followerCount: 398,
      startedAtMs: startMs - 31 * 60_000,
      endedAtMs: null,
      // Older heartbeat so demonstrating stale heartbeat expiry is immediate and deterministic
      lastHeartbeatMs: startMs - 26_000,
      thumbnailUrl: '/src/assets/images/stream_thumb_rust_moq_1796250131282.jpg',
      certFingerprintSha256:
        'a4:12:8f:60:c3:71:2e:9b:40:55:1c:d8:7a:03:e6:94:2b:f1:68:3d:0a:c7:52:89:1e:4b:70:a3:d6:19:5f:c0',
      accessPolicy: 'Public',
      capGrantType: 'Unrestricted',
      capSecret: VALID_CAP_SECRET,
      assignedAgents: [],
      isLocalBroadcaster: false,
      featured: false,
      availableQualities: ['video-180p'],
    },
  ];

  const initialAliceChat: RemoteChatMessage[] = [
    {
      id: 'sig-1',
      channelAgentKey: ALICE_AGENT_KEY,
      senderAgentKey: BOB_AGENT_KEY,
      senderHandle: 'bob_verifier',
      senderRole: 'Moderator',
      text: 'TLS SHA-256 pin verified on QUIC handshake. Audio prio 0 is locked at +2 ms drift.',
      timestampMs: startMs - 140_000,
      deleted: false,
      signalTransport: 'send_remote_signal',
    },
    {
      id: 'sig-2',
      channelAgentKey: ALICE_AGENT_KEY,
      senderAgentKey: KAITO_AGENT_KEY,
      senderHandle: 'kaito_dsp',
      senderRole: 'Viewer',
      text: 'Zero DHT writes for chat signals is so clean — recv_remote_signal stays totally off-chain.',
      timestampMs: startMs - 85_000,
      deleted: false,
      signalTransport: 'send_remote_signal',
    },
    {
      id: 'sig-3',
      channelAgentKey: ALICE_AGENT_KEY,
      senderAgentKey: MALLORY_AGENT_KEY,
      senderHandle: 'mallory_spoofer',
      senderRole: 'Viewer',
      text: 'Trying to flood the keyframe track with 64 KB payloads right now...',
      timestampMs: startMs - 32_000,
      deleted: false,
      signalTransport: 'send_remote_signal',
    },
  ];

  const initialKaitoChat: RemoteChatMessage[] = [
    {
      id: 'sig-k1',
      channelAgentKey: KAITO_AGENT_KEY,
      senderAgentKey: ALICE_AGENT_KEY,
      senderHandle: 'alice_moq',
      senderRole: 'Viewer',
      text: 'That 20 ms Opus stereo patch sounds crystal clear even at 300 kbps ABR.',
      timestampMs: startMs - 90_000,
      deleted: false,
      signalTransport: 'send_remote_signal',
    },
  ];

  const initialMayaChat: RemoteChatMessage[] = [
    {
      id: 'sig-m1',
      channelAgentKey: MAYA_AGENT_KEY,
      senderAgentKey: BOB_AGENT_KEY,
      senderHandle: 'bob_verifier',
      senderRole: 'Viewer',
      text: 'CapSecret validated via Holochain 0.7 CapClaim — ready for the relay audit.',
      timestampMs: startMs - 60_000,
      deleted: false,
      signalTransport: 'send_remote_signal',
    },
  ];

  return {
    nowMs: startMs,
    localAgentKey: ALICE_AGENT_KEY,
    channels,
    followedChannelKeys: [ALICE_AGENT_KEY, KAITO_AGENT_KEY, MAYA_AGENT_KEY],
    recentlyViewedChannelKeys: [KAITO_AGENT_KEY, DEVON_AGENT_KEY],
    unlockedChannelKeys: [ALICE_AGENT_KEY],
    moderatorsByChannel: {
      [ALICE_AGENT_KEY]: [{ agentPubKey: BOB_AGENT_KEY, handle: 'bob_verifier' }],
      [KAITO_AGENT_KEY]: [],
      [MAYA_AGENT_KEY]: [{ agentPubKey: BOB_AGENT_KEY, handle: 'bob_verifier' }],
      [DEVON_AGENT_KEY]: [],
      [NORA_AGENT_KEY]: [],
    },
    bansByChannel: {
      [ALICE_AGENT_KEY]: [],
      [KAITO_AGENT_KEY]: [],
      [MAYA_AGENT_KEY]: [],
      [DEVON_AGENT_KEY]: [],
      [NORA_AGENT_KEY]: [],
    },
    slowModeSecondsByChannel: {
      [ALICE_AGENT_KEY]: 0,
      [KAITO_AGENT_KEY]: 0,
      [MAYA_AGENT_KEY]: 0,
      [DEVON_AGENT_KEY]: 0,
      [NORA_AGENT_KEY]: 0,
    },
    lastChatSentAtByChannelAgent: {},
    chatByChannel: {
      [ALICE_AGENT_KEY]: initialAliceChat,
      [KAITO_AGENT_KEY]: initialKaitoChat,
      [MAYA_AGENT_KEY]: initialMayaChat,
      [DEVON_AGENT_KEY]: [],
      [NORA_AGENT_KEY]: [],
    },
    droppedSignals: [],
    moderatorActivityLog: [
      {
        id: 1,
        timestampMs: startMs - 120_000,
        channelAgentKey: ALICE_AGENT_KEY,
        actorHandle: 'alice_moq',
        scope: 'durable_policy',
        action: 'assign_moderator',
        targetHandle: 'bob_verifier',
        detail: 'Committed durable ModeratorGrant on Social DNA for @bob_verifier.',
      },
    ],
    chatFilterPrefs: {
      hideDeleted: false,
      blockedKeywords: [],
      showSystemEvents: true,
    },
    auditLog: [
      {
        id: 1,
        timestampMs: startMs - 10_000,
        plane: 'Holochain DHT',
        action: 'create_cap_grant (recv_remote_signal)',
        detail:
          'Simulated workbench chat transport active. Production authenticated live chat will be enforced by backend/Antigravity.',
      },
      {
        id: 2,
        timestampMs: startMs - 4_000,
        plane: 'Holochain DHT',
        action: 'publish_stream_heartbeat',
        detail:
          'Active StreamSession entries refreshed on DHT; stale heartbeats (>30s) expire automatically.',
      },
    ],
    holochainControlOps: 4,
    remoteSignalsDelivered: 5,
    dhtChatWrites: 0,
    nextEventSeq: 10,
  };
}

/**
 * Deterministic Holochain 0.7 integrity validation rule for channel moderation commits.
 * - Only the channel broadcaster can assign/revoke moderators.
 * - Only the broadcaster or an assigned moderator can ban/timeout users or delete chat messages.
 * - Nobody can ban or timeout the channel owner.
 */
export function validateModerationCommit(params: {
  channelOwnerKey: string;
  actorAgentKey: string;
  moderators: { agentPubKey: string; handle: string }[];
  action: ModerationActionKind;
  targetAgentKey?: string;
}): ModerationValidationResult {
  const { channelOwnerKey, actorAgentKey, moderators, action, targetAgentKey } = params;
  const isOwner = actorAgentKey === channelOwnerKey;
  const isModerator = moderators.some((m) => m.agentPubKey === actorAgentKey);

  if (
    (action === 'ban_user' || action === 'timeout_user') &&
    targetAgentKey === channelOwnerKey
  ) {
    return {
      valid: false,
      code: 'InvalidCommit:CannotBanOwner',
      reason: 'Integrity zome rejected moderation commit: channel broadcaster cannot be banned or timed out.',
    };
  }

  if (action === 'assign_moderator' || action === 'revoke_moderator') {
    if (!isOwner) {
      return {
        valid: false,
        code: 'InvalidCommit:ModerationUnauthorized',
        reason:
          'Integrity zome rejected RoleGrant commit: only the channel broadcaster may assign or revoke moderators.',
      };
    }
    return {
      valid: true,
      code: 'Valid',
      reason: 'Broadcaster signature verified for moderator role update.',
    };
  }

  if (!isOwner && !isModerator) {
    return {
      valid: false,
      code: 'InvalidCommit:ModerationUnauthorized',
      reason: `Integrity zome rejected ${action}: ${actorAgentKey.slice(0, 14)}... is neither channel owner nor an assigned moderator.`,
    };
  }

  return {
    valid: true,
    code: 'Valid',
    reason: `Deterministic moderation validation passed for ${isOwner ? 'broadcaster' : 'assigned moderator'}.`,
  };
}

/**
 * Filters directory streams by category, search query, and optional live-only filter.
 */
export function filterDirectoryChannels(
  channels: StreamChannel[],
  options: {
    category: StreamCategory;
    query: string;
    includeOffline?: boolean;
  }
): StreamChannel[] {
  const q = options.query.trim().toLowerCase();
  return channels.filter((ch) => {
    if (!options.includeOffline && ch.status !== 'Active') {
      return false;
    }
    if (options.category !== 'All' && ch.category !== options.category) {
      return false;
    }
    if (!q) return true;
    return (
      ch.title.toLowerCase().includes(q) ||
      ch.profile.displayName.toLowerCase().includes(q) ||
      ch.profile.handle.toLowerCase().includes(q) ||
      ch.category.toLowerCase().includes(q) ||
      ch.tags.some((t) => t.toLowerCase().includes(q))
    );
  });
}

/**
 * Advances presence clock and marks any Active stream whose heartbeat exceeded HEARTBEAT_TTL_MS as Expired.
 */
export function expireStaleStreamHeartbeats(
  state: SocialPlaneState,
  advanceMs: number
): SocialPlaneState {
  const nextNow = state.nowMs + advanceMs;
  const expiredHandles: string[] = [];

  const nextChannels = state.channels.map((ch) => {
    if (ch.status !== 'Active') return ch;
    // Keep local broadcaster alive if they are actively streaming unless explicitly ended
    if (ch.isLocalBroadcaster) {
      return { ...ch, lastHeartbeatMs: nextNow };
    }
    if (nextNow - ch.lastHeartbeatMs > HEARTBEAT_TTL_MS) {
      expiredHandles.push(ch.profile.handle);
      return {
        ...ch,
        status: 'Expired' as const,
        viewerCount: 0,
        endedAtMs: nextNow,
      };
    }
    return ch;
  });

  if (expiredHandles.length === 0) {
    return { ...state, nowMs: nextNow };
  }

  const nextSeq = state.nextEventSeq + 1;
  return {
    ...state,
    nowMs: nextNow,
    channels: nextChannels,
    nextEventSeq: nextSeq,
    auditLog: prependAudit(state.auditLog, {
      id: nextSeq,
      timestampMs: nextNow,
      plane: 'Holochain DHT',
      action: 'heartbeat_expiry_sweep',
      detail: `Expired stale StreamSession heartbeat (>30s TTL) for: ${expiredHandles.join(', ')}.`,
    }),
  };
}

/**
 * Refreshes heartbeats for all non-ended streams (including restoring expired demo peers if requested).
 */
export function refreshDirectoryHeartbeats(state: SocialPlaneState): SocialPlaneState {
  const nextNow = state.nowMs + 1_000;
  const nextSeq = state.nextEventSeq + 1;
  const nextChannels = state.channels.map((ch) => {
    if (ch.status === 'Ended') return ch;
    return {
      ...ch,
      status: 'Active' as const,
      viewerCount: ch.viewerCount > 0 ? ch.viewerCount : 34,
      lastHeartbeatMs: nextNow,
    };
  });

  return {
    ...state,
    nowMs: nextNow,
    channels: nextChannels,
    holochainControlOps: state.holochainControlOps + 1,
    nextEventSeq: nextSeq,
    auditLog: prependAudit(state.auditLog, {
      id: nextSeq,
      timestampMs: nextNow,
      plane: 'Holochain DHT',
      action: 'publish_stream_heartbeat',
      detail: 'Refreshed live peer presence heartbeats on Holochain DHT.',
    }),
  };
}

/**
 * Toggles an AgentToChannel follow link on the Holochain control plane.
 */
export function toggleFollowChannel(
  state: SocialPlaneState,
  channelAgentKey: string
): SocialPlaneState {
  const isFollowing = state.followedChannelKeys.includes(channelAgentKey);
  const nextFollowed = isFollowing
    ? state.followedChannelKeys.filter((k) => k !== channelAgentKey)
    : [...state.followedChannelKeys, channelAgentKey];

  const target = state.channels.find((c) => c.agentPubKey === channelAgentKey);
  const nextChannels = state.channels.map((ch) =>
    ch.agentPubKey === channelAgentKey
      ? {
          ...ch,
          followerCount: Math.max(0, ch.followerCount + (isFollowing ? -1 : 1)),
        }
      : ch
  );

  const nextSeq = state.nextEventSeq + 1;
  return {
    ...state,
    channels: nextChannels,
    followedChannelKeys: nextFollowed,
    holochainControlOps: state.holochainControlOps + 1,
    nextEventSeq: nextSeq,
    auditLog: prependAudit(state.auditLog, {
      id: nextSeq,
      timestampMs: state.nowMs,
      plane: 'Holochain DHT',
      action: isFollowing ? 'delete_link (AgentToChannel)' : 'create_link (AgentToChannel)',
      detail: `${isFollowing ? 'Unfollowed' : 'Followed'} @${
        target?.profile.handle ?? channelAgentKey.slice(0, 10)
      } via durable Holochain link.`,
    }),
  };
}

/**
 * Evaluates a Watch Page CapGrant unlock attempt for an Invite-Only channel.
 */
export function attemptWatchChannelUnlock(
  state: SocialPlaneState,
  channelAgentKey: string,
  presentedCapSecret: string
): { state: SocialPlaneState; outcome: CapabilityCheckOutcome } {
  const channel = state.channels.find((c) => c.agentPubKey === channelAgentKey);
  if (!channel) {
    return {
      state,
      outcome: {
        authorized: false,
        responseCode: 'ZomeCallResponse::Unauthorized',
        grantType: 'Transferable',
        accessPolicy: 'Invite-Only',
        detail: 'Channel not found in Holochain DHT.',
      },
    };
  }

  const outcome = evaluateCapabilityAccess({
    accessPolicy: channel.accessPolicy,
    grantType: channel.capGrantType,
    callerAgent: state.localAgentKey,
    assignedAgents: channel.assignedAgents,
    presentedCapSecret,
    expectedCapSecret: channel.capSecret,
  });

  const nextSeq = state.nextEventSeq + 1;
  const nextUnlocked =
    outcome.authorized && !state.unlockedChannelKeys.includes(channelAgentKey)
      ? [...state.unlockedChannelKeys, channelAgentKey]
      : state.unlockedChannelKeys;

  return {
    outcome,
    state: {
      ...state,
      unlockedChannelKeys: nextUnlocked,
      holochainControlOps: state.holochainControlOps + 1,
      nextEventSeq: nextSeq,
      auditLog: prependAudit(state.auditLog, {
        id: nextSeq,
        timestampMs: state.nowMs,
        plane: 'Holochain DHT',
        action: outcome.authorized
          ? 'call_remote (CapClaim verified)'
          : 'ZomeCallResponse::Unauthorized',
        detail: outcome.detail,
      }),
    },
  };
}

/**
 * Checks whether a sender currently has an active ban or unexpired timeout on a channel.
 */
export function getActiveModerationBlock(
  bans: ChannelModerationRecord[],
  senderAgentKey: string,
  nowMs: number
): ChannelModerationRecord | null {
  for (const rec of bans) {
    if (rec.targetAgentKey !== senderAgentKey) continue;
    if (rec.kind === 'ban') return rec;
    if (rec.kind === 'timeout' && (rec.expiresAtMs === null || rec.expiresAtMs > nowMs)) {
      return rec;
    }
  }
  return null;
}

/**
 * Sends a P2P chat message via simulated Holochain `send_remote_signal` -> `recv_remote_signal`.
 * Ephemeral chat stays strictly off the DHT (`dhtChatWrites` remains 0).
 * Deterministic moderation check drops and flags signals from banned/timed-out peers.
 */
export function sendRemoteChatSignal(
  state: SocialPlaneState,
  params: {
    channelAgentKey: string;
    senderAgentKey: string;
    senderHandle: string;
    text: string;
  }
): { state: SocialPlaneState; delivered: boolean; dropReason?: string } {
  const trimmed = params.text.trim();
  if (!trimmed) {
    return { state, delivered: false, dropReason: 'Empty message ignored.' };
  }

  const nowMs = state.nowMs + 250;
  const channel = state.channels.find((c) => c.agentPubKey === params.channelAgentKey);
  if (!channel) {
    return { state, delivered: false, dropReason: 'Unknown channel.' };
  }

  const bans = state.bansByChannel[params.channelAgentKey] ?? [];
  const activeBlock = getActiveModerationBlock(bans, params.senderAgentKey, nowMs);
  const nextSeq = state.nextEventSeq + 1;

  if (activeBlock) {
    const reasonCode =
      activeBlock.kind === 'ban'
        ? 'ModerationDrop:SenderBanned'
        : 'ModerationDrop:SenderTimedOut';
    const detail =
      activeBlock.kind === 'ban'
        ? `recv_remote_signal dropped message from banned peer @${params.senderHandle} (${activeBlock.reason}).`
        : `recv_remote_signal dropped message from timed-out peer @${params.senderHandle} (${activeBlock.reason}).`;

    const dropped: DroppedChatSignal = {
      id: `drop-${nextSeq}`,
      channelAgentKey: params.channelAgentKey,
      senderAgentKey: params.senderAgentKey,
      senderHandle: params.senderHandle,
      attemptedText: trimmed,
      reasonCode,
      detail,
      timestampMs: nowMs,
    };

    return {
      delivered: false,
      dropReason: detail,
      state: {
        ...state,
        nowMs,
        nextEventSeq: nextSeq,
        droppedSignals: [dropped, ...state.droppedSignals].slice(0, 20),
        auditLog: prependAudit(state.auditLog, {
          id: nextSeq,
          timestampMs: nowMs,
          plane: 'Remote Signal (Off-DHT)',
          action: reasonCode,
          detail,
        }),
      },
    };
  }

  const mods = state.moderatorsByChannel[params.channelAgentKey] ?? [];
  const senderRole: RemoteChatMessage['senderRole'] =
    params.senderAgentKey === channel.agentPubKey
      ? 'Broadcaster'
      : mods.some((m) => m.agentPubKey === params.senderAgentKey)
      ? 'Moderator'
      : 'Viewer';

  // Enforce optional temporary live-session slow mode for non-privileged viewers
  const slowModeSeconds = state.slowModeSecondsByChannel[params.channelAgentKey] ?? 0;
  const senderKey = `${params.channelAgentKey}:${params.senderAgentKey}`;
  const prevSentAt = state.lastChatSentAtByChannelAgent[senderKey];
  if (
    slowModeSeconds > 0 &&
    senderRole === 'Viewer' &&
    prevSentAt !== undefined &&
    nowMs - prevSentAt < slowModeSeconds * 1000
  ) {
    const remainingSec = Math.ceil((slowModeSeconds * 1000 - (nowMs - prevSentAt)) / 1000);
    return {
      state,
      delivered: false,
      dropReason: `Slow mode active (${slowModeSeconds}s). Wait ${remainingSec}s before sending another message.`,
    };
  }

  const msg: RemoteChatMessage = {
    id: `sig-${nextSeq}`,
    channelAgentKey: params.channelAgentKey,
    senderAgentKey: params.senderAgentKey,
    senderHandle: params.senderHandle,
    senderRole,
    text: trimmed,
    timestampMs: nowMs,
    deleted: false,
    signalTransport: 'send_remote_signal',
  };

  const existing = state.chatByChannel[params.channelAgentKey] ?? [];
  return {
    delivered: true,
    state: {
      ...state,
      nowMs,
      nextEventSeq: nextSeq,
      remoteSignalsDelivered: state.remoteSignalsDelivered + 1,
      // Explicitly preserved at 0 — ephemeral chat never writes to the DHT
      dhtChatWrites: state.dhtChatWrites,
      lastChatSentAtByChannelAgent: {
        ...state.lastChatSentAtByChannelAgent,
        [senderKey]: nowMs,
      },
      chatByChannel: {
        ...state.chatByChannel,
        [params.channelAgentKey]: [...existing, msg].slice(-80),
      },
    },
  };
}

/**
 * Applies a moderation action (assign/revoke mod, timeout/ban/unban user, delete message)
 * guarded by deterministic Holochain integrity validation (`validateModerationCommit`).
 */
export function applyModerationAction(
  state: SocialPlaneState,
  params: {
    channelAgentKey: string;
    actorAgentKey: string;
    actorHandle: string;
    action: ModerationActionKind;
    targetAgentKey?: string;
    targetHandle?: string;
    messageId?: string;
    reason?: string;
    timeoutDurationMs?: number;
  }
): { state: SocialPlaneState; validation: ModerationValidationResult } {
  const mods = state.moderatorsByChannel[params.channelAgentKey] ?? [];
  const validation = validateModerationCommit({
    channelOwnerKey: params.channelAgentKey,
    actorAgentKey: params.actorAgentKey,
    moderators: mods,
    action: params.action,
    targetAgentKey: params.targetAgentKey,
  });

  const nowMs = state.nowMs + 100;
  const nextSeq = state.nextEventSeq + 1;

  if (!validation.valid) {
    return {
      validation,
      state: {
        ...state,
        nowMs,
        nextEventSeq: nextSeq,
        auditLog: prependAudit(state.auditLog, {
          id: nextSeq,
          timestampMs: nowMs,
          plane: 'Integrity Zome',
          action: validation.code,
          detail: validation.reason,
        }),
      },
    };
  }

  let nextModsByChannel = state.moderatorsByChannel;
  let nextBansByChannel = state.bansByChannel;
  let nextChatByChannel = state.chatByChannel;
  let auditAction = '';
  let auditDetail = '';

  if (params.action === 'assign_moderator' && params.targetAgentKey && params.targetHandle) {
    const already = mods.some((m) => m.agentPubKey === params.targetAgentKey);
    const updated = already
      ? mods
      : [...mods, { agentPubKey: params.targetAgentKey, handle: params.targetHandle }];
    nextModsByChannel = { ...state.moderatorsByChannel, [params.channelAgentKey]: updated };
    auditAction = 'create_entry (ModeratorGrant)';
    auditDetail = `Assigned @${params.targetHandle} as channel moderator.`;
  } else if (params.action === 'revoke_moderator' && params.targetAgentKey) {
    const updated = mods.filter((m) => m.agentPubKey !== params.targetAgentKey);
    nextModsByChannel = { ...state.moderatorsByChannel, [params.channelAgentKey]: updated };
    auditAction = 'delete_entry (ModeratorGrant)';
    auditDetail = `Revoked moderator role from @${params.targetHandle ?? params.targetAgentKey.slice(0, 10)}.`;
  } else if (
    (params.action === 'ban_user' || params.action === 'timeout_user') &&
    params.targetAgentKey &&
    params.targetHandle
  ) {
    const kind = params.action === 'ban_user' ? 'ban' : 'timeout';
    const existingBans = (state.bansByChannel[params.channelAgentKey] ?? []).filter(
      (b) => b.targetAgentKey !== params.targetAgentKey
    );
    const rec: ChannelModerationRecord = {
      id: `mod-${nextSeq}`,
      channelAgentKey: params.channelAgentKey,
      targetAgentKey: params.targetAgentKey,
      targetHandle: params.targetHandle,
      kind,
      issuedByAgentKey: params.actorAgentKey,
      issuedByHandle: params.actorHandle,
      reason:
        params.reason ??
        (kind === 'ban' ? 'Channel ban issued by moderator' : '5-minute chat timeout'),
      issuedAtMs: nowMs,
      expiresAtMs:
        kind === 'timeout' ? nowMs + (params.timeoutDurationMs ?? 300_000) : null,
    };
    nextBansByChannel = {
      ...state.bansByChannel,
      [params.channelAgentKey]: [rec, ...existingBans],
    };
    auditAction = kind === 'ban' ? 'create_entry (ChannelBan)' : 'create_entry (ChannelTimeout)';
    auditDetail = `${kind === 'ban' ? 'Banned' : 'Timed out'} @${params.targetHandle} — future remote chat signals will be dropped.`;
  } else if (params.action === 'unban_user' && params.targetAgentKey) {
    const existingBans = (state.bansByChannel[params.channelAgentKey] ?? []).filter(
      (b) => b.targetAgentKey !== params.targetAgentKey
    );
    nextBansByChannel = {
      ...state.bansByChannel,
      [params.channelAgentKey]: existingBans,
    };
    auditAction = 'delete_entry (ChannelBan)';
    auditDetail = `Lifted moderation restriction on @${params.targetHandle ?? params.targetAgentKey.slice(0, 10)}.`;
  } else if (params.action === 'delete_message' && params.messageId) {
    const msgs = state.chatByChannel[params.channelAgentKey] ?? [];
    nextChatByChannel = {
      ...state.chatByChannel,
      [params.channelAgentKey]: msgs.map((m) =>
        m.id === params.messageId
          ? { ...m, deleted: true, deletedByHandle: params.actorHandle }
          : m
      ),
    };
    auditAction = 'send_remote_signal (ModDeleteMessage)';
    auditDetail = `@${params.actorHandle} removed chat message ${params.messageId} via signed mod signal.`;
  }

  const modScope: 'durable_policy' | 'temporary_session' =
    params.action === 'delete_message' || params.action === 'timeout_user'
      ? 'temporary_session'
      : 'durable_policy';

  const modEntry: ModeratorActivityEntry = {
    id: nextSeq,
    timestampMs: nowMs,
    channelAgentKey: params.channelAgentKey,
    actorHandle: params.actorHandle,
    scope: modScope,
    action: params.action,
    targetHandle: params.targetHandle,
    detail: auditDetail,
  };

  return {
    validation,
    state: {
      ...state,
      nowMs,
      nextEventSeq: nextSeq,
      holochainControlOps:
        params.action === 'delete_message'
          ? state.holochainControlOps
          : state.holochainControlOps + 1,
      moderatorsByChannel: nextModsByChannel,
      bansByChannel: nextBansByChannel,
      chatByChannel: nextChatByChannel,
      moderatorActivityLog: [modEntry, ...state.moderatorActivityLog].slice(0, 30),
      auditLog: prependAudit(state.auditLog, {
        id: nextSeq,
        timestampMs: nowMs,
        plane:
          params.action === 'delete_message'
            ? 'Remote Signal (Off-DHT)'
            : 'Holochain DHT',
        action: auditAction,
        detail: auditDetail,
      }),
    },
  };
}

/**
 * Updates the local broadcaster's StreamSession metadata (title, category, tags, CapGrant policy).
 */
export function updateBroadcasterStreamConfig(
  state: SocialPlaneState,
  patch: {
    title?: string;
    description?: string;
    category?: Exclude<StreamCategory, 'All'>;
    tags?: string[];
    accessPolicy?: StreamAccessPolicy;
    capGrantType?: CapGrantType;
    capSecret?: string;
  }
): SocialPlaneState {
  const nextSeq = state.nextEventSeq + 1;
  const nextChannels = state.channels.map((ch) => {
    if (!ch.isLocalBroadcaster) return ch;
    const nextPolicy = patch.accessPolicy ?? ch.accessPolicy;
    const nextGrant =
      patch.capGrantType ??
      (nextPolicy === 'Public' ? 'Unrestricted' : ch.capGrantType === 'Unrestricted' ? 'Transferable' : ch.capGrantType);
    return {
      ...ch,
      title: patch.title !== undefined ? patch.title : ch.title,
      description: patch.description !== undefined ? patch.description : ch.description,
      category: patch.category ?? ch.category,
      tags: patch.tags ?? ch.tags,
      accessPolicy: nextPolicy,
      capGrantType: nextGrant,
      capSecret: patch.capSecret ?? ch.capSecret,
    };
  });

  return {
    ...state,
    channels: nextChannels,
    holochainControlOps: state.holochainControlOps + 1,
    nextEventSeq: nextSeq,
    auditLog: prependAudit(state.auditLog, {
      id: nextSeq,
      timestampMs: state.nowMs,
      plane: 'Holochain DHT',
      action: 'update_entry (StreamSession)',
      detail: `Updated local broadcast settings (${patch.accessPolicy ?? 'metadata saved'}).`,
    }),
  };
}

/**
 * Atomically transitions the local broadcaster's StreamSession between Active and Ended.
 */
export function setBroadcasterLiveStatus(
  state: SocialPlaneState,
  goLive: boolean
): SocialPlaneState {
  const nowMs = state.nowMs + 500;
  const nextSeq = state.nextEventSeq + 1;

  const nextChannels = state.channels.map((ch) => {
    if (!ch.isLocalBroadcaster) return ch;
    if (goLive) {
      return {
        ...ch,
        streamId: `stream-alice-phase8-${nextSeq}`,
        status: 'Active' as const,
        viewerCount: Math.max(ch.viewerCount, 128),
        startedAtMs: nowMs,
        endedAtMs: null,
        lastHeartbeatMs: nowMs,
      };
    }
    return {
      ...ch,
      status: 'Ended' as const,
      viewerCount: 0,
      endedAtMs: nowMs,
    };
  });

  return {
    ...state,
    nowMs,
    channels: nextChannels,
    holochainControlOps: state.holochainControlOps + 1,
    nextEventSeq: nextSeq,
    auditLog: prependAudit(state.auditLog, {
      id: nextSeq,
      timestampMs: nowMs,
      plane: 'Holochain DHT',
      action: goLive ? 'create_entry (StreamSession: Active)' : 'update_entry (StreamSession: Active -> Ended)',
      detail: goLive
        ? 'Atomically published Active StreamSession to DHT and started MoqLivePublication.'
        : 'Atomically transitioned StreamSession Active -> Ended on DHT and finished MoqLivePublication.',
    }),
  };
}

/**
 * Updates the local agent's ChannelProfile (display name, handle, bio, avatar).
 */
export function updateLocalChannelProfile(
  state: SocialPlaneState,
  patch: {
    displayName: string;
    handle: string;
    bio: string;
    avatarUrl: string | null;
    bannerTagline?: string;
    channelRules?: string[];
    socialLinks?: ChannelSocialLink[];
  }
): SocialPlaneState {
  const cleanName = patch.displayName.trim();
  const cleanHandle = patch.handle.trim().replace(/^@/, '');
  if (!cleanName || !cleanHandle) return state;

  const initials = cleanName
    .split(/\s+/)
    .map((part) => part[0]?.toUpperCase() ?? '')
    .join('')
    .slice(0, 2);

  const nextSeq = state.nextEventSeq + 1;
  const nextChannels = state.channels.map((ch) => {
    if (!ch.isLocalBroadcaster) return ch;
    return {
      ...ch,
      profile: {
        ...ch.profile,
        displayName: cleanName,
        handle: cleanHandle,
        bio: patch.bio.trim(),
        avatarUrl: patch.avatarUrl,
        bannerTagline:
          patch.bannerTagline !== undefined
            ? patch.bannerTagline.trim()
            : ch.profile.bannerTagline,
        channelRules:
          patch.channelRules !== undefined
            ? patch.channelRules.map((r) => r.trim()).filter(Boolean)
            : ch.profile.channelRules,
        socialLinks:
          patch.socialLinks !== undefined
            ? patch.socialLinks
            : ch.profile.socialLinks,
        avatarInitials: initials || ch.profile.avatarInitials,
      },
    };
  });

  return {
    ...state,
    channels: nextChannels,
    holochainControlOps: state.holochainControlOps + 1,
    nextEventSeq: nextSeq,
    auditLog: prependAudit(state.auditLog, {
      id: nextSeq,
      timestampMs: state.nowMs,
      plane: 'Holochain DHT',
      action: 'update_entry (ChannelProfile)',
      detail: `Updated local agent profile to ${cleanName} (@${cleanHandle}).`,
    }),
  };
}

/**
 * Formats stream uptime cleanly as HH:MM:SS or MM:SS.
 */
export function formatUptime(elapsedMs: number): string {
  const totalSeconds = Math.max(0, Math.floor(elapsedMs / 1000));
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  const seconds = totalSeconds % 60;
  const mm = String(minutes).padStart(2, '0');
  const ss = String(seconds).padStart(2, '0');
  if (hours > 0) {
    return `${hours}:${mm}:${ss}`;
  }
  return `${mm}:${ss}`;
}

/**
 * Round 2 Advanced Directory Filter: supports category, search query, offline toggle,
 * public vs invite-only access policy, and available stream quality.
 */
export function filterDirectoryChannelsAdvanced(
  channels: StreamChannel[],
  options: {
    category: StreamCategory;
    query: string;
    includeOffline?: boolean;
    accessFilter?: 'all' | StreamAccessPolicy;
    qualityFilter?: 'all' | StreamQualityOption;
  }
): StreamChannel[] {
  const base = filterDirectoryChannels(channels, {
    category: options.category,
    query: options.query,
    includeOffline: options.includeOffline,
  });

  return base.filter((ch) => {
    if (
      options.accessFilter &&
      options.accessFilter !== 'all' &&
      ch.accessPolicy !== options.accessFilter
    ) {
      return false;
    }
    if (options.qualityFilter && options.qualityFilter !== 'all') {
      const qualities = ch.availableQualities ?? ['video-720p', 'video-360p', 'video-180p'];
      if (!qualities.includes(options.qualityFilter)) {
        return false;
      }
    }
    return true;
  });
}

/**
 * Browser-local recently viewed channel tracking (keeps unique list up to 6 entries).
 */
export function recordRecentlyViewedChannel(
  state: SocialPlaneState,
  channelAgentKey: string
): SocialPlaneState {
  const next = [
    channelAgentKey,
    ...state.recentlyViewedChannelKeys.filter((k) => k !== channelAgentKey),
  ].slice(0, 6);
  return {
    ...state,
    recentlyViewedChannelKeys: next,
  };
}

/**
 * Validates broadcaster stream metadata inputs explicitly instead of silently substituting bad values.
 */
export function validateStreamFormInput(input: {
  title: string;
  description?: string;
  tagsRaw?: string;
}): FormValidationResult {
  const errors: Record<string, string> = {};
  const title = input.title.trim();
  if (title.length < 4) {
    errors.title = 'Broadcast title must be at least 4 characters.';
  } else if (title.length > 140) {
    errors.title = 'Broadcast title must be 140 characters or fewer.';
  }

  const desc = (input.description ?? '').trim();
  if (desc.length > 500) {
    errors.description = 'Broadcast description must be 500 characters or fewer.';
  }

  const tags = (input.tagsRaw ?? '')
    .split(',')
    .map((t) => t.trim())
    .filter(Boolean);
  if (tags.length > 6) {
    errors.tags = 'Use at most 6 comma-separated tags.';
  }
  if (tags.some((t) => t.length > 24)) {
    errors.tags = 'Each tag must be 24 characters or fewer.';
  }

  return {
    valid: Object.keys(errors).length === 0,
    errors,
  };
}

/**
 * Validates channel profile inputs (display name, handle format, bio, and optional HTTPS social links).
 */
export function validateProfileFormInput(input: {
  displayName: string;
  handle: string;
  bio: string;
  socialLinks?: ChannelSocialLink[];
}): FormValidationResult {
  const errors: Record<string, string> = {};
  const cleanName = input.displayName.trim();
  const cleanHandle = input.handle.trim().replace(/^@/, '');

  if (cleanName.length < 2 || cleanName.length > 50) {
    errors.displayName = 'Display name must be between 2 and 50 characters.';
  }

  if (!/^[a-zA-Z0-9_-]{3,32}$/.test(cleanHandle)) {
    errors.handle =
      'Handle must be 3–32 characters using only letters, numbers, underscores, or hyphens.';
  }

  if (input.bio.trim().length > 320) {
    errors.bio = 'Channel bio must be 320 characters or fewer.';
  }

  if (input.socialLinks) {
    for (const link of input.socialLinks) {
      if (!link.label.trim()) {
        errors.socialLinks = 'Every social link needs a label.';
        break;
      }
      if (!/^https:\/\/[^\s]+$/i.test(link.url.trim())) {
        errors.socialLinks = 'Social link URLs must start with https://';
        break;
      }
    }
  }

  return {
    valid: Object.keys(errors).length === 0,
    errors,
  };
}

/**
 * Configures temporary live-session slow mode (0 = disabled, max 120s).
 * Requires broadcaster or assigned moderator authorization.
 */
export function setChannelSlowMode(
  state: SocialPlaneState,
  params: {
    channelAgentKey: string;
    actorAgentKey: string;
    actorHandle: string;
    seconds: number;
  }
): { state: SocialPlaneState; validation: ModerationValidationResult } {
  const mods = state.moderatorsByChannel[params.channelAgentKey] ?? [];
  const validation = validateModerationCommit({
    channelOwnerKey: params.channelAgentKey,
    actorAgentKey: params.actorAgentKey,
    moderators: mods,
    action: 'timeout_user',
  });

  if (!validation.valid) {
    return { state, validation };
  }

  const clamped = Math.max(0, Math.min(120, Math.round(params.seconds)));
  const nowMs = state.nowMs + 100;
  const nextSeq = state.nextEventSeq + 1;
  const detail =
    clamped === 0
      ? `Disabled live-session slow mode.`
      : `Enabled live-session slow mode (${clamped}s cooldown per viewer).`;

  return {
    validation,
    state: {
      ...state,
      nowMs,
      nextEventSeq: nextSeq,
      slowModeSecondsByChannel: {
        ...state.slowModeSecondsByChannel,
        [params.channelAgentKey]: clamped,
      },
      moderatorActivityLog: [
        {
          id: nextSeq,
          timestampMs: nowMs,
          channelAgentKey: params.channelAgentKey,
          actorHandle: params.actorHandle,
          scope: 'temporary_session' as const,
          action: 'set_slow_mode',
          detail,
        },
        ...state.moderatorActivityLog,
      ].slice(0, 30),
      auditLog: prependAudit(state.auditLog, {
        id: nextSeq,
        timestampMs: nowMs,
        plane: 'Remote Signal (Off-DHT)',
        action: 'session_slow_mode_update',
        detail,
      }),
    },
  };
}

/**
 * Updates durable channel rules (broadcaster-only durable policy).
 */
export function updateChannelRules(
  state: SocialPlaneState,
  params: {
    channelAgentKey: string;
    actorAgentKey: string;
    actorHandle: string;
    rules: string[];
  }
): { state: SocialPlaneState; validation: ModerationValidationResult } {
  const mods = state.moderatorsByChannel[params.channelAgentKey] ?? [];
  const validation = validateModerationCommit({
    channelOwnerKey: params.channelAgentKey,
    actorAgentKey: params.actorAgentKey,
    moderators: mods,
    action: 'assign_moderator', // Owner-only durable policy permission
  });

  if (!validation.valid) {
    return { state, validation };
  }

  const cleanRules = params.rules
    .map((r) => r.trim())
    .filter(Boolean)
    .slice(0, 8);
  const nowMs = state.nowMs + 100;
  const nextSeq = state.nextEventSeq + 1;

  return {
    validation,
    state: {
      ...state,
      nowMs,
      nextEventSeq: nextSeq,
      holochainControlOps: state.holochainControlOps + 1,
      channels: state.channels.map((ch) =>
        ch.agentPubKey === params.channelAgentKey
          ? {
              ...ch,
              profile: {
                ...ch.profile,
                channelRules: cleanRules,
              },
            }
          : ch
      ),
      moderatorActivityLog: [
        {
          id: nextSeq,
          timestampMs: nowMs,
          channelAgentKey: params.channelAgentKey,
          actorHandle: params.actorHandle,
          scope: 'durable_policy' as const,
          action: 'update_channel_rules',
          detail: `Updated durable channel rules (${cleanRules.length} rules).`,
        },
        ...state.moderatorActivityLog,
      ].slice(0, 30),
      auditLog: prependAudit(state.auditLog, {
        id: nextSeq,
        timestampMs: nowMs,
        plane: 'Holochain DHT',
        action: 'update_entry (ChannelRules)',
        detail: `Committed ${cleanRules.length} durable channel rules.`,
      }),
    },
  };
}

/**
 * Updates browser-local viewer chat display filter preferences.
 * Clearly NOT authenticated moderation — only hides messages locally in the viewer's browser.
 */
export function updateLocalChatFilterPrefs(
  state: SocialPlaneState,
  patch: Partial<LocalChatFilterPrefs>
): SocialPlaneState {
  return {
    ...state,
    chatFilterPrefs: {
      ...state.chatFilterPrefs,
      ...patch,
    },
  };
}

/**
 * Pure local display filter for viewer chat messages.
 */
export function filterChatMessagesLocally(
  messages: RemoteChatMessage[],
  prefs: LocalChatFilterPrefs
): { visible: RemoteChatMessage[]; hiddenLocallyCount: number } {
  const lowered = prefs.blockedKeywords
    .map((k) => k.trim().toLowerCase())
    .filter(Boolean);
  let hiddenLocallyCount = 0;
  const visible = messages.filter((msg) => {
    if (prefs.hideDeleted && msg.deleted) {
      hiddenLocallyCount += 1;
      return false;
    }
    if (
      !msg.deleted &&
      lowered.length > 0 &&
      lowered.some((kw) => msg.text.toLowerCase().includes(kw))
    ) {
      hiddenLocallyCount += 1;
      return false;
    }
    return true;
  });
  return { visible, hiddenLocallyCount };
}

/**
 * Generates shareable channel reference strings (Holochain MoQ URI + web path).
 */
export function buildChannelShareReference(agentPubKey: string): {
  uri: string;
  profilePath: string;
  watchPath: string;
} {
  return {
    uri: `holochain-moq://channel/${agentPubKey}`,
    profilePath: `/profile/${encodeURIComponent(agentPubKey)}`,
    watchPath: `/channel/${encodeURIComponent(agentPubKey)}`,
  };
}
