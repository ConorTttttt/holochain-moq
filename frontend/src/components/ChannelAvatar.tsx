import React, { useState } from 'react';

export interface ChannelAvatarProfileLike {
  displayName: string;
  avatarUrl: string | null;
  avatarInitials?: string;
  avatarAccent?: string;
}

interface ChannelAvatarProps {
  profile?: ChannelAvatarProfileLike;
  displayName?: string;
  avatarUrl?: string | null;
  avatarInitials?: string;
  avatarAccent?: string;
  size?: 'xs' | 'sm' | 'md' | 'lg' | 'xl';
  liveRing?: boolean;
}

const SIZE_CLASSES: Record<NonNullable<ChannelAvatarProps['size']>, string> = {
  xs: 'w-7 h-7 text-[11px]',
  sm: 'w-9 h-9 text-xs',
  md: 'w-11 h-11 text-sm',
  lg: 'w-14 h-14 text-base',
  xl: 'w-20 h-20 text-xl',
};

function computeInitials(name: string): string {
  const parts = name.trim().split(/\s+/).filter(Boolean);
  if (parts.length === 0) return '?';
  if (parts.length === 1) return parts[0].slice(0, 2).toUpperCase();
  return `${parts[0][0]}${parts[parts.length - 1][0]}`.toUpperCase();
}

export const ChannelAvatar: React.FC<ChannelAvatarProps> = ({
  profile,
  displayName,
  avatarUrl,
  avatarInitials,
  avatarAccent,
  size = 'sm',
  liveRing = false,
}) => {
  const [imgError, setImgError] = useState(false);

  const resolvedName = profile?.displayName ?? displayName ?? 'Channel';
  const resolvedUrl = profile !== undefined ? profile.avatarUrl : (avatarUrl ?? null);
  const resolvedInitials =
    profile?.avatarInitials ?? avatarInitials ?? computeInitials(resolvedName);
  const resolvedAccent = profile?.avatarAccent ?? avatarAccent ?? '#334155';

  const ringClass = liveRing
    ? 'ring-2 ring-[#E11D48] ring-offset-2 ring-offset-[#0A0B0F]'
    : 'ring-1 ring-white/12';

  if (resolvedUrl && !imgError) {
    return (
      <img
        src={resolvedUrl}
        alt={`${resolvedName} avatar`}
        referrerPolicy="no-referrer"
        onError={() => setImgError(true)}
        className={`${SIZE_CLASSES[size]} rounded-full object-cover shrink-0 bg-slate-800 ${ringClass}`}
      />
    );
  }

  return (
    <div
      aria-label={`${resolvedName} avatar`}
      className={`${SIZE_CLASSES[size]} rounded-full shrink-0 flex items-center justify-center font-display font-semibold text-white select-none ${ringClass}`}
      style={{ backgroundColor: resolvedAccent }}
    >
      {resolvedInitials}
    </div>
  );
};
