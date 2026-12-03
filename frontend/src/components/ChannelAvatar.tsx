import React, { useState } from 'react';
import { ChannelProfile } from '../engine/socialPlane';

interface ChannelAvatarProps {
  profile: Pick<
    ChannelProfile,
    'displayName' | 'avatarUrl' | 'avatarInitials' | 'avatarAccent'
  >;
  size?: 'xs' | 'sm' | 'md' | 'lg';
  liveRing?: boolean;
}

const SIZE_CLASSES: Record<NonNullable<ChannelAvatarProps['size']>, string> = {
  xs: 'w-7 h-7 text-[11px]',
  sm: 'w-9 h-9 text-xs',
  md: 'w-11 h-11 text-sm',
  lg: 'w-14 h-14 text-base',
};

export const ChannelAvatar: React.FC<ChannelAvatarProps> = ({
  profile,
  size = 'sm',
  liveRing = false,
}) => {
  const [imgError, setImgError] = useState(false);
  const ringClass = liveRing
    ? 'ring-2 ring-red-500 ring-offset-2 ring-offset-[#0B0E14]'
    : 'ring-1 ring-white/10';

  if (profile.avatarUrl && !imgError) {
    return (
      <img
        src={profile.avatarUrl}
        alt={`${profile.displayName} avatar`}
        referrerPolicy="no-referrer"
        onError={() => setImgError(true)}
        className={`${SIZE_CLASSES[size]} rounded-full object-cover shrink-0 bg-slate-800 ${ringClass}`}
      />
    );
  }

  return (
    <div
      aria-label={`${profile.displayName} avatar`}
      className={`${SIZE_CLASSES[size]} rounded-full shrink-0 flex items-center justify-center font-display font-semibold text-white select-none ${ringClass}`}
      style={{ backgroundColor: profile.avatarAccent }}
    >
      {profile.avatarInitials}
    </div>
  );
};
