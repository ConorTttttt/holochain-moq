import test from 'node:test';
import assert from 'node:assert/strict';
import {
  ALICE_AGENT_KEY,
  BOB_AGENT_KEY,
  INVALID_CAP_SECRET,
  MALLORY_AGENT_KEY,
  VALID_CAP_SECRET,
} from './controlPlane';
import {
  HEARTBEAT_TTL_MS,
  MAYA_AGENT_KEY,
  NORA_AGENT_KEY,
  applyModerationAction,
  attemptWatchChannelUnlock,
  createInitialSocialPlaneState,
  expireStaleStreamHeartbeats,
  filterDirectoryChannels,
  sendRemoteChatSignal,
  setBroadcasterLiveStatus,
  toggleFollowChannel,
  updateBroadcasterStreamConfig,
  updateLocalChannelProfile,
  validateModerationCommit,
} from './socialPlane';

test('Stream lifecycle Active -> Ended and stale heartbeat expiry work deterministically', () => {
  let state = createInitialSocialPlaneState();
  const aliceBefore = state.channels.find((c) => c.agentPubKey === ALICE_AGENT_KEY)!;
  assert.equal(aliceBefore.status, 'Active');

  // End local broadcast atomically
  state = setBroadcasterLiveStatus(state, false);
  const aliceEnded = state.channels.find((c) => c.agentPubKey === ALICE_AGENT_KEY)!;
  assert.equal(aliceEnded.status, 'Ended');
  assert.equal(aliceEnded.viewerCount, 0);

  // Go live again
  state = setBroadcasterLiveStatus(state, true);
  const aliceLive = state.channels.find((c) => c.agentPubKey === ALICE_AGENT_KEY)!;
  assert.equal(aliceLive.status, 'Active');
  assert.ok(aliceLive.viewerCount > 0);

  // Stale heartbeat expires Nora (> 30s TTL) while keeping fresh channels active
  state = expireStaleStreamHeartbeats(state, 10_000);
  const nora = state.channels.find((c) => c.agentPubKey === NORA_AGENT_KEY)!;
  assert.equal(nora.status, 'Expired');
  assert.ok(HEARTBEAT_TTL_MS === 30_000);
});

test('Browse directory filtering by category and query works accurately', () => {
  const state = createInitialSocialPlaneState();
  const audioOnly = filterDirectoryChannels(state.channels, {
    category: 'Audio & DSP',
    query: '',
  });
  assert.equal(audioOnly.length, 1);
  assert.equal(audioOnly[0].profile.handle, 'kaito_dsp');

  const rustSearch = filterDirectoryChannels(state.channels, {
    category: 'All',
    query: 'capgrant',
  });
  assert.equal(rustSearch.length, 1);
  assert.equal(rustSearch[0].agentPubKey, MAYA_AGENT_KEY);
});

test('AgentToChannel follow/unfollow toggles links and counts accurately', () => {
  let state = createInitialSocialPlaneState();
  const beforeCount = state.channels.find((c) => c.agentPubKey === ALICE_AGENT_KEY)!.followerCount;
  assert.equal(state.followedChannelKeys.includes(ALICE_AGENT_KEY), true);

  state = toggleFollowChannel(state, ALICE_AGENT_KEY);
  assert.equal(state.followedChannelKeys.includes(ALICE_AGENT_KEY), false);
  assert.equal(
    state.channels.find((c) => c.agentPubKey === ALICE_AGENT_KEY)!.followerCount,
    beforeCount - 1
  );

  state = toggleFollowChannel(state, ALICE_AGENT_KEY);
  assert.equal(state.followedChannelKeys.includes(ALICE_AGENT_KEY), true);
  assert.equal(
    state.channels.find((c) => c.agentPubKey === ALICE_AGENT_KEY)!.followerCount,
    beforeCount
  );
});

test('Deterministic moderation validation blocks unauthorized actors and drops banned peer chat signals off-DHT', () => {
  let state = createInitialSocialPlaneState();

  // Unauthorized viewer (Mallory) cannot ban Bob or assign mods
  const invalidModAssign = validateModerationCommit({
    channelOwnerKey: ALICE_AGENT_KEY,
    actorAgentKey: MALLORY_AGENT_KEY,
    moderators: state.moderatorsByChannel[ALICE_AGENT_KEY],
    action: 'assign_moderator',
    targetAgentKey: MALLORY_AGENT_KEY,
  });
  assert.equal(invalidModAssign.valid, false);
  assert.equal(invalidModAssign.code, 'InvalidCommit:ModerationUnauthorized');

  // Assigned moderator (Bob) cannot ban the broadcaster
  const cannotBanOwner = validateModerationCommit({
    channelOwnerKey: ALICE_AGENT_KEY,
    actorAgentKey: BOB_AGENT_KEY,
    moderators: state.moderatorsByChannel[ALICE_AGENT_KEY],
    action: 'ban_user',
    targetAgentKey: ALICE_AGENT_KEY,
  });
  assert.equal(cannotBanOwner.valid, false);
  assert.equal(cannotBanOwner.code, 'InvalidCommit:CannotBanOwner');

  // Broadcaster (Alice) bans Mallory
  const banRes = applyModerationAction(state, {
    channelAgentKey: ALICE_AGENT_KEY,
    actorAgentKey: ALICE_AGENT_KEY,
    actorHandle: 'alice_moq',
    action: 'ban_user',
    targetAgentKey: MALLORY_AGENT_KEY,
    targetHandle: 'mallory_spoofer',
    reason: 'Control frame flood attempt',
  });
  assert.equal(banRes.validation.valid, true);
  state = banRes.state;

  // Mallory attempts to send a remote chat signal -> deterministically dropped and flagged, 0 DHT writes
  const droppedAttempt = sendRemoteChatSignal(state, {
    channelAgentKey: ALICE_AGENT_KEY,
    senderAgentKey: MALLORY_AGENT_KEY,
    senderHandle: 'mallory_spoofer',
    text: 'Can anyone read this after ban?',
  });
  assert.equal(droppedAttempt.delivered, false);
  assert.equal(droppedAttempt.state.droppedSignals.length, 1);
  assert.equal(droppedAttempt.state.droppedSignals[0].reasonCode, 'ModerationDrop:SenderBanned');
  assert.equal(droppedAttempt.state.dhtChatWrites, 0);

  // Honest viewer message succeeds via send_remote_signal with 0 DHT writes
  const honestMsg = sendRemoteChatSignal(droppedAttempt.state, {
    channelAgentKey: ALICE_AGENT_KEY,
    senderAgentKey: BOB_AGENT_KEY,
    senderHandle: 'bob_verifier',
    text: 'Ban enforced cleanly!',
  });
  assert.equal(honestMsg.delivered, true);
  assert.equal(honestMsg.state.dhtChatWrites, 0);

  // Broadcaster deletes a chat message
  const msgToDelete = honestMsg.state.chatByChannel[ALICE_AGENT_KEY][0];
  const delRes = applyModerationAction(honestMsg.state, {
    channelAgentKey: ALICE_AGENT_KEY,
    actorAgentKey: ALICE_AGENT_KEY,
    actorHandle: 'alice_moq',
    action: 'delete_message',
    messageId: msgToDelete.id,
  });
  assert.equal(delRes.validation.valid, true);
  assert.equal(
    delRes.state.chatByChannel[ALICE_AGENT_KEY].find((m) => m.id === msgToDelete.id)?.deleted,
    true
  );
});

test('Invite-Only Watch Page enforces Phase 7+ CapSecret before unlocking stream', () => {
  let state = createInitialSocialPlaneState();

  const badAttempt = attemptWatchChannelUnlock(state, MAYA_AGENT_KEY, INVALID_CAP_SECRET);
  assert.equal(badAttempt.outcome.authorized, false);
  assert.equal(badAttempt.outcome.responseCode, 'ZomeCallResponse::Unauthorized');
  assert.equal(badAttempt.state.unlockedChannelKeys.includes(MAYA_AGENT_KEY), false);

  const goodAttempt = attemptWatchChannelUnlock(
    badAttempt.state,
    MAYA_AGENT_KEY,
    VALID_CAP_SECRET
  );
  assert.equal(goodAttempt.outcome.authorized, true);
  assert.equal(goodAttempt.outcome.responseCode, 'Authorized');
  assert.equal(goodAttempt.state.unlockedChannelKeys.includes(MAYA_AGENT_KEY), true);
});

test('Broadcaster Studio config and Channel Profile updates propagate cleanly', () => {
  let state = createInitialSocialPlaneState();
  state = updateBroadcasterStreamConfig(state, {
    title: 'Phase 8 Private Test Stream',
    accessPolicy: 'Invite-Only',
    capGrantType: 'Transferable',
  });
  state = updateLocalChannelProfile(state, {
    displayName: 'Alice Protocol',
    handle: 'alice_p2p',
    bio: 'Decentralized streaming researcher',
    avatarUrl: null,
  });
  const alice = state.channels.find((c) => c.isLocalBroadcaster)!;
  assert.equal(alice.title, 'Phase 8 Private Test Stream');
  assert.equal(alice.accessPolicy, 'Invite-Only');
  assert.equal(alice.profile.displayName, 'Alice Protocol');
  assert.equal(alice.profile.handle, 'alice_p2p');
});
