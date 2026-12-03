import React, { useMemo, useState } from 'react';
import {
  Clock,
  Lock,
  Radio,
  RefreshCw,
  Search,
  ShieldCheck,
  Users,
  Video,
} from 'lucide-react';
import {
  HEARTBEAT_TTL_MS,
  STREAM_CATEGORIES,
  SocialPlaneState,
  StreamCategory,
  StreamChannel,
  filterDirectoryChannels,
} from '../engine/socialPlane';
import { PipelineSnapshot } from '../engine/simulation';
import { ChannelAvatar } from './ChannelAvatar';

interface BrowseDirectoryViewProps {
  social: SocialPlaneState;
  pipeline: PipelineSnapshot;
  onOpenChannel: (agentPubKey: string) => void;
  onOpenStudio: () => void;
  onExpireStaleHeartbeats: () => void;
  onRefreshHeartbeats: () => void;
}

export const BrowseDirectoryView: React.FC<BrowseDirectoryViewProps> = ({
  social,
  pipeline,
  onOpenChannel,
  onOpenStudio,
  onExpireStaleHeartbeats,
  onRefreshHeartbeats,
}) => {
  const [selectedCategory, setSelectedCategory] = useState<StreamCategory>('All');
  const [searchQuery, setSearchQuery] = useState('');
  const [showOffline, setShowOffline] = useState(false);

  const followedChannels = useMemo(() => {
    const list = social.channels.filter((ch) =>
      social.followedChannelKeys.includes(ch.agentPubKey)
    );
    // Sort live channels first, then by viewers
    return [...list].sort((a, b) => {
      if (a.status === 'Active' && b.status !== 'Active') return -1;
      if (a.status !== 'Active' && b.status === 'Active') return 1;
      return b.viewerCount - a.viewerCount;
    });
  }, [social.channels, social.followedChannelKeys]);

  const filteredChannels = useMemo(
    () =>
      filterDirectoryChannels(social.channels, {
        category: selectedCategory,
        query: searchQuery,
        includeOffline: showOffline,
      }),
    [social.channels, selectedCategory, searchQuery, showOffline]
  );

  const liveCount = social.channels.filter((c) => c.status === 'Active').length;
  const offlineCount = social.channels.length - liveCount;
  const localChannel = social.channels.find((c) => c.isLocalBroadcaster);

  return (
    <div className="flex flex-col lg:flex-row gap-6 items-start">
      {/* Left Following Sidebar */}
      <aside
        aria-label="Followed channels sidebar"
        className="w-full lg:w-[260px] shrink-0 bg-[#121721] border border-white/10 rounded-xl p-4 space-y-5"
      >
        <div className="flex items-center justify-between">
          <h2 className="font-display text-sm font-semibold text-slate-100">
            Following
          </h2>
          <span className="font-mono text-xs text-slate-400 tabular-nums">
            {followedChannels.filter((c) => c.status === 'Active').length} live
          </span>
        </div>

        {followedChannels.length === 0 ? (
          <p className="text-xs text-slate-400 leading-relaxed">
            You aren&apos;t following any channels yet. Open a stream and click Follow to create an{' '}
            <code className="font-mono text-slate-300">AgentToChannel</code> link.
          </p>
        ) : (
          <ul className="space-y-1.5">
            {followedChannels.map((ch) => {
              const isLive = ch.status === 'Active';
              return (
                <li key={ch.agentPubKey}>
                  <button
                    type="button"
                    onClick={() => onOpenChannel(ch.agentPubKey)}
                    className="w-full flex items-center gap-2.5 px-2.5 py-2 rounded-lg text-left hover:bg-white/[0.06] transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500 cursor-pointer"
                  >
                    <ChannelAvatar
                      profile={ch.profile}
                      size="xs"
                      liveRing={isLive}
                    />
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center justify-between gap-2">
                        <span className="text-xs font-medium text-slate-100 truncate">
                          {ch.profile.displayName}
                        </span>
                        {isLive ? (
                          <span className="font-mono text-[11px] text-red-400 tabular-nums shrink-0">
                            {ch.viewerCount}
                          </span>
                        ) : (
                          <span className="font-mono text-[11px] text-slate-500 shrink-0">
                            {ch.status}
                          </span>
                        )}
                      </div>
                      <div className="text-[11px] text-slate-400 truncate">
                        {ch.category}
                      </div>
                    </div>
                  </button>
                </li>
              );
            })}
          </ul>
        )}

        {/* Presence Heartbeat Lifecycle Controls */}
        <div className="pt-4 border-t border-white/10 space-y-3">
          <div className="flex items-center justify-between">
            <span className="text-xs font-medium text-slate-200">
              Presence Heartbeats
            </span>
            <span className="font-mono text-[11px] text-slate-400 tabular-nums">
              TTL {HEARTBEAT_TTL_MS / 1000}s
            </span>
          </div>
          <p className="text-[11px] text-slate-400 leading-relaxed">
            Streams transition <code className="font-mono text-slate-300">Active → Ended</code> on stop or expire automatically if heartbeats lapse.
          </p>
          <div className="grid grid-cols-2 gap-2">
            <button
              type="button"
              onClick={onExpireStaleHeartbeats}
              className="inline-flex items-center justify-center gap-1.5 px-2.5 py-1.5 text-xs font-medium text-amber-200 bg-amber-500/10 hover:bg-amber-500/20 border border-amber-500/25 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
            >
              <Clock className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
              <span>Expire Stale</span>
            </button>
            <button
              type="button"
              onClick={onRefreshHeartbeats}
              className="inline-flex items-center justify-center gap-1.5 px-2.5 py-1.5 text-xs font-medium text-slate-200 bg-white/[0.06] hover:bg-white/[0.11] border border-white/10 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
            >
              <RefreshCw className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
              <span>Heartbeat</span>
            </button>
          </div>
        </div>

        {/* Dual-Plane Boundary Proof */}
        <div className="pt-4 border-t border-white/10 space-y-2 text-xs">
          <div className="text-slate-300 font-medium">Dual-Plane Invariants</div>
          <div className="flex items-center justify-between font-mono text-[11px] tabular-nums">
            <span className="text-slate-400">DHT Media Calls</span>
            <span className="text-emerald-400 font-semibold">
              {pipeline.holochainFrameCalls}
            </span>
          </div>
          <div className="flex items-center justify-between font-mono text-[11px] tabular-nums">
            <span className="text-slate-400">DHT Chat Writes</span>
            <span className="text-emerald-400 font-semibold">
              {social.dhtChatWrites}
            </span>
          </div>
          <div className="flex items-center justify-between font-mono text-[11px] tabular-nums">
            <span className="text-slate-400">P2P Chat Signals</span>
            <span className="text-slate-200">{social.remoteSignalsDelivered}</span>
          </div>
          <div className="flex items-center justify-between font-mono text-[11px] tabular-nums">
            <span className="text-slate-400">Control Ops (DHT)</span>
            <span className="text-slate-200">{social.holochainControlOps}</span>
          </div>
        </div>
      </aside>

      {/* Main Directory Canvas */}
      <div className="flex-1 min-w-0 space-y-6">
        {/* Directory Header & Search */}
        <section className="flex flex-col md:flex-row md:items-end justify-between gap-4 pb-5 border-b border-white/10">
          <div className="space-y-1.5 max-w-2xl">
            <p className="text-xs font-medium text-blue-400">
              Decentralized Live Directory · Holochain 0.7 Control Plane + MoQ Media Plane
            </p>
            <h1 className="font-display text-2xl sm:text-3xl font-bold tracking-tight text-white text-balance">
              Live P2P Channels
            </h1>
            <p className="text-sm text-slate-400 leading-relaxed">
              Every channel publishes signed identity, TLS SHA-256 pins, and CapGrant policies on Holochain while streaming AV1 + Opus directly over QUIC.
            </p>
          </div>

          <div className="flex flex-wrap items-center gap-3 shrink-0">
            <button
              type="button"
              onClick={onOpenStudio}
              className="inline-flex items-center gap-2 px-4 py-2 text-sm font-medium text-white bg-blue-600 hover:bg-blue-500 rounded-lg transition-colors whitespace-nowrap shrink-0 cursor-pointer"
            >
              <Radio className="w-4 h-4" aria-hidden="true" />
              <span>
                {localChannel?.status === 'Active'
                  ? 'Broadcaster Studio (Live)'
                  : 'Go Live in Studio'}
              </span>
            </button>
          </div>
        </section>

        {/* Search & Category Filter Row */}
        <section className="space-y-4">
          <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3">
            <div className="relative flex-1 max-w-md">
              <Search
                className="w-4 h-4 text-slate-400 absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none"
                aria-hidden="true"
              />
              <label htmlFor="directory-search" className="sr-only">
                Search live channels, topics, or tags
              </label>
              <input
                id="directory-search"
                type="search"
                value={searchQuery}
                onChange={(e) => setSearchQuery(e.target.value)}
                placeholder="Search channels, handles, or tags..."
                className="w-full pl-9 pr-3 py-2 text-sm bg-[#121721] border border-white/10 rounded-lg text-slate-100 placeholder:text-slate-500 focus:outline-none focus:ring-2 focus:ring-blue-500 focus:border-blue-500"
              />
            </div>

            <div className="flex items-center gap-4 text-xs text-slate-400">
              <span className="font-mono tabular-nums">
                {liveCount} live · {offlineCount} offline
              </span>
              <label className="inline-flex items-center gap-2 text-slate-300 cursor-pointer whitespace-nowrap">
                <input
                  type="checkbox"
                  checked={showOffline}
                  onChange={(e) => setShowOffline(e.target.checked)}
                  className="h-3.5 w-3.5 rounded border-slate-600 bg-slate-900 text-blue-600"
                />
                <span>Show Ended / Expired</span>
              </label>
            </div>
          </div>

          {/* Interactive Category Filter Buttons */}
          <div
            role="group"
            aria-label="Filter channels by category"
            className="flex flex-wrap items-center gap-1.5"
          >
            {STREAM_CATEGORIES.map((category) => {
              const active = selectedCategory === category;
              return (
                <button
                  key={category}
                  type="button"
                  onClick={() => setSelectedCategory(category)}
                  aria-pressed={active}
                  className={`px-3 py-1.5 text-xs font-medium rounded-lg transition-colors whitespace-nowrap shrink-0 cursor-pointer ${
                    active
                      ? 'bg-blue-600 text-white'
                      : 'bg-[#121721] text-slate-300 border border-white/10 hover:bg-white/[0.08] hover:text-white'
                  }`}
                >
                  {category}
                </button>
              );
            })}
          </div>
        </section>

        {/* Live Stream Grid */}
        {filteredChannels.length === 0 ? (
          <section className="bg-[#121721] border border-white/10 rounded-xl p-10 text-center space-y-3">
            <Video className="w-8 h-8 text-slate-500 mx-auto" aria-hidden="true" />
            <h2 className="font-display text-base font-semibold text-slate-100">
              No channels match your current filter
            </h2>
            <p className="text-sm text-slate-400 max-w-md mx-auto">
              Clear your search query, enable Ended / Expired streams, or refresh peer presence heartbeats to discover active broadcasts.
            </p>
            <div className="flex items-center justify-center gap-3 pt-1">
              <button
                type="button"
                onClick={() => {
                  setSelectedCategory('All');
                  setSearchQuery('');
                  setShowOffline(true);
                }}
                className="px-4 py-2 text-xs font-medium text-white bg-blue-600 hover:bg-blue-500 rounded-lg transition-colors cursor-pointer"
              >
                Reset Filters
              </button>
              <button
                type="button"
                onClick={onRefreshHeartbeats}
                className="px-4 py-2 text-xs font-medium text-slate-200 bg-white/[0.06] hover:bg-white/[0.12] border border-white/10 rounded-lg transition-colors cursor-pointer"
              >
                Refresh Heartbeats
              </button>
            </div>
          </section>
        ) : (
          <section
            aria-label="Live stream grid"
            className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-5"
          >
            {filteredChannels.map((ch) => (
              <StreamDirectoryCard
                key={ch.agentPubKey}
                channel={ch}
                isUnlocked={
                  ch.accessPolicy === 'Public' ||
                  social.unlockedChannelKeys.includes(ch.agentPubKey)
                }
                activeRendition={
                  ch.isLocalBroadcaster ? pipeline.activeRendition : 'video-720p'
                }
                onSelect={() => onOpenChannel(ch.agentPubKey)}
              />
            ))}
          </section>
        )}
      </div>
    </div>
  );
};

interface StreamDirectoryCardProps {
  channel: StreamChannel;
  isUnlocked: boolean;
  activeRendition: string;
  onSelect: () => void;
}

const StreamDirectoryCard: React.FC<StreamDirectoryCardProps> = ({
  channel,
  isUnlocked,
  activeRendition,
  onSelect,
}) => {
  const [thumbErr, setThumbErr] = useState(false);
  const isLive = channel.status === 'Active';

  return (
    <article className="group bg-[#121721] border border-white/10 hover:border-blue-500/50 rounded-xl overflow-hidden transition-colors flex flex-col">
      <button
        type="button"
        onClick={onSelect}
        aria-label={`Watch ${channel.profile.displayName}: ${channel.title}`}
        className="text-left flex flex-col flex-1 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500 cursor-pointer"
      >
        {/* 16:9 Stream Preview Thumbnail */}
        <div className="relative aspect-video w-full bg-[#090C11] overflow-hidden">
          {!thumbErr ? (
            <img
              src={channel.thumbnailUrl}
              alt={`${channel.profile.displayName} live stream preview`}
              referrerPolicy="no-referrer"
              onError={() => setThumbErr(true)}
              className={`w-full h-full object-cover transition-transform duration-300 group-hover:scale-[1.02] ${
                isLive ? '' : 'grayscale opacity-50'
              }`}
            />
          ) : (
            <div className="w-full h-full flex items-center justify-center bg-gradient-to-br from-slate-800 to-slate-950 text-slate-400 text-xs font-mono">
              {channel.category}
            </div>
          )}

          {/* Measured contrast scrim at bottom & top */}
          <div
            aria-hidden="true"
            className="absolute inset-0 bg-gradient-to-t from-black/80 via-black/15 to-black/30"
          />

          {/* Top status readout */}
          <div className="absolute top-2.5 left-2.5 right-2.5 flex items-center justify-between gap-2">
            {isLive ? (
              <span className="inline-flex items-center gap-1.5 px-2 py-0.5 rounded bg-red-600 text-white font-mono text-[11px] font-semibold tracking-wide">
                LIVE
              </span>
            ) : (
              <span className="inline-flex items-center px-2 py-0.5 rounded bg-slate-900/90 text-slate-300 border border-white/15 font-mono text-[11px] font-medium">
                {channel.status.toUpperCase()}
              </span>
            )}

            {channel.accessPolicy === 'Invite-Only' && (
              <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded bg-slate-950/90 text-amber-300 border border-amber-400/30 font-mono text-[11px]">
                <Lock className="w-3 h-3" aria-hidden="true" />
                <span>{isUnlocked ? 'Unlocked' : 'Invite-Only'}</span>
              </span>
            )}
          </div>

          {/* Bottom live viewer & codec telemetry */}
          <div className="absolute bottom-2.5 left-2.5 right-2.5 flex items-center justify-between gap-2 text-xs font-mono tabular-nums text-white">
            <span className="inline-flex items-center gap-1.5 bg-black/70 px-2 py-0.5 rounded">
              <Users className="w-3.5 h-3.5 text-slate-300" aria-hidden="true" />
              <span>{isLive ? `${channel.viewerCount} viewers` : 'Offline'}</span>
            </span>
            <span className="inline-flex items-center gap-1 text-[11px] text-emerald-300 bg-black/70 px-2 py-0.5 rounded">
              <ShieldCheck className="w-3 h-3" aria-hidden="true" />
              <span>{activeRendition.replace('video-', '')} · Opus</span>
            </span>
          </div>
        </div>

        {/* Stream Metadata Body — Zero-Pill Typography */}
        <div className="p-4 flex items-start gap-3 flex-1">
          <ChannelAvatar profile={channel.profile} size="sm" liveRing={isLive} />
          <div className="min-w-0 flex-1 space-y-1">
            <h3 className="font-display text-sm font-semibold text-slate-100 group-hover:text-blue-400 transition-colors line-clamp-2 leading-snug">
              {channel.title}
            </h3>
            <div className="text-xs text-slate-300 truncate">
              {channel.profile.displayName}{' '}
              <span className="text-slate-500">@{channel.profile.handle}</span>
            </div>
            <div className="flex flex-wrap items-center gap-x-1.5 gap-y-0.5 text-[11px] text-slate-400 pt-0.5">
              <span className="text-slate-300 font-medium">{channel.category}</span>
              {channel.tags.slice(0, 3).map((tag) => (
                <React.Fragment key={tag}>
                  <span aria-hidden="true">·</span>
                  <span>{tag}</span>
                </React.Fragment>
              ))}
            </div>
          </div>
        </div>
      </button>
    </article>
  );
};
