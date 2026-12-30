import React from 'react';
import { Volume2, VolumeX, RefreshCw } from 'lucide-react';
import type { BrowserAudioState } from '../../api/types';
import type { WatchAudioControlsProps } from '../../audio/hooks';

const AUDIO_STATE_LABELS: Record<BrowserAudioState, string> = {
  muted: 'Audio muted',
  connecting: 'Connecting audio…',
  buffering: 'Buffering audio…',
  playing: 'Opus live',
  autoplay_suspended: 'Click to enable audio',
  no_audio_track: 'Video only (no audio track)',
  missing_metadata: 'Audio metadata unavailable',
  invalid_credentials: 'Audio auth required',
  superseded: 'Audio taken over elsewhere',
  temporarily_unavailable: 'Audio temporarily unavailable',
  codec_unsupported: 'Opus WebCodecs unsupported',
  worklet_unavailable: 'AudioWorklet unavailable',
  insecure_context: 'Secure context required for audio',
  decoder_error: 'Audio decoder error (video only)',
  protocol_error: 'Audio protocol error',
  watch_ended: 'Watch ended',
};

export const WatchAudioControls: React.FC<WatchAudioControlsProps> = ({
  state,
  isMuted,
  canUnmute,
  available,
  volume,
  changeVolume,
  unmute,
  mute,
  retry,
}) => {
  const label =
    !available && isMuted ? 'No sound in this share' : AUDIO_STATE_LABELS[state] ?? state;
  const isRetryableError =
    available && (state === 'temporarily_unavailable' || state === 'autoplay_suspended');

  const handleClick = () => {
    if (isRetryableError) {
      void retry();
    } else if (isMuted) {
      void unmute();
    } else {
      mute();
    }
  };

  return (
    <div className="inline-flex items-center gap-2">
      <button
        type="button"
        onClick={handleClick}
        disabled={!canUnmute && !isRetryableError}
        aria-pressed={!isMuted && state === 'playing'}
        aria-label={isMuted ? `Unmute audio (${label})` : `Mute audio (${label})`}
        className={`inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg text-xs font-medium border transition-colors ${
          !canUnmute && !isRetryableError
            ? 'bg-white/[0.04] border-white/[0.08] text-slate-400 cursor-not-allowed'
            : state === 'playing'
              ? 'bg-emerald-500/15 border-emerald-500/35 text-emerald-200 hover:bg-emerald-500/25'
              : 'bg-white/[0.08] border-white/[0.15] text-slate-100 hover:bg-white/[0.14]'
        }`}
      >
        {isRetryableError ? (
          <RefreshCw className="w-3.5 h-3.5" aria-hidden="true" />
        ) : isMuted || !canUnmute ? (
          <VolumeX className="w-3.5 h-3.5" aria-hidden="true" />
        ) : (
          <Volume2 className="w-3.5 h-3.5" aria-hidden="true" />
        )}
        <span>{label}</span>
      </button>
      {canUnmute && (
        <input
          type="range"
          min={0}
          max={100}
          value={Math.round(volume * 100)}
          onChange={(event) => changeVolume(event.currentTarget.valueAsNumber / 100)}
          aria-label="Audio volume"
          aria-valuetext={`${Math.round(volume * 100)} percent`}
          className="w-16 accent-emerald-400"
        />
      )}
    </div>
  );
};
