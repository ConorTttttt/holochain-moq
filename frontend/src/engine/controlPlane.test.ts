import test from 'node:test';
import assert from 'node:assert/strict';
import {
  ALICE_AGENT_KEY,
  ALICE_CERT_SHA256,
  BOB_AGENT_KEY,
  INVALID_CAP_SECRET,
  MALLORY_AGENT_KEY,
  SPOOFED_CERT_SHA256,
  VALID_CAP_SECRET,
  evaluateCapabilityAccess,
  runControlPlaneScenario,
  validatePeerEndpointWrite,
  verifyPinnedTransportIdentity,
} from './controlPlane';

test('Integrity zome validation accepts matching author and rejects forged ownership', () => {
  const valid = validatePeerEndpointWrite(
    ALICE_AGENT_KEY,
    {
      agentPubKey: ALICE_AGENT_KEY,
      quicAddr: '127.0.0.1:4443',
      topology: 'direct_quic',
      certFingerprintSha256: ALICE_CERT_SHA256,
      publishedAtMs: 1000,
    },
    'HolochainPeerDirectory'
  );
  assert.equal(valid.valid, true);

  const forged = validatePeerEndpointWrite(
    MALLORY_AGENT_KEY,
    {
      agentPubKey: ALICE_AGENT_KEY,
      quicAddr: '127.0.0.1:5555',
      topology: 'direct_quic',
      certFingerprintSha256: SPOOFED_CERT_SHA256,
      publishedAtMs: 1000,
    },
    'HolochainPeerDirectory'
  );
  assert.equal(forged.valid, false);
  assert.equal(forged.code, 'InvalidCommit:AuthorMismatch');
});

test('TLS verifier accepts pinned SHA-256 fingerprint and rejects mismatch', () => {
  const ok = verifyPinnedTransportIdentity(ALICE_CERT_SHA256, ALICE_CERT_SHA256.toUpperCase());
  assert.equal(ok.accepted, true);
  assert.equal(ok.isTransportIdentityMismatch, false);

  const bad = verifyPinnedTransportIdentity(ALICE_CERT_SHA256, SPOOFED_CERT_SHA256);
  assert.equal(bad.accepted, false);
  assert.equal(bad.isTransportIdentityMismatch, true);
});

test('Holochain 0.7 CapGrant authorization enforces Assigned and Transferable policies', () => {
  // Assigned grant allows Bob, rejects Mallory
  const assignedOk = evaluateCapabilityAccess({
    accessPolicy: 'Invite-Only',
    grantType: 'Assigned',
    callerAgent: BOB_AGENT_KEY,
    assignedAgents: [BOB_AGENT_KEY],
  });
  assert.equal(assignedOk.authorized, true);

  const assignedDenied = evaluateCapabilityAccess({
    accessPolicy: 'Invite-Only',
    grantType: 'Assigned',
    callerAgent: MALLORY_AGENT_KEY,
    assignedAgents: [BOB_AGENT_KEY],
  });
  assert.equal(assignedDenied.authorized, false);
  assert.equal(assignedDenied.responseCode, 'ZomeCallResponse::Unauthorized');

  // Transferable grant enforces matching CapSecret
  const secretOk = evaluateCapabilityAccess({
    accessPolicy: 'Invite-Only',
    grantType: 'Transferable',
    callerAgent: MALLORY_AGENT_KEY,
    assignedAgents: [],
    presentedCapSecret: VALID_CAP_SECRET,
  });
  assert.equal(secretOk.authorized, true);

  const secretBad = evaluateCapabilityAccess({
    accessPolicy: 'Invite-Only',
    grantType: 'Transferable',
    callerAgent: BOB_AGENT_KEY,
    assignedAgents: [],
    presentedCapSecret: INVALID_CAP_SECRET,
  });
  assert.equal(secretBad.authorized, false);
  assert.equal(secretBad.responseCode, 'ZomeCallResponse::Unauthorized');
});

test('Control plane scenarios cover Phase 2.5, Phase 3, and Phase 7+ CapGrant & Relay flows', () => {
  const honest = runControlPlaneScenario('honest_discovery', 'HolochainPeerDirectory', {
    topology: 'moq_relay',
  });
  assert.equal(honest.overallOutcome, 'MoQ Stream Established');
  assert.ok(honest.moqBytesDelivered > 0);

  const wrongTls = runControlPlaneScenario('wrong_transport_identity', 'HolochainPeerDirectory');
  assert.equal(wrongTls.overallOutcome, 'TLS Handshake Rejected');
  assert.equal(wrongTls.moqBytesDelivered, 0);

  const forged = runControlPlaneScenario('forged_ownership', 'HolochainPeerDirectory');
  assert.equal(forged.overallOutcome, 'Zome Validation Rejected');

  const unauth = runControlPlaneScenario('cap_unauthorized', 'HolochainPeerDirectory', {
    accessPolicy: 'Invite-Only',
    capGrantType: 'Assigned',
  });
  assert.equal(unauth.overallOutcome, 'ZomeCallResponse::Unauthorized');
  assert.equal(unauth.moqBytesDelivered, 0);

  const auth = runControlPlaneScenario('cap_authorized', 'HolochainPeerDirectory', {
    accessPolicy: 'Invite-Only',
    capGrantType: 'Transferable',
    presentedCapSecret: VALID_CAP_SECRET,
  });
  assert.equal(auth.overallOutcome, 'MoQ Stream Established');
  assert.ok(auth.moqBytesDelivered > 0);
});
