/**
 * Minimal typed React hook & control-slot props for integrating `WatchAudioController`
 * into Agent 2's `VideoPlayerStage` (`audioControlsSlot`) in Stage 4 without duplicating
 * UI layout components.
 */

import { useCallback, useEffect, useRef, useState } from 'react';
import type { BrowserAudioState, BrowserAudioTelemetry } from '../api/types';
import type { VideoPresentationAction } from './avSync';
import { WatchAudioController } from './watchAudio';

export interface UseWatchAudioOptions {
  /** Resolved `/api/watch/audio` WebSocket URL. */
  audioUrl: string;
  /** Active watch bearer token (in-memory only; null when no active owned watch). */
  token: string | null;
  /** Active owned watch ID (null when not watching). */
  watchId: string | null;
  /** Callback confirming this tab still owns the active watch. */
  ownsWatch: () => boolean;
  /** Whether the watched share is sending sound now. */
  available: boolean;
}

export interface WatchAudioControlsProps {
  state: BrowserAudioState;
  telemetry: BrowserAudioTelemetry | null;
  isMuted: boolean;
  canUnmute: boolean;
  available: boolean;
  volume: number;
  changeVolume: (volume: number) => void;
  unmute: () => Promise<void>;
  mute: () => void;
  retry: () => Promise<void>;
  evaluateVideoFrame: (videoTimestampMs: number, videoEpoch: number) => VideoPresentationAction;
}

const NON_RETRYABLE_UNMUTE_STATES = new Set<BrowserAudioState>([
  'no_audio_track',
  'missing_metadata',
  'codec_unsupported',
  'worklet_unavailable',
  'insecure_context',
  'invalid_credentials',
  'watch_ended',
]);

export function useWatchAudio({
  audioUrl,
  token,
  watchId,
  ownsWatch,
  available,
}: UseWatchAudioOptions): WatchAudioControlsProps {
  const controllerRef = useRef<WatchAudioController | null>(null);
  const ownsWatchRef = useRef(ownsWatch);
  ownsWatchRef.current = ownsWatch;

  const [state, setState] = useState<BrowserAudioState>('muted');
  const [telemetry, setTelemetry] = useState<BrowserAudioTelemetry | null>(null);
  const [volume, setVolume] = useState(1);

  useEffect(() => {
    setVolume(1);
    if (!watchId || !token) {
      controllerRef.current?.dispose();
      controllerRef.current = null;
      setState('muted');
      setTelemetry(null);
      return;
    }

    const ctrl = new WatchAudioController({
      url: audioUrl,
      token,
      ownsWatch: () => ownsWatchRef.current(),
      onStateChange(nextState, nextTelemetry) {
        setState(nextState);
        setTelemetry(nextTelemetry);
      },
    });
    controllerRef.current = ctrl;
    setState(ctrl.getState());
    setTelemetry(ctrl.getTelemetry());

    return () => {
      ctrl.dispose();
      if (controllerRef.current === ctrl) {
        controllerRef.current = null;
      }
    };
  }, [audioUrl, token, watchId]);

  const unmute = useCallback(async () => {
    await controllerRef.current?.unmute();
  }, []);

  const mute = useCallback(() => {
    controllerRef.current?.mute();
  }, []);

  const changeVolume = useCallback((value: number) => {
    const controller = controllerRef.current;
    if (controller) setVolume(controller.setVolume(value));
  }, []);

  const retry = useCallback(async () => {
    await controllerRef.current?.unmute();
  }, []);

  const evaluateVideoFrame = useCallback(
    (videoTimestampMs: number, videoEpoch: number): VideoPresentationAction => {
      if (!controllerRef.current) {
        return { action: 'present', skewMs: null };
      }
      return controllerRef.current.evaluateVideoFrame(videoTimestampMs, videoEpoch);
    },
    []
  );

  const isMuted = state === 'muted' || state === 'autoplay_suspended';
  // Sound that is already on can be muted even while the share sends none (e.g. it reconnects).
  const canUnmute =
    Boolean(watchId && token) && (available || !isMuted) && !NON_RETRYABLE_UNMUTE_STATES.has(state);

  return {
    state,
    telemetry,
    isMuted,
    canUnmute,
    available,
    volume,
    changeVolume,
    unmute,
    mute,
    retry,
    evaluateVideoFrame,
  };
}
