/**
 * Simulation Adapter for holochain-moq Frontend Workbench
 *
 * Explicitly isolated from RealBackendAdapter so simulated workbench behaviour
 * can never silently impersonate production Holochain/Rust backend responses.
 */

import {
  BackendHealthProbe,
  DirectorySummaryResult,
  HolochainMoqClientAdapter,
  ModerationSubmissionRequest,
  ModerationSubmissionResponse,
  WatchAdmissionRequest,
  WatchAdmissionResponse,
} from './backendContracts';
import { SocialPlaneState, attemptWatchChannelUnlock } from '../engine/socialPlane';

export class SimulationBackendAdapter implements HolochainMoqClientAdapter {
  readonly mode = 'simulation' as const;
  private readonly getState: () => SocialPlaneState;

  constructor(getState: () => SocialPlaneState) {
    this.getState = getState;
  }

  async probeHealth(): Promise<BackendHealthProbe> {
    const social = this.getState();
    return {
      mode: 'simulation',
      conductorConnected: true,
      directoryDnaAvailable: true,
      socialDnaAvailable: true,
      moqGatewayReachable: true,
      localAgentPubKey: social.localAgentKey,
      provenance: 'simulated',
      detail:
        'Simulation Mode active: Holochain conductor, DNA responses, and MoQ network transport are simulated locally in browser memory.',
      checkedAtMs: Date.now(),
    };
  }

  async fetchDirectorySummary(): Promise<DirectorySummaryResult> {
    const social = this.getState();
    return {
      origin: 'simulated',
      fetchedAtMs: Date.now(),
      channelCount: social.channels.length,
      liveCount: social.channels.filter((c) => c.status === 'Active').length,
    };
  }

  async requestWatchAdmission(
    req: WatchAdmissionRequest
  ): Promise<WatchAdmissionResponse> {
    const social = this.getState();
    const channel = social.channels.find(
      (c) => c.agentPubKey === req.channelAgentKey
    );
    if (!channel) {
      return {
        admitted: false,
        reasonCode: 'PUBLISHER_UNAVAILABLE',
        watchSessionId: null,
        moqEndpoint: null,
        pinnedCertSha256: null,
        expiresAtMs: null,
        origin: 'simulated',
        detail: 'Simulated channel not found in local directory state.',
      };
    }
    if (channel.status === 'Ended') {
      return {
        admitted: false,
        reasonCode: 'STREAM_ENDED',
        watchSessionId: null,
        moqEndpoint: null,
        pinnedCertSha256: null,
        expiresAtMs: null,
        origin: 'simulated',
        detail: 'Broadcast has already ended (StreamSession: Ended).',
      };
    }
    if (channel.status === 'Expired') {
      return {
        admitted: false,
        reasonCode: 'SESSION_EXPIRED',
        watchSessionId: null,
        moqEndpoint: null,
        pinnedCertSha256: null,
        expiresAtMs: null,
        origin: 'simulated',
        detail: 'Stream heartbeat TTL expired; publisher is no longer reachable.',
      };
    }

    const res = attemptWatchChannelUnlock(
      social,
      req.channelAgentKey,
      req.inviteGrantToken ?? ''
    );
    if (!res.outcome.authorized) {
      return {
        admitted: false,
        reasonCode: 'ADMISSION_REJECTED',
        watchSessionId: null,
        moqEndpoint: null,
        pinnedCertSha256: null,
        expiresAtMs: null,
        origin: 'simulated',
        detail: res.outcome.detail,
      };
    }

    return {
      admitted: true,
      reasonCode: 'ADMITTED',
      watchSessionId: `sim-watch-${channel.streamId}`,
      moqEndpoint: 'quic://127.0.0.1:4443 (simulated)',
      pinnedCertSha256: channel.certFingerprintSha256,
      expiresAtMs: Date.now() + 30 * 60_000,
      origin: 'simulated',
      detail: 'Simulated admission granted.',
    };
  }

  async submitModeration(
    req: ModerationSubmissionRequest
  ): Promise<ModerationSubmissionResponse> {
    return {
      accepted: true,
      code: 'SIMULATED_ACCEPTED',
      detail: `Simulated ${req.scope} moderation action (${req.action}) recorded locally.`,
      origin: 'simulated',
    };
  }
}
