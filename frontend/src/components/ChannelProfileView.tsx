import React, { useState } from 'react';
import {
  ArrowLeft,
  Ban,
  Check,
  Copy,
  ExternalLink,
  Heart,
  Link2,
  Play,
  ShieldCheck,
  Tag,
  UserCog,
  Users,
  Video,
} from 'lucide-react';
import {
  SocialPlaneState,
  StreamChannel,
  buildChannelShareReference,
} from '../engine/socialPlane';
import { RuntimeBackendMode } from '../services/backendContracts';
import { ChannelAvatar } from './ChannelAvatar';
import { AccessBadge, LiveBadge } from './ui/StatusBadge';

interface ChannelProfileViewProps {
  channel: StreamChannel;
  social: SocialPlaneState;
  backendMode: RuntimeBackendMode;
  onBackToHome: () => void;
  onWatchChannel: (agentPubKey: string) => void;
  onToggleFollow: (agentPubKey: string) => void;
  onEditOwnProfile: () => void;
  onOpenStudio: () => void;
}

export const ChannelProfileView: React.FC<ChannelProfileViewProps> = ({
  channel,
  social,
  onBackToHome,
  onWatchChannel,
  onToggleFollow,
  onEditOwnProfile,
  onOpenStudio,
}) => {
  const [copiedRef, setCopiedRef] = useState<'uri' | 'url' | null>(null);

  const isLive = channel.status === 'Active';
  const isFollowing = social.followedChannelKeys.includes(channel.agentPubKey);
  const moderators = social.moderatorsByChannel[channel.agentPubKey] ?? [];
  const bans = social.bansByChannel[channel.agentPubKey] ?? [];
  const shareRef = buildChannelShareReference(channel.agentPubKey);
  const rules = channel.profile.channelRules ?? [];
  const socialLinks = channel.profile.socialLinks ?? [];
  const followingChannels = social.channels.filter((c) =>
    social.followedChannelKeys.includes(c.agentPubKey)
  );

  const handleCopy = (kind: 'uri' | 'url') => {
    const text =
      kind === 'uri'
        ? shareRef.uri
        : typeof window !== 'undefined'
          ? `${window.location.origin}${shareRef.profilePath}`
          : shareRef.profilePath;
    void navigator.clipboard?.writeText(text).catch(() => {});
    setCopiedRef(kind);
    window.setTimeout(() => setCopiedRef(null), 1600);
  };

  return (
    <div className="space-y-6 max-w-5xl">
      {/* Top Sub-nav */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <button
          type="button"
          onClick={onBackToHome}
          className="min-h-[40px] px-3 -ml-3 rounded-xl inline-flex items-center gap-2 text-sm font-medium text-slate-300 hover:text-white hover:bg-white/[0.06] transition-colors cursor-pointer"
        >
          <ArrowLeft className="w-4 h-4" aria-hidden="true" />
          <span>Back to Home</span>
        </button>

        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={() => handleCopy('url')}
            className="min-h-[38px] px-3 rounded-xl text-xs font-medium bg-white/[0.06] hover:bg-white/[0.12] text-slate-200 border border-white/10 inline-flex items-center gap-1.5 cursor-pointer"
          >
            {copiedRef === 'url' ? (
              <Check className="w-3.5 h-3.5 text-emerald-400" aria-hidden="true" />
            ) : (
              <Link2 className="w-3.5 h-3.5" aria-hidden="true" />
            )}
            <span>{copiedRef === 'url' ? 'Link Copied' : 'Copy Link'}</span>
          </button>
          <button
            type="button"
            onClick={() => handleCopy('uri')}
            className="min-h-[38px] px-3 rounded-xl text-xs font-medium bg-white/[0.06] hover:bg-white/[0.12] text-slate-200 border border-white/10 inline-flex items-center gap-1.5 cursor-pointer"
          >
            {copiedRef === 'uri' ? (
              <Check className="w-3.5 h-3.5 text-emerald-400" aria-hidden="true" />
            ) : (
              <Copy className="w-3.5 h-3.5" aria-hidden="true" />
            )}
            <span>{copiedRef === 'uri' ? 'URI Copied' : 'Copy MoQ URI'}</span>
          </button>
        </div>
      </div>

      {/* Hero Profile Banner */}
      <section className="rounded-2xl bg-[#13161F] border border-white/[0.08] overflow-hidden shadow-lg">
        <div className="h-28 sm:h-36 bg-gradient-to-r from-[#1A1E2A] via-[#151822] to-[#1F1622] border-b border-white/[0.06] px-6 flex items-end pb-4">
          {channel.profile.bannerTagline && (
            <p className="text-xs sm:text-sm text-slate-300 font-medium">
              {channel.profile.bannerTagline}
            </p>
          )}
        </div>

        <div className="p-6 flex flex-col md:flex-row md:items-end justify-between gap-5 -mt-12 sm:-mt-14">
          <div className="flex flex-col sm:flex-row sm:items-end gap-4 min-w-0">
            <div className="rounded-full ring-4 ring-[#13161F] self-start">
              <ChannelAvatar
                displayName={channel.profile.displayName}
                avatarUrl={channel.profile.avatarUrl}
                size="xl"
              />
            </div>
            <div className="space-y-1.5 min-w-0 pt-1">
              <div className="flex flex-wrap items-center gap-2">
                <h1 className="font-display text-2xl font-bold text-white">
                  {channel.profile.displayName}
                </h1>
                {isLive && <LiveBadge size="md" />}
                <AccessBadge isPrivate={channel.accessPolicy !== 'Public'} />
              </div>
              <p className="text-xs text-slate-400 flex flex-wrap items-center gap-3">
                <span className="font-mono">{channel.profile.handle}</span>
                <span>{channel.followerCount.toLocaleString()} followers</span>
                <span className="inline-flex items-center gap-1 text-slate-300">
                  <Tag className="w-3 h-3" aria-hidden="true" />
                  <span>{channel.category}</span>
                </span>
              </p>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-2.5 shrink-0">
            {isLive && (
              <button
                type="button"
                onClick={() => onWatchChannel(channel.agentPubKey)}
                className="min-h-[44px] px-5 rounded-xl bg-[#E11D48] hover:bg-[#BE123C] text-white text-sm font-semibold inline-flex items-center gap-2 transition-colors cursor-pointer"
              >
                <Play className="w-4 h-4 fill-current" aria-hidden="true" />
                <span>Watch Live</span>
              </button>
            )}
            {channel.isLocalBroadcaster ? (
              <>
                <button
                  type="button"
                  onClick={onEditOwnProfile}
                  className="min-h-[44px] px-4 rounded-xl bg-white/[0.08] hover:bg-white/[0.14] text-white border border-white/12 text-sm font-medium cursor-pointer"
                >
                  Edit Profile
                </button>
                <button
                  type="button"
                  onClick={onOpenStudio}
                  className="min-h-[44px] px-4 rounded-xl bg-blue-600 hover:bg-blue-500 text-white text-sm font-semibold inline-flex items-center gap-2 cursor-pointer"
                >
                  <Video className="w-4 h-4" aria-hidden="true" />
                  <span>Open Studio</span>
                </button>
              </>
            ) : (
              <button
                type="button"
                onClick={() => onToggleFollow(channel.agentPubKey)}
                aria-pressed={isFollowing}
                className={`min-h-[44px] px-5 rounded-xl text-sm font-semibold inline-flex items-center gap-2 transition-colors cursor-pointer ${
                  isFollowing
                    ? 'bg-white/[0.08] hover:bg-white/[0.14] text-white border border-white/15'
                    : 'bg-[#E11D48] hover:bg-[#BE123C] text-white'
                }`}
              >
                <Heart
                  className={`w-4 h-4 ${isFollowing ? 'fill-[#E11D48] text-[#E11D48]' : ''}`}
                  aria-hidden="true"
                />
                <span>{isFollowing ? 'Following' : 'Follow'}</span>
              </button>
            )}
          </div>
        </div>

        <div className="px-6 pb-6 pt-2 space-y-4">
          <p className="text-sm text-slate-200 leading-relaxed max-w-3xl">
            {channel.profile.bio}
          </p>

          {socialLinks.length > 0 && (
            <div className="flex flex-wrap gap-2">
              {socialLinks.map((link) => (
                <a
                  key={link.url}
                  href={link.url}
                  target="_blank"
                  rel="noreferrer"
                  className="min-h-[36px] px-3 py-1.5 rounded-lg bg-[#0A0B0F] hover:bg-white/[0.06] border border-white/[0.1] text-xs font-medium text-blue-300 inline-flex items-center gap-1.5 transition-colors"
                >
                  <span>{link.label}</span>
                  <ExternalLink className="w-3 h-3" aria-hidden="true" />
                </a>
              ))}
            </div>
          )}
        </div>
      </section>

      {/* Durable Social Metadata Grid */}
      <div className="grid grid-cols-1 md:grid-cols-2 gap-6">
        {/* Following & Community */}
        <section className="rounded-2xl bg-[#13161F] border border-white/[0.08] p-5 space-y-4">
          <h2 className="font-display text-base font-semibold text-white flex items-center gap-2">
            <Users className="w-4 h-4 text-blue-400" aria-hidden="true" />
            <span>Following &amp; Category Membership</span>
          </h2>
          <div className="flex flex-wrap gap-2">
            <span className="px-3 py-1 rounded-full text-xs font-medium bg-blue-500/15 text-blue-200 border border-blue-500/30">
              {channel.category}
            </span>
            {channel.tags.map((tag) => (
              <span
                key={tag}
                className="px-2.5 py-1 rounded-full text-xs bg-white/[0.05] text-slate-300 border border-white/[0.08]"
              >
                #{tag}
              </span>
            ))}
          </div>

          {channel.isLocalBroadcaster && (
            <div className="pt-3 border-t border-white/[0.08] space-y-2">
              <p className="text-xs font-medium text-slate-300">
                Channels You Follow ({followingChannels.length})
              </p>
              {followingChannels.length === 0 ? (
                <p className="text-xs text-slate-400">Not following any channels yet.</p>
              ) : (
                <ul className="space-y-1.5">
                  {followingChannels.map((c) => (
                    <li key={c.agentPubKey}>
                      <button
                        type="button"
                        onClick={() => onWatchChannel(c.agentPubKey)}
                        className="w-full min-h-[40px] px-3 py-1.5 rounded-xl bg-[#0A0B0F] hover:bg-white/[0.06] flex items-center justify-between text-xs text-slate-200 cursor-pointer"
                      >
                        <span className="font-medium">{c.profile.displayName}</span>
                        <span className="text-slate-400">{c.profile.handle}</span>
                      </button>
                    </li>
                  ))}
                </ul>
              )}
            </div>
          )}
        </section>

        {/* Durable Moderation Policy */}
        <section className="rounded-2xl bg-[#13161F] border border-white/[0.08] p-5 space-y-4">
          <div>
            <h2 className="font-display text-base font-semibold text-white flex items-center gap-2">
              <ShieldCheck className="w-4 h-4 text-emerald-400" aria-hidden="true" />
              <span>Durable Moderation Policy</span>
            </h2>
            <p className="text-xs text-slate-400 mt-1">
              Public broadcaster-authored policy (<code className="font-mono text-slate-300">moq_social</code>). Realtime chat timeouts remain deferred to Phase 7.
            </p>
          </div>

          <div className="space-y-2">
            <p className="text-xs font-medium text-slate-200 flex items-center gap-1.5">
              <UserCog className="w-3.5 h-3.5 text-blue-400" aria-hidden="true" />
              <span>Assigned Moderators ({moderators.length})</span>
            </p>
            {moderators.length === 0 ? (
              <p className="text-xs text-slate-400">No assigned moderators.</p>
            ) : (
              <ul className="space-y-1.5">
                {moderators.map((m) => (
                  <li
                    key={m.agentPubKey}
                    className="px-3 py-2 rounded-xl bg-[#0A0B0F] border border-white/[0.06] flex items-center justify-between text-xs"
                  >
                    <span className="text-white font-medium">{m.handle}</span>
                    <span className="font-mono text-[11px] text-slate-400 truncate max-w-[160px]">
                      {m.agentPubKey}
                    </span>
                  </li>
                ))}
              </ul>
            )}
          </div>

          <div className="space-y-2 pt-2 border-t border-white/[0.08]">
            <p className="text-xs font-medium text-slate-200 flex items-center gap-1.5">
              <Ban className="w-3.5 h-3.5 text-red-400" aria-hidden="true" />
              <span>Durable Channel Bans ({bans.length})</span>
            </p>
            {bans.length === 0 ? (
              <p className="text-xs text-slate-400">No banned peers.</p>
            ) : (
              <ul className="space-y-1.5">
                {bans.map((b) => (
                  <li
                    key={b.id}
                    className="px-3 py-2 rounded-xl bg-[#0A0B0F] border border-red-500/20 flex items-center justify-between text-xs"
                  >
                    <span className="text-red-200 font-medium">{b.targetHandle}</span>
                    <span className="font-mono text-[11px] text-slate-400 truncate max-w-[160px]">
                      {b.targetAgentKey}
                    </span>
                  </li>
                ))}
              </ul>
            )}
          </div>

          {rules.length > 0 && (
            <div className="space-y-1.5 pt-2 border-t border-white/[0.08]">
              <p className="text-xs font-medium text-slate-200">Channel Guidelines</p>
              <ul className="list-disc pl-4 space-y-1 text-xs text-slate-300">
                {rules.map((r, i) => (
                  <li key={i}>{r}</li>
                ))}
              </ul>
            </div>
          )}
        </section>
      </div>
    </div>
  );
};
