import React from 'react';
import { Play, Radio } from 'lucide-react';
import { ChannelAvatar } from '../ChannelAvatar';
import { AccessBadge, LiveBadge } from './StatusBadge';

export interface StreamCardProps {
  title: string;
  channelName: string;
  channelHandle?: string;
  avatarUrl?: string | null;
  thumbnailUrl?: string | null;
  isLive: boolean;
  isPrivate?: boolean;
  category?: string;
  sourceLabel?: string;
  metaText?: string;
  tags?: string[];
  onWatch: () => void;
  onOpenProfile?: () => void;
  disabled?: boolean;
  testId?: string;
}

export const StreamCard: React.FC<StreamCardProps> = ({
  title,
  channelName,
  channelHandle,
  avatarUrl = null,
  thumbnailUrl = null,
  isLive,
  isPrivate = false,
  category,
  sourceLabel,
  metaText,
  tags,
  onWatch,
  onOpenProfile,
  disabled = false,
  testId,
}) => {
  return (
    <article
      data-testid={testId}
      className="group rounded-2xl bg-[#13161F] border border-white/[0.08] hover:border-white/20 transition-colors duration-200 overflow-hidden flex flex-col shadow-sm"
    >
      {/* 16:9 Media Thumbnail */}
      <button
        type="button"
        onClick={onWatch}
        disabled={disabled}
        aria-label={`Watch ${title} by ${channelName}`}
        className="relative aspect-video w-full bg-black overflow-hidden text-left cursor-pointer disabled:cursor-not-allowed focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-[#60A5FA]"
      >
        {thumbnailUrl ? (
          <img
            src={thumbnailUrl}
            alt=""
            loading="lazy"
            className="w-full h-full object-cover opacity-90 group-hover:opacity-100 transition-opacity duration-200"
          />
        ) : (
          <div className="w-full h-full bg-gradient-to-br from-[#161B26] via-[#0F1219] to-[#08090D] flex flex-col items-center justify-center gap-2 text-slate-400">
            <Radio className="w-8 h-8 text-slate-500" aria-hidden="true" />
            {sourceLabel && (
              <span className="text-[11px] font-mono uppercase tracking-wider text-slate-400">
                {sourceLabel}
              </span>
            )}
          </div>
        )}

        {/* Scrim for badge legibility */}
        <div
          aria-hidden="true"
          className="absolute inset-x-0 top-0 h-16 bg-gradient-to-b from-black/75 via-black/30 to-transparent pointer-events-none"
        />
        <div
          aria-hidden="true"
          className="absolute inset-x-0 bottom-0 h-14 bg-gradient-to-t from-black/80 to-transparent pointer-events-none"
        />

        {/* Top Badges */}
        <div className="absolute top-3 left-3 right-3 flex items-center justify-between gap-2">
          <div className="flex items-center gap-1.5">
            {isLive ? (
              <LiveBadge />
            ) : (
              <span className="inline-flex items-center px-2 py-0.5 text-[11px] font-medium rounded-full bg-black/70 text-slate-300 border border-white/15">
                Offline
              </span>
            )}
            <AccessBadge isPrivate={isPrivate} />
          </div>
          {sourceLabel && thumbnailUrl && (
            <span className="px-2 py-0.5 text-[11px] font-mono rounded-md bg-black/70 text-slate-200 border border-white/10">
              {sourceLabel}
            </span>
          )}
        </div>

        {/* Bottom Hover Play Affordance */}
        <div className="absolute bottom-3 left-3 right-3 flex items-center justify-between gap-2">
          {category ? (
            <span className="px-2 py-0.5 text-[11px] font-medium rounded-md bg-black/70 text-slate-200 border border-white/10 truncate max-w-[65%]">
              {category}
            </span>
          ) : (
            <span />
          )}
          <span className="inline-flex items-center gap-1 px-2.5 py-1 text-xs font-semibold rounded-lg bg-[#E11D48] text-white opacity-90 group-hover:opacity-100 transition-opacity">
            <Play className="w-3 h-3 fill-current" aria-hidden="true" />
            <span>Watch</span>
          </span>
        </div>
      </button>

      {/* Channel & Stream Metadata */}
      <div className="p-4 flex items-start gap-3 flex-1">
        {onOpenProfile ? (
          <button
            type="button"
            onClick={onOpenProfile}
            aria-label={`Open ${channelName} channel profile`}
            className="shrink-0 rounded-full cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[#60A5FA]"
          >
            <ChannelAvatar
              displayName={channelName}
              avatarUrl={avatarUrl}
              size="md"
            />
          </button>
        ) : (
          <div className="shrink-0">
            <ChannelAvatar
              displayName={channelName}
              avatarUrl={avatarUrl}
              size="md"
            />
          </div>
        )}

        <div className="min-w-0 flex-1 space-y-1">
          <button
            type="button"
            onClick={onWatch}
            disabled={disabled}
            className="block w-full text-left font-display text-[15px] font-semibold text-white hover:text-rose-200 transition-colors line-clamp-2 leading-snug cursor-pointer disabled:cursor-not-allowed"
          >
            {title}
          </button>

          <div className="flex items-center gap-1.5 text-xs text-slate-300 truncate">
            {onOpenProfile ? (
              <button
                type="button"
                onClick={onOpenProfile}
                className="font-medium text-slate-200 hover:text-white transition-colors truncate cursor-pointer"
              >
                {channelName}
              </button>
            ) : (
              <span className="font-medium text-slate-200 truncate">
                {channelName}
              </span>
            )}
            {channelHandle && (
              <span className="text-slate-400 truncate">{channelHandle}</span>
            )}
          </div>

          {metaText && (
            <p className="text-xs text-slate-400 truncate tabular-nums">
              {metaText}
            </p>
          )}

          {tags && tags.length > 0 && (
            <div className="flex flex-wrap gap-1.5 pt-1">
              {tags.slice(0, 3).map((tag) => (
                <span
                  key={tag}
                  className="px-2 py-0.5 text-[11px] rounded-md bg-white/[0.05] text-slate-300 border border-white/[0.07]"
                >
                  #{tag}
                </span>
              ))}
            </div>
          )}
        </div>
      </div>
    </article>
  );
};
