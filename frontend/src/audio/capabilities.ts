/**
 * Feature-detection (never user-agent sniffing) for browser Opus WebCodecs + AudioWorklet
 * playback (`docs/sprint25/AUDIO-CONTRACT.md` Section 13).
 */

export type AudioCapabilityFailureReason =
  | 'no_websocket'
  | 'insecure_context'
  | 'codec_unsupported'
  | 'worklet_unavailable';

export interface AudioCapabilityResult {
  supported: boolean;
  reason: AudioCapabilityFailureReason | null;
  detail: string | null;
  crossOriginIsolated: boolean;
  sabAvailable: boolean;
}

export interface AudioCapabilityEnv {
  isSecureContext?: boolean;
  crossOriginIsolated?: boolean;
  SharedArrayBuffer?: unknown;
  WebSocket?: unknown;
  AudioDecoder?: {
    isConfigSupported?: (
      config: AudioDecoderConfig
    ) => Promise<{ supported?: boolean; config?: AudioDecoderConfig }>;
  };
  EncodedAudioChunk?: unknown;
  AudioContext?: { prototype?: { audioWorklet?: unknown } } & (new () => unknown);
  AudioWorkletNode?: unknown;
}

/**
 * Probes all required browser APIs and WebCodecs Opus decoding support for the given
 * `(sampleRate, numberOfChannels)` configuration (omitting `description` for raw Opus).
 */
export async function checkBrowserAudioCapabilities(
  params: { sampleRate?: number; numberOfChannels?: number } = {},
  env?: AudioCapabilityEnv
): Promise<AudioCapabilityResult> {
  const g: AudioCapabilityEnv = env ?? (globalThis as unknown as AudioCapabilityEnv);
  const crossOriginIsolated = g.crossOriginIsolated === true;
  const sabAvailable = crossOriginIsolated && typeof g.SharedArrayBuffer === 'function';

  if (typeof g.WebSocket !== 'function') {
    return {
      supported: false,
      reason: 'no_websocket',
      detail: 'WebSocket API is unavailable in this browser',
      crossOriginIsolated,
      sabAvailable,
    };
  }

  const hasAudioDecoder = typeof g.AudioDecoder === 'function';
  const hasEncodedAudioChunk = typeof g.EncodedAudioChunk === 'function';
  if (!hasAudioDecoder || !hasEncodedAudioChunk) {
    const insecure = g.isSecureContext === false;
    return {
      supported: false,
      reason: insecure ? 'insecure_context' : 'codec_unsupported',
      detail: insecure
        ? 'WebCodecs AudioDecoder requires a secure context (HTTPS or localhost)'
        : 'WebCodecs AudioDecoder is unavailable in this browser',
      crossOriginIsolated,
      sabAvailable,
    };
  }

  const hasAudioContext = typeof g.AudioContext === 'function';
  const hasAudioWorkletNode = typeof g.AudioWorkletNode === 'function';
  const hasWorkletProto =
    hasAudioContext &&
    g.AudioContext?.prototype !== undefined &&
    'audioWorklet' in g.AudioContext.prototype;

  if (!hasAudioContext || !hasAudioWorkletNode || !hasWorkletProto) {
    return {
      supported: false,
      reason: 'worklet_unavailable',
      detail: 'Web Audio AudioWorklet is unavailable in this browser',
      crossOriginIsolated,
      sabAvailable,
    };
  }

  const sampleRate = params.sampleRate ?? 48000;
  const numberOfChannels = params.numberOfChannels ?? 2;

  if (typeof g.AudioDecoder?.isConfigSupported === 'function') {
    try {
      // Raw Opus packets: intentionally omit `description` per W3C WebCodecs Opus registration.
      const support = await g.AudioDecoder.isConfigSupported({
        codec: 'opus',
        sampleRate,
        numberOfChannels,
      });
      if (!support || support.supported !== true) {
        return {
          supported: false,
          reason: 'codec_unsupported',
          detail: `Opus AudioDecoder (${sampleRate} Hz, ${numberOfChannels} ch) is unsupported in this browser`,
          crossOriginIsolated,
          sabAvailable,
        };
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      return {
        supported: false,
        reason: 'codec_unsupported',
        detail: `Opus AudioDecoder capability probe failed: ${msg}`,
        crossOriginIsolated,
        sabAvailable,
      };
    }
  }

  return {
    supported: true,
    reason: null,
    detail: null,
    crossOriginIsolated,
    sabAvailable,
  };
}
