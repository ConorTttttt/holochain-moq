import test from 'node:test';
import assert from 'node:assert/strict';
import { activeIdentity } from '../services/activeIdentity';
import type { AppStateView, DurableChannelProfile } from '../api/types';

const simulated = { name: 'SIMULATED ALICE', avatar: 'https://simulation.invalid/alice.png', agent: 'sim-alice', live: true };
const state: AppStateView = { state: 'ready', agent: 'real-bob', share: null, watch: null, last_error: null, last_error_kind: null, last_notice: null, diag: null };
const profile: DurableChannelProfile = { agent: 'real-bob', display_name: 'REAL BOB', bio: 'Durable', avatar_url: 'https://real.invalid/bob.png' };

test('Real mode chooses the authenticated durable identity over a different simulated live identity', () => {
  assert.deepEqual(activeIdentity('real_backend', simulated, { appState: state, profile }), {
    name: 'REAL BOB', avatar: profile.avatar_url, agent: 'real-bob', live: false,
  });
});
test('Real loading and disconnection never substitute simulated identity or broadcast status', () => {
  assert.deepEqual(activeIdentity('real_backend', simulated, { appState: null, profile }), {
    name: 'Real identity unavailable', avatar: null, agent: '', live: false,
  });
});
test('A stale profile belonging to a previous real agent is not shown', () => {
  assert.deepEqual(activeIdentity('real_backend', simulated, { appState: { ...state, agent: 'real-carol' }, profile }), {
    name: 'real-carol', avatar: null, agent: 'real-carol', live: false,
  });
});
test('Simulation keeps its own identity and real broadcast status comes only from a live unfinished share', () => {
  assert.deepEqual(activeIdentity('simulation', simulated, { appState: state, profile }), simulated);
  const share = { state: 'live', finished: false } as NonNullable<AppStateView['share']>;
  assert.equal(activeIdentity('real_backend', simulated, { appState: { ...state, state: 'sharing', share }, profile }).live, true);
  assert.equal(activeIdentity('real_backend', simulated, { appState: { ...state, state: 'sharing', share: { ...share, finished: true } }, profile }).live, false);
});
