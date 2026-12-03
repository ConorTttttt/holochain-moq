/**
 * Pure TypeScript Holochain 0.7 Control Plane + Capability Grants + TLS Certificate Pinning Verifier
 * modeled directly on Phases 2, 2.5, 3, and 7+ (CapGrant permissions & Relay/NAT endpoint advertisement).
 */

import { NetworkTopology } from './simulation';

export type DirectoryBackend = 'HolochainPeerDirectory' | 'InMemoryPeerDirectory';
export type StreamAccessPolicy = 'Public' | 'Invite-Only';
export type CapGrantType = 'Unrestricted' | 'Transferable' | 'Assigned';

export interface PeerEndpoint {
  agentPubKey: string;
  quicAddr: string;
  relayUrl?: string;
  topology: NetworkTopology;
  certFingerprintSha256: string;
  publishedAtMs: number;
}

export interface StreamAdvertisement {
  streamId: string;
  publisherAgent: string;
  namespace: string;
  track: string;
  accessPolicy: StreamAccessPolicy;
  capGrantType: CapGrantType;
  status: 'Active';
}

export interface ValidationOutcome {
  valid: boolean;
  code: 'Valid' | 'InvalidCommit:AuthorMismatch' | 'EndpointOwnershipConflict';
  reason: string;
}

export interface CapabilityCheckOutcome {
  authorized: boolean;
  responseCode: 'Authorized' | 'ZomeCallResponse::Unauthorized';
  grantType: CapGrantType;
  accessPolicy: StreamAccessPolicy;
  detail: string;
}

export interface TlsHandshakeOutcome {
  accepted: boolean;
  isTransportIdentityMismatch: boolean;
  expectedFingerprint: string;
  presentedFingerprint: string;
  detail: string;
}

export interface ControlPlaneStep {
  stepNumber: number;
  plane:
    | 'Holochain Control Plane'
    | 'Holochain CapGrant Guard'
    | 'TLS / QUIC Verifier'
    | 'MoQ Data Plane';
  title: string;
  zomeOrModule: string;
  status: 'passed' | 'rejected' | 'skipped';
  detail: string;
}

export type ScenarioId =
  | 'honest_discovery'
  | 'wrong_transport_identity'
  | 'forged_ownership'
  | 'address_squatting'
  | 'cap_authorized'
  | 'cap_unauthorized';

export interface ScenarioOptions {
  topology?: NetworkTopology;
  accessPolicy?: StreamAccessPolicy;
  capGrantType?: CapGrantType;
  presentedCapSecret?: string;
  customPresentedCert?: string;
}

export interface ScenarioResult {
  scenarioId: ScenarioId;
  backend: DirectoryBackend;
  topology: NetworkTopology;
  overallOutcome:
    | 'MoQ Stream Established'
    | 'TLS Handshake Rejected'
    | 'Zome Validation Rejected'
    | 'ZomeCallResponse::Unauthorized';
  holochainCalls: number;
  moqBytesDelivered: number;
  deliveredPayloads: string[];
  steps: ControlPlaneStep[];
  tlsOutcome: TlsHandshakeOutcome | null;
  validationOutcome: ValidationOutcome;
  capabilityOutcome: CapabilityCheckOutcome | null;
}

export const ALICE_AGENT_KEY = 'uhCAk7d9f2b1e4a8c091a5d2f6e8b3c1d4a7f902e1b6c3a8d';
export const BOB_AGENT_KEY = 'uhCAk3b1c8e4d7a2f905c6b1a8e3d9f0c2a5b7e4d1f8a3c9';
export const MALLORY_AGENT_KEY = 'uhCAk9e0a4c7b2d5f183a6e9c0b4d2f7a1c8e5b3d0f9a2e4';

export const ALICE_CERT_SHA256 =
  '7a:4f:91:c2:e8:0b:5d:3a:6f:12:8c:4e:9b:d1:04:77:2a:f0:5e:88:1c:39:b6:4d:7e:a2:09:f5:61:c8:3b:14';
export const SPOOFED_CERT_SHA256 =
  'ff:01:22:9a:4c:7d:18:b3:0e:55:c4:91:7a:2f:83:6d:e1:40:9c:b8:32:77:5a:d9:10:e4:6b:f3:82:19:4a:cc';

export const VALID_CAP_SECRET = 'cap_sec_8f91e2a4b7c03d55e1a9f4b2c8d0671e';
export const INVALID_CAP_SECRET = 'cap_sec_00000000000000000000000000000000';

/**
 * Integrity-zome validation for `PeerEndpoint` (Phase 3 DNA, hdi = 0.8.0).
 */
export function validatePeerEndpointWrite(
  actionAuthor: string,
  endpoint: PeerEndpoint,
  backend: DirectoryBackend,
  existingAddrOwner?: string
): ValidationOutcome {
  if (actionAuthor !== endpoint.agentPubKey) {
    return {
      valid: false,
      code: 'InvalidCommit:AuthorMismatch',
      reason: `Integrity zome rejected commit: action author (${actionAuthor.slice(0, 14)}...) does not match claimed agent (${endpoint.agentPubKey.slice(0, 14)}...).`,
    };
  }

  if (existingAddrOwner && existingAddrOwner !== actionAuthor) {
    if (backend === 'InMemoryPeerDirectory') {
      return {
        valid: false,
        code: 'EndpointOwnershipConflict',
        reason: `InMemoryPeerDirectory rejected address squatting: ${endpoint.quicAddr} is already registered to ${existingAddrOwner.slice(0, 14)}...`,
      };
    }
    return {
      valid: true,
      code: 'Valid',
      reason:
        'Holochain DNA accepted append-only entry (Phase 3 limitation: address squatting is only enforced by InMemoryPeerDirectory; TLS pinning still protects subscribers).',
    };
  }

  return {
    valid: true,
    code: 'Valid',
    reason:
      'Author signature matches claimed AgentPubKey; entry committed to source chain and gossiped to DHT.',
  };
}

/**
 * Evaluates Holochain 0.7 Capability Grant authorization on a remote zome call
 * (`request_stream_access` / `discover_gated_stream`).
 */
export function evaluateCapabilityAccess(params: {
  accessPolicy: StreamAccessPolicy;
  grantType: CapGrantType;
  callerAgent: string;
  assignedAgents: string[];
  presentedCapSecret?: string;
  expectedCapSecret?: string;
}): CapabilityCheckOutcome {
  const {
    accessPolicy,
    grantType,
    callerAgent,
    assignedAgents,
    presentedCapSecret = '',
    expectedCapSecret = VALID_CAP_SECRET,
  } = params;

  if (accessPolicy === 'Public' || grantType === 'Unrestricted') {
    return {
      authorized: true,
      responseCode: 'Authorized',
      grantType: accessPolicy === 'Public' ? 'Unrestricted' : grantType,
      accessPolicy,
      detail:
        'Stream is Public with an Unrestricted CapGrant; any DHT peer can invoke discover_streams without a secret.',
    };
  }

  if (grantType === 'Assigned') {
    const isAssigned = assignedAgents.includes(callerAgent);
    const secretOk =
      !presentedCapSecret || presentedCapSecret.trim() === expectedCapSecret;
    if (isAssigned && secretOk) {
      return {
        authorized: true,
        responseCode: 'Authorized',
        grantType,
        accessPolicy,
        detail: `Conductor verified Assigned CapGrant for ${callerAgent.slice(0, 14)}... on Invite-Only stream; released endpoint & TLS pin.`,
      };
    }
    return {
      authorized: false,
      responseCode: 'ZomeCallResponse::Unauthorized',
      grantType,
      accessPolicy,
      detail: `Conductor rejected remote call with ZomeCallResponse::Unauthorized: ${callerAgent.slice(0, 14)}... is not listed in Alice’s Assigned CapGrant.`,
    };
  }

  // Transferable CapGrant requires matching CapSecret
  if (presentedCapSecret.trim() === expectedCapSecret) {
    return {
      authorized: true,
      responseCode: 'Authorized',
      grantType,
      accessPolicy,
      detail: `Conductor verified Transferable CapSecret presented by ${callerAgent.slice(0, 14)}...; released gated endpoint & TLS pin.`,
    };
  }

  return {
    authorized: false,
    responseCode: 'ZomeCallResponse::Unauthorized',
    grantType,
    accessPolicy,
    detail: `Conductor rejected remote call with ZomeCallResponse::Unauthorized: presented CapSecret does not match Alice’s Transferable CapGrant.`,
  };
}

/**
 * Custom rustls certificate verifier (Phase 2: crates/realtime/src/identity.rs).
 */
export function verifyPinnedTransportIdentity(
  expectedFingerprint: string,
  presentedFingerprint: string
): TlsHandshakeOutcome {
  const normExpected = expectedFingerprint.trim().toLowerCase();
  const normPresented = presentedFingerprint.trim().toLowerCase();

  if (normExpected === normPresented) {
    return {
      accepted: true,
      isTransportIdentityMismatch: false,
      expectedFingerprint: normExpected,
      presentedFingerprint: normPresented,
      detail:
        'rustls custom verifier matched presented DER certificate SHA-256 against Holochain-discovered fingerprint.',
    };
  }

  return {
    accepted: false,
    isTransportIdentityMismatch: true,
    expectedFingerprint: normExpected,
    presentedFingerprint: normPresented,
    detail:
      'TLS handshake aborted (NodeError::is_transport_identity_mismatch = true): presented QUIC certificate SHA-256 does not match pinned transport identity.',
  };
}

function endpointDescription(topology: NetworkTopology): string {
  if (topology === 'moq_relay') {
    return 'relay://moq-relay-ietf.local:4443 (opaque relay hop + E2E media keys)';
  }
  if (topology === 'nat_traversal') {
    return '203.0.113.42:51820 (NAT Direct Punch via ICE/STUN candidates)';
  }
  return '127.0.0.1:4443 (Direct QUIC)';
}

/**
 * Runs one of the 6 end-to-end Phase 2 / 2.5 / 3 / 7+ control-plane scenarios.
 */
export function runControlPlaneScenario(
  scenarioId: ScenarioId,
  backend: DirectoryBackend,
  optionsOrCert?: string | ScenarioOptions
): ScenarioResult {
  const opts: ScenarioOptions =
    typeof optionsOrCert === 'string'
      ? { customPresentedCert: optionsOrCert }
      : optionsOrCert ?? {};

  const topology: NetworkTopology = opts.topology ?? 'direct_quic';
  const accessPolicy: StreamAccessPolicy =
    opts.accessPolicy ??
    (scenarioId === 'cap_authorized' || scenarioId === 'cap_unauthorized'
      ? 'Invite-Only'
      : 'Public');
  const capGrantType: CapGrantType =
    opts.capGrantType ??
    (accessPolicy === 'Invite-Only' ? 'Assigned' : 'Unrestricted');

  const aliceEndpoint: PeerEndpoint = {
    agentPubKey: ALICE_AGENT_KEY,
    quicAddr:
      topology === 'nat_traversal' ? '203.0.113.42:51820' : '127.0.0.1:4443',
    relayUrl:
      topology === 'moq_relay' ? 'https://moq-relay-ietf.local:4443' : undefined,
    topology,
    certFingerprintSha256: ALICE_CERT_SHA256,
    publishedAtMs: 1764711600000,
  };

  if (scenarioId === 'forged_ownership') {
    const forgedEndpoint: PeerEndpoint = {
      ...aliceEndpoint,
      quicAddr: '127.0.0.1:5555',
      certFingerprintSha256: SPOOFED_CERT_SHA256,
    };
    const validation = validatePeerEndpointWrite(
      MALLORY_AGENT_KEY,
      forgedEndpoint,
      backend
    );
    return {
      scenarioId,
      backend,
      topology,
      overallOutcome: 'Zome Validation Rejected',
      holochainCalls: 1,
      moqBytesDelivered: 0,
      deliveredPayloads: [],
      validationOutcome: validation,
      tlsOutcome: null,
      capabilityOutcome: null,
      steps: [
        {
          stepNumber: 1,
          plane: 'Holochain Control Plane',
          title: 'Mallory calls publish_endpoint claiming Alice’s AgentPubKey',
          zomeOrModule:
            backend === 'HolochainPeerDirectory'
              ? 'dna/zomes/integrity (validate_create_entry)'
              : 'crates/node (InMemoryPeerDirectory)',
          status: 'rejected',
          detail: validation.reason,
        },
        {
          stepNumber: 2,
          plane: 'TLS / QUIC Verifier',
          title: 'QUIC dial skipped',
          zomeOrModule: 'crates/realtime/src/identity.rs',
          status: 'skipped',
          detail:
            'Forged endpoint never entered the DHT; Bob never discovers or connects to Mallory.',
        },
        {
          stepNumber: 3,
          plane: 'MoQ Data Plane',
          title: 'Zero MoQ payloads exchanged',
          zomeOrModule: 'crates/realtime/src/subscribe.rs',
          status: 'skipped',
          detail:
            'Control plane prevented unauthorized peer advertisement before transport setup.',
        },
      ],
    };
  }

  if (scenarioId === 'address_squatting') {
    const malloryClaim: PeerEndpoint = {
      agentPubKey: MALLORY_AGENT_KEY,
      quicAddr: aliceEndpoint.quicAddr,
      topology,
      certFingerprintSha256: SPOOFED_CERT_SHA256,
      publishedAtMs: 1764711605000,
    };
    const validation = validatePeerEndpointWrite(
      MALLORY_AGENT_KEY,
      malloryClaim,
      backend,
      ALICE_AGENT_KEY
    );

    if (!validation.valid) {
      return {
        scenarioId,
        backend,
        topology,
        overallOutcome: 'Zome Validation Rejected',
        holochainCalls: 2,
        moqBytesDelivered: 0,
        deliveredPayloads: [],
        validationOutcome: validation,
        tlsOutcome: null,
        capabilityOutcome: null,
        steps: [
          {
            stepNumber: 1,
            plane: 'Holochain Control Plane',
            title: `Alice registers ${aliceEndpoint.quicAddr}`,
            zomeOrModule: 'crates/node (InMemoryPeerDirectory)',
            status: 'passed',
            detail: `Alice owns endpoint ${aliceEndpoint.quicAddr} in the host-side directory.`,
          },
          {
            stepNumber: 2,
            plane: 'Holochain Control Plane',
            title: 'Mallory attempts to register the same QUIC address',
            zomeOrModule: 'crates/node (EndpointOwnershipConflict)',
            status: 'rejected',
            detail: validation.reason,
          },
          {
            stepNumber: 3,
            plane: 'MoQ Data Plane',
            title: 'Alice’s endpoint binding remains intact',
            zomeOrModule: 'crates/realtime',
            status: 'skipped',
            detail: 'Address conflict stopped at directory layer.',
          },
        ],
      };
    }

    const tlsOutcome = verifyPinnedTransportIdentity(
      ALICE_CERT_SHA256,
      SPOOFED_CERT_SHA256
    );
    return {
      scenarioId,
      backend,
      topology,
      overallOutcome: 'TLS Handshake Rejected',
      holochainCalls: 3,
      moqBytesDelivered: 0,
      deliveredPayloads: [],
      validationOutcome: validation,
      tlsOutcome,
      capabilityOutcome: null,
      steps: [
        {
          stepNumber: 1,
          plane: 'Holochain Control Plane',
          title: 'Mallory commits own AgentPubKey with Alice’s socket address',
          zomeOrModule: 'dna/zomes/integrity (append-only DNA)',
          status: 'passed',
          detail: validation.reason,
        },
        {
          stepNumber: 2,
          plane: 'TLS / QUIC Verifier',
          title: 'Bob dials Alice’s stream using Alice’s pinned SHA-256 fingerprint',
          zomeOrModule: 'crates/realtime/src/identity.rs',
          status: 'rejected',
          detail: tlsOutcome.detail,
        },
        {
          stepNumber: 3,
          plane: 'MoQ Data Plane',
          title: 'Zero MoQ payloads accepted from imposter',
          zomeOrModule: 'crates/realtime/src/subscribe.rs',
          status: 'skipped',
          detail:
            'Transport identity pinning prevents spoofing even without global address locking.',
        },
      ],
    };
  }

  // Phase 7+ Capability Grant Scenarios
  if (scenarioId === 'cap_unauthorized' || scenarioId === 'cap_authorized') {
    const validation = validatePeerEndpointWrite(
      ALICE_AGENT_KEY,
      aliceEndpoint,
      backend
    );
    const effectivePolicy: StreamAccessPolicy =
      opts.accessPolicy ?? 'Invite-Only';
    const effectiveGrant: CapGrantType =
      opts.capGrantType ??
      (effectivePolicy === 'Public' ? 'Unrestricted' : 'Assigned');

    const caller =
      scenarioId === 'cap_unauthorized' ? MALLORY_AGENT_KEY : BOB_AGENT_KEY;
    const secret =
      opts.presentedCapSecret !== undefined
        ? opts.presentedCapSecret
        : scenarioId === 'cap_authorized'
        ? VALID_CAP_SECRET
        : INVALID_CAP_SECRET;

    const capCheck = evaluateCapabilityAccess({
      accessPolicy: effectivePolicy,
      grantType: effectiveGrant,
      callerAgent: caller,
      assignedAgents: [BOB_AGENT_KEY],
      presentedCapSecret: secret,
      expectedCapSecret: VALID_CAP_SECRET,
    });

    if (!capCheck.authorized) {
      return {
        scenarioId,
        backend,
        topology,
        overallOutcome: 'ZomeCallResponse::Unauthorized',
        holochainCalls: 2,
        moqBytesDelivered: 0,
        deliveredPayloads: [],
        validationOutcome: validation,
        tlsOutcome: null,
        capabilityOutcome: capCheck,
        steps: [
          {
            stepNumber: 1,
            plane: 'Holochain Control Plane',
            title: `Alice creates ${effectivePolicy} stream protected by ${effectiveGrant} CapGrant`,
            zomeOrModule: 'dna/zomes/coordinator (create_cap_grant)',
            status: 'passed',
            detail: `Stream gated by ${effectiveGrant} capability grant on Alice’s conductor; endpoint withheld from public DHT listings.`,
          },
          {
            stepNumber: 2,
            plane: 'Holochain CapGrant Guard',
            title: `${
              caller === MALLORY_AGENT_KEY ? 'Mallory' : 'Bob'
            } calls request_stream_access without valid capability`,
            zomeOrModule: 'holochain 0.7 conductor (CapGrant verification)',
            status: 'rejected',
            detail: capCheck.detail,
          },
          {
            stepNumber: 3,
            plane: 'MoQ Data Plane',
            title: 'QUIC dial never attempted; 0 media bytes delivered',
            zomeOrModule: 'crates/realtime',
            status: 'skipped',
            detail:
              'Unauthorized caller never receives the stream endpoint, TLS pin, or E2E media key.',
          },
        ],
      };
    }

    const tlsOutcome = verifyPinnedTransportIdentity(
      aliceEndpoint.certFingerprintSha256,
      ALICE_CERT_SHA256
    );
    const payloads = [
      'audio/opus seq=0 (20ms, prio=0)',
      'video/av1 seq=0 (keyframe, prio=128)',
      'audio/opus seq=1 (20ms, prio=0)',
    ];
    const totalBytes = payloads.reduce((acc, p) => acc + p.length + 26, 0);

    return {
      scenarioId,
      backend,
      topology,
      overallOutcome: 'MoQ Stream Established',
      holochainCalls: 2,
      moqBytesDelivered: totalBytes,
      deliveredPayloads: payloads,
      validationOutcome: validation,
      tlsOutcome,
      capabilityOutcome: capCheck,
      steps: [
        {
          stepNumber: 1,
          plane: 'Holochain CapGrant Guard',
          title: `Bob presents valid ${effectiveGrant} CapClaim to Alice’s conductor`,
          zomeOrModule: 'dna/zomes/coordinator (create_cap_claim / call_remote)',
          status: 'passed',
          detail: capCheck.detail,
        },
        {
          stepNumber: 2,
          plane: 'TLS / QUIC Verifier',
          title: `Bob connects via ${endpointDescription(topology)} & pins SHA-256`,
          zomeOrModule: 'crates/realtime/src/identity.rs (quinn 0.11.12)',
          status: 'passed',
          detail: tlsOutcome.detail,
        },
        {
          stepNumber: 3,
          plane: 'MoQ Data Plane',
          title: 'Authorized MoQ session streams Opus audio + AV1 video',
          zomeOrModule:
            topology === 'moq_relay'
              ? 'crates/relay (opaque MediaObject fan-out)'
              : 'crates/realtime (moq-transport 0.16.2)',
          status: 'passed',
          detail: `Delivered ${payloads.length} objects (${totalBytes} wire bytes) with 0 Holochain calls on the media path.`,
        },
      ],
    };
  }

  // Honest discovery OR wrong transport identity
  const validation = validatePeerEndpointWrite(
    ALICE_AGENT_KEY,
    aliceEndpoint,
    backend
  );
  const presented =
    scenarioId === 'wrong_transport_identity'
      ? opts.customPresentedCert && opts.customPresentedCert.trim().length > 0
        ? opts.customPresentedCert
        : SPOOFED_CERT_SHA256
      : ALICE_CERT_SHA256;

  const tlsOutcome = verifyPinnedTransportIdentity(
    aliceEndpoint.certFingerprintSha256,
    presented
  );

  if (!tlsOutcome.accepted) {
    return {
      scenarioId,
      backend,
      topology,
      overallOutcome: 'TLS Handshake Rejected',
      holochainCalls: 2,
      moqBytesDelivered: 0,
      deliveredPayloads: [],
      validationOutcome: validation,
      tlsOutcome,
      capabilityOutcome: null,
      steps: [
        {
          stepNumber: 1,
          plane: 'Holochain Control Plane',
          title: 'Alice publishes PeerEndpoint & Stream; Bob discovers via conductor',
          zomeOrModule:
            backend === 'HolochainPeerDirectory'
              ? 'crates/hdk-bridge (discover_endpoints, discover_streams)'
              : 'crates/node (InMemoryPeerDirectory)',
          status: 'passed',
          detail: `Discovered ${endpointDescription(topology)} with pinned SHA-256 ${ALICE_CERT_SHA256.slice(0, 23)}...`,
        },
        {
          stepNumber: 2,
          plane: 'TLS / QUIC Verifier',
          title: 'Bob opens QUIC connection & pins discovered fingerprint',
          zomeOrModule: 'crates/realtime/src/identity.rs (rustls custom verifier)',
          status: 'rejected',
          detail: tlsOutcome.detail,
        },
        {
          stepNumber: 3,
          plane: 'MoQ Data Plane',
          title: 'MoQ session never opens; 0 bytes delivered',
          zomeOrModule: 'crates/realtime/src/subscribe.rs',
          status: 'skipped',
          detail:
            'Subscriber aborts connection before MoQT setup frames can be sent.',
        },
      ],
    };
  }

  const payloads = [
    'hello',
    'world',
    'audio/opus frame=0 ts=0ms (prio=0)',
    'video/av1 frame=0 ts=0ms (prio=128)',
  ];
  const totalBytes = payloads.reduce((acc, p) => acc + p.length + 26, 0);

  return {
    scenarioId,
    backend,
    topology,
    overallOutcome: 'MoQ Stream Established',
    holochainCalls: 2,
    moqBytesDelivered: totalBytes,
    deliveredPayloads: payloads,
    validationOutcome: validation,
    tlsOutcome,
    capabilityOutcome: null,
    steps: [
      {
        stepNumber: 1,
        plane: 'Holochain Control Plane',
        title: `Alice publishes ${endpointDescription(topology)}; gossiped to Bob’s conductor`,
        zomeOrModule:
          backend === 'HolochainPeerDirectory'
            ? 'dna/ + crates/hdk-bridge (holochain_client 0.9.0)'
            : 'crates/node (InMemoryPeerDirectory)',
        status: 'passed',
        detail: `${validation.reason} Total control-plane calls: 2 (setup only).`,
      },
      {
        stepNumber: 2,
        plane: 'TLS / QUIC Verifier',
        title: 'Bob pins SHA-256 fingerprint during QUIC/TLS 1.3 handshake',
        zomeOrModule: 'crates/realtime/src/identity.rs (quinn 0.11.12)',
        status: 'passed',
        detail: tlsOutcome.detail,
      },
      {
        stepNumber: 3,
        plane: 'MoQ Data Plane',
        title:
          topology === 'moq_relay'
            ? 'MoQ Relay routes opaque MediaObjects (0 inspected bytes)'
            : 'Direct MoQ Transport (IETF draft-14) session delivers ephemeral payloads',
        zomeOrModule:
          topology === 'moq_relay'
            ? 'crates/relay (moq-relay-ietf)'
            : 'crates/realtime (moq-transport 0.16.2)',
        status: 'passed',
        detail: `Delivered ${payloads.length} objects (${totalBytes} wire bytes) with 0 Holochain calls on the data path.`,
      },
    ],
  };
}
