import type { AppStateView, DurableChannelProfile } from '../api/types';
import type { RuntimeBackendMode } from './backendContracts';

export interface RealIdentityState {
  appState: AppStateView | null;
  profile: DurableChannelProfile | null;
}

/** Choose identity at the backend boundary, including while real data is loading. */
export function activeIdentity(
  mode: RuntimeBackendMode,
  simulated: { name: string; avatar: string | null; agent: string; live: boolean },
  real: RealIdentityState,
) {
  if (mode === 'simulation') return simulated;
  const agent = real.appState?.agent ?? '';
  const profile = agent && real.profile?.agent === agent ? real.profile : null;
  return {
    name: profile?.display_name || agent || 'Real identity unavailable',
    avatar: profile?.avatar_url ?? null,
    agent,
    live: real.appState?.state === 'sharing' && real.appState.share?.state === 'live' && !real.appState.share.finished,
  };
}
