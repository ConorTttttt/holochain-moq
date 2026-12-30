import React from 'react';
import { Mic, MicOff } from 'lucide-react';
import type { ShareSoundView } from '../../api/types';

export interface ShareSoundControlProps {
  sound: ShareSoundView;
  onSetMuted: (muted: boolean) => void;
}

/** What the sound of the running share is doing, and the button to mute it. */
export const ShareSoundControl: React.FC<ShareSoundControlProps> = ({ sound, onSetMuted }) => {
  const ended = sound.state === 'ended';
  const label = ended
    ? 'Microphone stopped, the video continues'
    : sound.muted
      ? 'Microphone muted'
      : sound.state === 'live'
        ? 'Microphone live'
        : 'Microphone starting…';
  const Icon = ended || sound.muted ? MicOff : Mic;

  return (
    <div className="flex flex-wrap items-center justify-between gap-3 p-3 rounded-xl bg-[#0A0B0F] border border-white/[0.06]">
      <div
        role="status"
        className={`inline-flex items-center gap-2 text-sm ${
          ended ? 'text-amber-200' : sound.muted ? 'text-slate-300' : 'text-emerald-200'
        }`}
      >
        <Icon className="w-4 h-4" aria-hidden="true" />
        <span>{label}</span>
      </div>
      {!ended && (
        <button
          type="button"
          onClick={() => onSetMuted(!sound.muted)}
          className="min-h-[44px] px-4 rounded-xl text-sm font-medium text-white bg-white/[0.08] hover:bg-white/[0.14] border border-white/[0.15] cursor-pointer"
        >
          {sound.muted ? 'Unmute microphone' : 'Mute microphone'}
        </button>
      )}
      {sound.error && <p className="w-full text-xs text-slate-400">{sound.error}</p>}
    </div>
  );
};
