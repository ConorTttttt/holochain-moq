import React, { useEffect, useRef, useState } from 'react';
import { Mic, MicOff, Volume2, VolumeX } from 'lucide-react';
import type {
  ShareSoundView,
  SoundInputChange,
  SoundInputView,
  SoundSource,
} from '../../api/types';

/** The sounds a share can have, and what the sharer should know before choosing one. */
export const SHARE_SOUNDS: { id: Exclude<SoundSource, 'none'>; label: string; hint: string }[] = [
  { id: 'microphone', label: 'Microphone', hint: 'Viewers hear your microphone.' },
  {
    id: 'computer',
    label: 'Computer sound',
    hint: 'Viewers hear everything this computer plays, including other apps and notifications.',
  },
  {
    id: 'both',
    label: 'Computer sound and microphone',
    hint: 'Viewers hear you and everything this computer plays, including other apps and notifications. Use headphones, or they will hear an echo.',
  },
];

export interface ShareSoundControlProps {
  sound: ShareSoundView;
  onChange: (change: SoundInputChange) => void;
}

/** What each sound of the running share is doing, with its mute button and volume. */
export const ShareSoundControl: React.FC<ShareSoundControlProps> = ({ sound, onChange }) => (
  <div className="space-y-2">
    {sound.inputs.map((input) => (
      <SoundInputRow
        key={input.source}
        input={input}
        starting={sound.state === 'starting'}
        othersGoOn={sound.state !== 'ended' && sound.inputs.length > 1}
        onChange={onChange}
      />
    ))}
  </div>
);

interface SoundInputRowProps {
  input: SoundInputView;
  starting: boolean;
  othersGoOn: boolean;
  onChange: (change: SoundInputChange) => void;
}

const SoundInputRow: React.FC<SoundInputRowProps> = ({ input, starting, othersGoOn, onChange }) => {
  const { source, muted, ended } = input;
  const name = source === 'microphone' ? 'Microphone' : 'Computer sound';
  const label = ended
    ? `${name} stopped, ${othersGoOn ? 'the rest continues' : 'the video continues'}`
    : muted
      ? `${name} muted`
      : starting
        ? `${name} starting…`
        : `${name} live`;
  const [On, Off] = source === 'microphone' ? [Mic, MicOff] : [Volume2, VolumeX];
  const Icon = ended || muted ? Off : On;

  // The slider follows the hand at once, and only the place where it rests is sent.
  const [volume, setVolume] = useState(input.volume);
  const pending = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(pending.current), []);
  const changeVolume = (next: number) => {
    setVolume(next);
    clearTimeout(pending.current);
    pending.current = setTimeout(() => onChange({ input: source, volume: next }), 100);
  };

  return (
    <div className="flex flex-wrap items-center justify-between gap-3 p-3 rounded-xl bg-[#0A0B0F] border border-white/[0.06]">
      <div
        role="status"
        className={`inline-flex items-center gap-2 text-sm ${
          ended ? 'text-amber-200' : muted ? 'text-slate-300' : 'text-emerald-200'
        }`}
      >
        <Icon className="w-4 h-4" aria-hidden="true" />
        <span>{label}</span>
      </div>
      {!ended && (
        <div className="flex items-center gap-3">
          <input
            type="range"
            min={0}
            max={100}
            value={volume}
            onChange={(event) => changeVolume(event.currentTarget.valueAsNumber)}
            aria-label={`${name} volume`}
            aria-valuetext={`${volume} percent`}
            className="w-24 accent-emerald-400"
          />
          <button
            type="button"
            onClick={() => onChange({ input: source, muted: !muted })}
            className="min-h-[44px] px-4 rounded-xl text-sm font-medium text-white bg-white/[0.08] hover:bg-white/[0.14] border border-white/[0.15] cursor-pointer"
          >
            {`${muted ? 'Unmute' : 'Mute'} ${name.toLowerCase()}`}
          </button>
        </div>
      )}
      {input.error && <p className="w-full text-xs text-slate-400">{input.error}</p>}
    </div>
  );
};
