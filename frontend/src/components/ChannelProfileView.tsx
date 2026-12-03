import React, { useState } from 'react';
import {
  ArrowLeft,
  Calendar,
  Check,
  Copy,
  ExternalLink,
  Heart,
  Link2,
  Lock,
  Play,
  Radio,
  ShieldCheck,
  UserCog,
  Users,
} from 'lucide-react';
import {
  SocialPlaneState,
  StreamChannel,
  buildChannelShareReference,
} from '../engine/socialPlane';
import { RuntimeBackendMode } from '../services/backendContracts';
import { ChannelAvatar } from './ChannelAvatar';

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
  backendMode,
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
  const schedule = channel.profile.upcomingSchedule ?? [];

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
    <div className="space-y-6">
      {/* Sub-navigation bar */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3 min-w-0">
          <button
            type="button"
            onClick={onBackToHome}
            className="inline-flex items-center gap-1.5 text-xs font-medium text-slate-300 hover:text-white transition-colors whitespace-nowrap cursor-pointer"
          >
            <ArrowLeft className="w-3.5 h-3.5" aria-hidden="true" />
            <span>Back to Home</span>
          </button>
          <span aria-hidden="true" className="text-slate-600">
            /
          </span>
          <span className="font-mono text-xs text-slate-400 truncate">
            {shareRef.profilePath.slice(0, 28)}…
          </span>
        </div>

        <div className="flex flex-wrap items-center gap-2 shrink-0">
          <button
            type="button"
            onClick={() => handleCopy('uri')}
            data-testid="copy-channel-uri-btn"
            className="inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium text-slate-200 bg-[#121721] hover:bg-white/[0.08] border border-white/10 rounded-lg transition-colors cursor-pointer"
          >
            {copiedRef === 'uri' ? (
              <Check className="w-3.5 h-3.5 text-emerald-400" aria-hidden="true" />
            ) : (
              <Copy className="w-3.5 h-3.5 text-slate-400" aria-hidden="true" />
            )}
            <span>
              {copiedRef === 'uri' ? 'Copied URI' : 'Copy holochain-moq:// URI'}
            </span>
          </button>
          <button
            type="button"
            onClick={() => handleCopy('url')}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium text-slate-200 bg-[#121721] hover:bg-white/[0.08] border border-white/10 rounded-lg transition-colors cursor-pointer"
          >
            {copiedRef === 'url' ? (
              <Check className="w-3.5 h-3.5 text-emerald-400" aria-hidden="true" />
            ) : (
              <Link2 className="w-3.5 h-3.5 text-slate-400" aria-hidden="true" />
            )}
            <span>{copiedRef === 'url' ? 'Copied Link' : 'Share Link'}</span>
          </button>
        </div>
      </div>

      {/* Channel Banner & Identity Card */}
      <section className="bg-[#121721] border border-white/10 rounded-xl overflow-hidden">
        <div
          className="h-32 sm:h-40 w-full relative flex items-end px-6 pb-4"
          style={{
            background: `linear-gradient(120deg, ${
              channel.profile.bannerAccent ?? channel.profile.avatarAccent
            } 0%, #0E1422 72%, #0B0E14 100%)`,
          }}
        >
          <div className="flex flex-wrap items-center justify-between gap-3 w-full">
            <p className="text-xs font-mono text-white/85 bg-black/40 px-2.5 py-1 rounded backdrop-blur-xs">
              {channel.profile.bannerTagline ??
                'Holochain 0.7 Durable Social Profile · MoQ Realtime Media'}
            </p>
            <span
              className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded font-mono text-[11px] font-semibold ${
                isLive
                  ? 'bg-red-600 text-white'
                  : 'bg-slate-900/90 text-slate-300 border border-white/15'
              }`}
            >
              {isLive ? 'LIVE NOW' : channel.status.toUpperCase()}
            </span>
          </div>
        </div>

        <div className="p-6 flex flex-col lg:flex-row lg:items-start justify-between gap-6">
          <div className="flex items-start gap-4 min-w-0">
            <ChannelAvatar
              profile={channel.profile}
              size="lg"
              liveRing={isLive}
            />
            <div className="min-w-0 space-y-2">
              <div className="flex flex-wrap items-center gap-2.5">
                <h1 className="font-display text-2xl font-bold text-white tracking-tight">
                  {channel.profile.displayName}
                </h1>
                <span className="font-mono text-xs text-slate-400">
                  @{channel.profile.handle}
                </span>
              </div>
              <p className="text-sm text-slate-300 leading-relaxed max-w-2xl">
                {channel.profile.bio}
              </p>
              <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-slate-400 font-mono tabular-nums pt-1">
                <span>{channel.followerCount} followers</span>
                <span aria-hidden="true">·</span>
                <span>Category: {channel.category}</span>
                <span aria-hidden="true">·</span>
                <span className="truncate max-w-xs" title={channel.agentPubKey}>
                  Agent: {channel.agentPubKey.slice(0, 18)}…
                </span>
              </div>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-2.5 shrink-0">
            <button
              type="button"
              onClick={() => onToggleFollow(channel.agentPubKey)}
              aria-pressed={isFollowing}
              className={`inline-flex items-center gap-2 px-4 py-2 text-xs font-medium rounded-lg transition-colors whitespace-nowrap cursor-pointer ${
                isFollowing
                  ? 'bg-white/[0.08] text-slate-100 border border-white/15 hover:bg-white/[0.14]'
                  : 'bg-blue-600 hover:bg-blue-500 text-white'
              }`}
            >
              {isFollowing ? (
                <Check className="w-3.5 h-3.5 text-emerald-400" aria-hidden="true" />
              ) : (
                <Heart className="w-3.5 h-3.5" aria-hidden="true" />
              )}
              <span>{isFollowing ? 'Following' : 'Follow Channel'}</span>
            </button>

            {isLive && (
              <button
                type="button"
                onClick={() => onWatchChannel(channel.agentPubKey)}
                className="inline-flex items-center gap-2 px-4 py-2 text-xs font-semibold text-white bg-emerald-600 hover:bg-emerald-500 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
              >
                <Play className="w-3.5 h-3.5 fill-current" aria-hidden="true" />
                <span>Watch Broadcast</span>
              </button>
            )}

            {channel.isLocalBroadcaster && (
              <>
                <button
                  type="button"
                  onClick={onEditOwnProfile}
                  className="inline-flex items-center gap-1.5 px-3.5 py-2 text-xs font-medium text-slate-200 bg-[#0B0E14] hover:bg-white/[0.08] border border-white/15 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
                >
                  <UserCog className="w-3.5 h-3.5" aria-hidden="true" />
                  <span>Edit Profile</span>
                </button>
                <button
                  type="button"
                  onClick={onOpenStudio}
                  className="inline-flex items-center gap-1.5 px-3.5 py-2 text-xs font-medium text-blue-300 bg-blue-500/10 hover:bg-blue-500/20 border border-blue-500/25 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
                >
                  <Radio className="w-3.5 h-3.5" aria-hidden="true" />
                  <span>Open Studio</span>
                </button>
              </>
            )}
          </div>
        </div>
      </section>

      {/* Two-column Profile Body */}
      <div className="grid grid-cols-1 xl:grid-cols-12 gap-6 items-start">
        {/* Left Column (7 cols): Current Broadcast + Upcoming Schedule */}
        <div className="xl:col-span-7 space-y-6">
          {/* Current Broadcast Card */}
          <section className="bg-[#121721] border border-white/10 rounded-xl p-5 space-y-4">
            <div className="flex items-center justify-between gap-2">
              <h2 className="font-display text-base font-semibold text-white">
                {isLive ? 'Current Live Broadcast' : 'Last Broadcast Session'}
              </h2>
              <span className="font-mono text-[11px] text-slate-400">
                Durable Control Plane · StreamSession
              </span>
            </div>

            <div className="grid grid-cols-1 sm:grid-cols-12 gap-4 items-center">
              <button
                type="button"
                onClick={() => onWatchChannel(channel.agentPubKey)}
                className="sm:col-span-5 relative aspect-video rounded-lg overflow-hidden bg-[#090C11] cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500"
              >
                <img
                  src={channel.thumbnailUrl}
                  alt={`${channel.profile.displayName} current broadcast`}
                  className={`w-full h-full object-cover ${
                    isLive ? '' : 'grayscale opacity-50'
                  }`}
                />
                <span
                  className={`absolute top-2 left-2 px-2 py-0.5 rounded font-mono text-[10px] font-semibold ${
                    isLive
                      ? 'bg-red-600 text-white'
                      : 'bg-slate-900/90 text-slate-300'
                  }`}
                >
                  {isLive ? 'LIVE' : channel.status.toUpperCase()}
                </span>
              </button>

              <div className="sm:col-span-7 space-y-2">
                <h3 className="font-display text-sm font-semibold text-white leading-snug">
                  {channel.title}
                </h3>
                {channel.description && (
                  <p className="text-xs text-slate-400 leading-relaxed">
                    {channel.description}
                  </p>
                )}
                <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs font-mono text-slate-400 tabular-nums pt-1">
                  <span className="inline-flex items-center gap-1">
                    <Users className="w-3.5 h-3.5 text-slate-400" aria-hidden="true" />
                    {isLive ? `${channel.viewerCount} watching` : 'Offline'}
                  </span>
                  <span>·</span>
                  <span className="inline-flex items-center gap-1">
                    {channel.accessPolicy === 'Invite-Only' ? (
                      <Lock className="w-3 h-3 text-amber-300" aria-hidden="true" />
                    ) : (
                      <ShieldCheck className="w-3 h-3 text-emerald-400" aria-hidden="true" />
                    )}
                    {channel.accessPolicy}
                  </span>
                </div>
                <div className="pt-1">
                  <button
                    type="button"
                    onClick={() => onWatchChannel(channel.agentPubKey)}
                    className="inline-flex items-center gap-1.5 text-xs font-medium text-blue-400 hover:text-blue-300 cursor-pointer"
                  >
                    <span>
                      {isLive ? 'Open Watch Page →' : 'View Channel Stream Page →'}
                    </span>
                  </button>
                </div>
              </div>
            </div>
          </section>

          {/* Upcoming Schedule (Clearly marked Proposed Future Extension) */}
          <section className="bg-[#121721] border border-white/10 rounded-xl p-5 space-y-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <h2 className="font-display text-base font-semibold text-white flex items-center gap-2">
                <Calendar className="w-4 h-4 text-slate-400" aria-hidden="true" />
                <span>Upcoming Broadcast Schedule</span>
              </h2>
              <span className="font-mono text-[11px] text-amber-300">
                Proposed Future Extension
              </span>
            </div>

            {backendMode === 'real_backend' ? (
              <p className="text-xs text-slate-400 leading-relaxed">
                Upcoming schedules are a proposed Social DNA extension not yet committed by the baseline backend. Displayed as unavailable in Real Backend mode.
              </p>
            ) : schedule.length === 0 ? (
              <p className="text-xs text-slate-400">
                No upcoming broadcasts scheduled for this channel.
              </p>
            ) : (
              <ul className="divide-y divide-white/10 border border-white/10 rounded-lg bg-[#0B0E14]">
                {schedule.map((item) => (
                  <li
                    key={item.id}
                    className="p-3.5 flex flex-col sm:flex-row sm:items-center justify-between gap-2"
                  >
                    <div className="space-y-0.5">
                      <div className="text-xs font-medium text-slate-100">
                        {item.title}
                      </div>
                      <div className="text-[11px] text-slate-400">
                        {item.category} · {item.accessPolicy}
                      </div>
                    </div>
                    <span className="font-mono text-[11px] text-blue-300 shrink-0">
                      {item.scheduledForIso.replace('T', ' ').replace(':00Z', ' UTC')}
                    </span>
                  </li>
                ))}
              </ul>
            )}
          </section>
        </div>

        {/* Right Column (5 cols): Rules, Social Links, Moderation & Shareable Identity */}
        <div className="xl:col-span-5 space-y-6">
          {/* Durable Channel Rules */}
          <section className="bg-[#121721] border border-white/10 rounded-xl p-5 space-y-3">
            <div className="flex items-center justify-between gap-2">
              <h2 className="font-display text-sm font-semibold text-white">
                Channel Rules
              </h2>
              <span className="font-mono text-[11px] text-emerald-400">
                Durable Social Policy
              </span>
            </div>
            {rules.length === 0 ? (
              <p className="text-xs text-slate-400">
                No custom rules configured for this channel.
              </p>
            ) : (
              <ol className="space-y-2 text-xs text-slate-300 list-decimal list-inside">
                {rules.map((rule, idx) => (
                  <li key={idx} className="leading-relaxed">
                    {rule}
                  </li>
                ))}
              </ol>
            )}
          </section>

          {/* Moderation Governance Summary */}
          <section className="bg-[#121721] border border-white/10 rounded-xl p-5 space-y-3">
            <div className="flex items-center justify-between gap-2">
              <h2 className="font-display text-sm font-semibold text-white">
                Broadcaster-Controlled Moderation
              </h2>
              <ShieldCheck className="w-4 h-4 text-emerald-400" aria-hidden="true" />
            </div>
            <div className="grid grid-cols-2 gap-3 text-xs">
              <div className="bg-[#0B0E14] border border-white/10 rounded-lg p-3">
                <div className="text-slate-400 text-[11px]">Assigned Moderators</div>
                <div className="font-mono text-sm font-semibold text-white tabular-nums mt-0.5">
                  {moderators.length}
                </div>
              </div>
              <div className="bg-[#0B0E14] border border-white/10 rounded-lg p-3">
                <div className="text-slate-400 text-[11px]">Active Restrictions</div>
                <div className="font-mono text-sm font-semibold text-white tabular-nums mt-0.5">
                  {bans.length}
                </div>
              </div>
            </div>
            <p className="text-[11px] text-slate-400 leading-relaxed">
              Durable moderator assignments and channel bans are committed to the Social DNA by the broadcaster; temporary timeouts and message removals operate on the live session plane.
            </p>
          </section>

          {/* Social Links (Proposed Future Extension) */}
          <section className="bg-[#121721] border border-white/10 rounded-xl p-5 space-y-3">
            <div className="flex items-center justify-between gap-2">
              <h2 className="font-display text-sm font-semibold text-white">
                Channel Links
              </h2>
              <span className="font-mono text-[11px] text-amber-300">
                Proposed Future Extension
              </span>
            </div>
            {backendMode === 'real_backend' ? (
              <p className="text-xs text-slate-400">
                External social links are a proposed extension and are not queried in Real Backend mode until supported by the Social DNA schema.
              </p>
            ) : socialLinks.length === 0 ? (
              <p className="text-xs text-slate-400">No external links listed.</p>
            ) : (
              <ul className="space-y-2">
                {socialLinks.map((link) => (
                  <li key={`${link.label}-${link.url}`}>
                    <a
                      href={link.url}
                      target="_blank"
                      rel="noreferrer"
                      className="flex items-center justify-between gap-2 px-3 py-2 rounded-lg bg-[#0B0E14] border border-white/10 hover:border-blue-500/40 text-xs text-slate-200 hover:text-white transition-colors"
                    >
                      <span>{link.label}</span>
                      <ExternalLink className="w-3.5 h-3.5 text-slate-400 shrink-0" aria-hidden="true" />
                    </a>
                  </li>
                ))}
              </ul>
            )}
          </section>

          {/* Shareable Reference & TLS Fingerprint */}
          <section className="bg-[#121721] border border-white/10 rounded-xl p-5 space-y-2.5 text-xs">
            <div className="font-medium text-slate-200">
              Shareable Channel Reference
            </div>
            <div className="font-mono text-[11px] text-slate-300 break-all bg-[#0B0E14] border border-white/10 rounded-lg p-2.5">
              {shareRef.uri}
            </div>
            <div className="text-[11px] text-slate-400 pt-1">
              Pinned QUIC/TLS SHA-256:{' '}
              <span className="font-mono text-slate-300">
                {channel.certFingerprintSha256.slice(0, 29)}…
              </span>
            </div>
          </section>
        </div>
      </div>
    </div>
  );
};
