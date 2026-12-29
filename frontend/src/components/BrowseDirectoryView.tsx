import React, { useEffect, useMemo, useState } from 'react';
import {
  Compass,
  Grid2x2,
  Heart,
  History,
  Play,
  Radio,
  RefreshCw,
  Search,
  SlidersHorizontal,
  Video,
  WifiOff,
} from 'lucide-react';
import {
  STREAM_CATEGORIES,
  SocialPlaneState,
  StreamCategory,
  StreamChannel,
  StreamQualityOption,
  filterDirectoryChannelsAdvanced,
} from '../engine/socialPlane';
import { StreamAccessPolicy } from '../engine/controlPlane';
import { PipelineSnapshot } from '../engine/simulation';
import {
  BackendHealthProbe,
  RuntimeBackendMode,
} from '../services/backendContracts';
import { ChannelAvatar } from './ChannelAvatar';
import { EmptyState } from './ui/EmptyState';
import { StreamGridSkeleton } from './ui/SkeletonCard';
import { AccessBadge, LiveBadge } from './ui/StatusBadge';
import { StreamCard } from './ui/StreamCard';

export type DirectoryUiSimulationState = 'ready' | 'loading' | 'offline' | 'error';
export type DiscoverySection = 'home' | 'following' | 'browse' | 'categories' | 'search';

interface BrowseDirectoryViewProps {
  section?: DiscoverySection;
  initialSearchQuery?: string;
  onSearchQueryChange?: (q: string) => void;
  social: SocialPlaneState;
  pipeline: PipelineSnapshot;
  backendMode: RuntimeBackendMode;
  healthProbe: BackendHealthProbe;
  onOpenChannel: (agentPubKey: string) => void;
  onOpenChannelProfile: (agentPubKey: string) => void;
  onOpenStudio: () => void;
  onOpenDiagnostics: () => void;
  onExpireStaleHeartbeats: () => void;
  onRefreshHeartbeats: () => void;
  onSwitchToSimulation: () => void;
}

export const BrowseDirectoryView: React.FC<BrowseDirectoryViewProps> = ({
  section = 'home',
  initialSearchQuery = '',
  onSearchQueryChange,
  social,
  pipeline,
  backendMode,
  healthProbe,
  onOpenChannel,
  onOpenChannelProfile,
  onOpenStudio,
  onOpenDiagnostics,
  onExpireStaleHeartbeats,
  onRefreshHeartbeats,
  onSwitchToSimulation,
}) => {
  const [selectedCategory, setSelectedCategory] = useState<StreamCategory>('All');
  const [searchQuery, setSearchQuery] = useState(initialSearchQuery);
  const [accessFilter, setAccessFilter] = useState<'all' | StreamAccessPolicy>('all');
  const [qualityFilter, setQualityFilter] = useState<'all' | StreamQualityOption>('all');
  const [showOffline, setShowOffline] = useState(false);
  const [simUiState, setSimUiState] = useState<DirectoryUiSimulationState>('ready');
  const [showFilters, setShowFilters] = useState(section === 'browse' || section === 'search');

  useEffect(() => {
    setSearchQuery(initialSearchQuery);
  }, [initialSearchQuery]);

  const handleQueryChange = (value: string) => {
    setSearchQuery(value);
    onSearchQueryChange?.(value);
  };

  const isRealBackendUnavailable =
    backendMode === 'real_backend' && !healthProbe.directoryDnaAvailable;

  const followedChannels = useMemo(() => {
    const list = social.channels.filter((ch) =>
      social.followedChannelKeys.includes(ch.agentPubKey)
    );
    return [...list].sort((a, b) => {
      if (a.status === 'Active' && b.status !== 'Active') return -1;
      if (a.status !== 'Active' && b.status === 'Active') return 1;
      return b.viewerCount - a.viewerCount;
    });
  }, [social.channels, social.followedChannelKeys]);

  const liveFollowedChannels = useMemo(
    () => followedChannels.filter((c) => c.status === 'Active'),
    [followedChannels]
  );

  const featuredChannel = useMemo<StreamChannel | null>(() => {
    const live = social.channels.filter((c) => c.status === 'Active');
    if (live.length === 0) return null;
    return [...live].sort((a, b) => b.viewerCount - a.viewerCount)[0];
  }, [social.channels]);

  const filteredChannels = useMemo(
    () =>
      filterDirectoryChannelsAdvanced(social.channels, {
        category: selectedCategory,
        query: searchQuery,
        accessFilter,
        qualityFilter,
        includeOffline: showOffline || section === 'search',
      }),
    [social.channels, selectedCategory, searchQuery, accessFilter, qualityFilter, showOffline, section]
  );

  const recentlyViewed = useMemo(() => {
    return social.recentlyViewedChannelKeys
      .map((k) => social.channels.find((c) => c.agentPubKey === k))
      .filter((c): c is StreamChannel => Boolean(c));
  }, [social.recentlyViewedChannelKeys, social.channels]);

  const categoryCounts = useMemo(() => {
    const counts = new Map<StreamCategory, { live: number; total: number }>();
    for (const cat of STREAM_CATEGORIES) {
      if (cat === 'All') continue;
      const inCat = social.channels.filter((c) => c.category === cat);
      counts.set(cat, {
        live: inCat.filter((c) => c.status === 'Active').length,
        total: inCat.length,
      });
    }
    return counts;
  }, [social.channels]);

  const renderChannelCard = (ch: StreamChannel) => {
    const isLive = ch.status === 'Active';
    const isPrivate = ch.accessPolicy !== 'Public';
    return (
      <StreamCard
        key={ch.agentPubKey}
        testId={`stream-card-${ch.profile.handle.replace(/^@/, '')}`}
        title={ch.title}
        channelName={ch.profile.displayName}
        channelHandle={ch.profile.handle}
        avatarUrl={ch.profile.avatarUrl}
        thumbnailUrl={ch.thumbnailUrl}
        isLive={isLive}
        isPrivate={isPrivate}
        category={ch.category}
        sourceLabel={ch.isLocalBroadcaster ? (pipeline.config.topology === 'moq_relay' ? 'MoQ Relay' : 'AV1 · MoQ') : 'AV1 · MoQ'}
        metaText={
          isLive
            ? `${ch.viewerCount.toLocaleString()} simulated viewers · ${ch.followerCount.toLocaleString()} followers`
            : `${ch.followerCount.toLocaleString()} followers · Offline`
        }
        tags={ch.tags}
        onWatch={() => onOpenChannel(ch.agentPubKey)}
        onOpenProfile={() => onOpenChannelProfile(ch.agentPubKey)}
      />
    );
  };

  if (isRealBackendUnavailable) {
    return (
      <EmptyState
        testId="directory-real-unavailable"
        tone="warning"
        icon={<WifiOff className="w-6 h-6" />}
        title="Backend Directory Unavailable"
        description={healthProbe.detail}
        primaryAction={{
          label: 'Open Diagnostics',
          onClick: onOpenDiagnostics,
        }}
        secondaryAction={{
          label: 'Switch to Simulation Mode',
          onClick: onSwitchToSimulation,
        }}
      />
    );
  }

  return (
    <div className="space-y-8">
      {/* HOME: Hero Featured Broadcast */}
      {section === 'home' && featuredChannel && simUiState === 'ready' && (
        <section
          aria-label="Featured live broadcast"
          className="relative rounded-2xl overflow-hidden bg-[#13161F] border border-white/[0.08] shadow-lg"
        >
          <div className="grid grid-cols-1 lg:grid-cols-12">
            {/* 16:9 Featured Stage */}
            <div className="lg:col-span-7 relative aspect-video lg:aspect-auto lg:min-h-[320px] bg-black">
              {featuredChannel.thumbnailUrl ? (
                <img
                  src={featuredChannel.thumbnailUrl}
                  alt=""
                  className="w-full h-full object-cover opacity-90"
                />
              ) : (
                <div className="w-full h-full bg-gradient-to-br from-[#1A1E2A] to-[#0A0B0F] flex items-center justify-center">
                  <Radio className="w-12 h-12 text-slate-500" aria-hidden="true" />
                </div>
              )}
              <div
                aria-hidden="true"
                className="absolute inset-0 bg-gradient-to-t from-black/80 via-black/20 to-transparent lg:bg-gradient-to-r lg:from-transparent lg:via-black/20 lg:to-[#13161F]"
              />
              <div className="absolute top-4 left-4 flex items-center gap-2">
                <LiveBadge size="md" />
                <AccessBadge isPrivate={featuredChannel.accessPolicy !== 'Public'} size="md" />
              </div>
            </div>

            {/* Hero Details & Single Primary CTA */}
            <div className="lg:col-span-5 p-6 sm:p-7 flex flex-col justify-between gap-5">
              <div className="space-y-3">
                <p className="text-xs font-semibold uppercase tracking-wider text-rose-400">
                  Featured Broadcast · {featuredChannel.category}
                </p>
                <h1 className="font-display text-2xl sm:text-3xl font-bold tracking-tight text-white text-balance leading-tight">
                  {featuredChannel.title}
                </h1>
                <p className="text-sm text-slate-300 leading-relaxed line-clamp-3">
                  {featuredChannel.description}
                </p>

                <button
                  type="button"
                  onClick={() => onOpenChannelProfile(featuredChannel.agentPubKey)}
                  className="pt-1 inline-flex items-center gap-3 text-left group cursor-pointer rounded-xl"
                >
                  <ChannelAvatar
                    displayName={featuredChannel.profile.displayName}
                    avatarUrl={featuredChannel.profile.avatarUrl}
                    size="md"
                  />
                  <div>
                    <span className="block text-sm font-semibold text-white group-hover:text-rose-200 transition-colors">
                      {featuredChannel.profile.displayName}
                    </span>
                    <span className="block text-xs text-slate-400">
                      {featuredChannel.profile.handle} · {featuredChannel.followerCount.toLocaleString()} followers
                    </span>
                  </div>
                </button>
              </div>

              <div className="flex flex-wrap items-center gap-3 pt-2">
                <button
                  type="button"
                  onClick={() => onOpenChannel(featuredChannel.agentPubKey)}
                  data-testid="hero-watch-cta"
                  className="min-h-[44px] px-6 py-2.5 rounded-xl bg-[#E11D48] hover:bg-[#BE123C] text-white text-sm font-semibold inline-flex items-center gap-2 transition-colors cursor-pointer shadow-sm"
                >
                  <Play className="w-4 h-4 fill-current" aria-hidden="true" />
                  <span>Watch Live</span>
                </button>
                <button
                  type="button"
                  onClick={onOpenStudio}
                  className="min-h-[44px] px-4 py-2.5 rounded-xl bg-white/[0.07] hover:bg-white/[0.12] text-slate-100 border border-white/12 text-sm font-medium inline-flex items-center gap-2 transition-colors cursor-pointer"
                >
                  <Video className="w-4 h-4" aria-hidden="true" />
                  <span>Start Broadcasting</span>
                </button>
              </div>
            </div>
          </div>
        </section>
      )}

      {/* SECTION HEADER for Following / Browse / Categories / Search */}
      {section !== 'home' && (
        <header className="flex flex-col sm:flex-row sm:items-end justify-between gap-4 pb-4 border-b border-white/[0.08]">
          <div className="space-y-1">
            <h1 className="font-display text-2xl sm:text-3xl font-bold tracking-tight text-white flex items-center gap-2.5">
              {section === 'following' && <Heart className="w-6 h-6 text-[#E11D48]" aria-hidden="true" />}
              {section === 'browse' && <Compass className="w-6 h-6 text-blue-400" aria-hidden="true" />}
              {section === 'categories' && <Grid2x2 className="w-6 h-6 text-blue-400" aria-hidden="true" />}
              {section === 'search' && <Search className="w-6 h-6 text-blue-400" aria-hidden="true" />}
              <span>
                {section === 'following' && 'Following'}
                {section === 'browse' && 'Browse Live Channels'}
                {section === 'categories' && 'Categories'}
                {section === 'search' && 'Search Broadcasts'}
              </span>
            </h1>
            <p className="text-sm text-slate-300">
              {section === 'following' && 'Live and offline broadcasts from creators you follow.'}
              {section === 'browse' && 'Discover live peer-to-peer streams across the Holochain MoQ network.'}
              {section === 'categories' && 'Explore broadcasts organised by topic and community.'}
              {section === 'search' && 'Find channels by title, creator name, handle, category, or tag.'}
            </p>
          </div>
          <button
            type="button"
            onClick={onOpenStudio}
            className="min-h-[44px] px-4 py-2 rounded-xl bg-[#E11D48] hover:bg-[#BE123C] text-white text-sm font-semibold inline-flex items-center gap-2 transition-colors cursor-pointer self-start sm:self-auto"
          >
            <Video className="w-4 h-4" aria-hidden="true" />
            <span>Go Live</span>
          </button>
        </header>
      )}

      {/* FOLLOWING SECTION (on Home as compact row, or full page on Following) */}
      {(section === 'home' || section === 'following') && (
        <section aria-label="Followed channels" className="space-y-4">
          <div className="flex items-center justify-between gap-3">
            <h2 className="font-display text-lg font-semibold text-white flex items-center gap-2">
              <Heart className="w-4 h-4 text-[#E11D48]" aria-hidden="true" />
              <span>
                {section === 'home'
                  ? `Followed Channels Live (${liveFollowedChannels.length})`
                  : `Your Followed Channels (${followedChannels.length})`}
              </span>
            </h2>
          </div>

          {section === 'following' ? (
            followedChannels.length === 0 ? (
              <EmptyState
                icon={<Heart className="w-6 h-6" />}
                title="You aren't following any channels yet"
                description="Follow broadcasters from any channel page to see their live streams here."
                primaryAction={{
                  label: 'Browse Live Channels',
                  onClick: () => setSelectedCategory('All'),
                }}
              />
            ) : (
              <div className="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-3 gap-5">
                {followedChannels.map(renderChannelCard)}
              </div>
            )
          ) : liveFollowedChannels.length > 0 ? (
            <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-4">
              {liveFollowedChannels.slice(0, 3).map((ch) => (
                <button
                  key={ch.agentPubKey}
                  type="button"
                  onClick={() => onOpenChannel(ch.agentPubKey)}
                  className="p-3.5 rounded-2xl bg-[#13161F] hover:bg-[#1A1E2A] border border-white/[0.08] hover:border-white/20 flex items-center gap-3 text-left transition-colors cursor-pointer"
                >
                  <ChannelAvatar
                    displayName={ch.profile.displayName}
                    avatarUrl={ch.profile.avatarUrl}
                    size="md"
                  />
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-2">
                      <span className="text-sm font-semibold text-white truncate">
                        {ch.profile.displayName}
                      </span>
                      <LiveBadge />
                    </div>
                    <p className="text-xs text-slate-300 truncate mt-0.5">{ch.title}</p>
                    <p className="text-[11px] text-slate-400 truncate mt-0.5">{ch.category}</p>
                  </div>
                </button>
              ))}
            </div>
          ) : null}
        </section>
      )}

      {/* CATEGORIES GRID */}
      {section === 'categories' && (
        <section aria-label="Broadcast categories" className="space-y-4">
          <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-4 gap-4">
            {STREAM_CATEGORIES.filter((c) => c !== 'All').map((cat) => {
              const info = categoryCounts.get(cat) ?? { live: 0, total: 0 };
              const active = selectedCategory === cat;
              return (
                <button
                  key={cat}
                  type="button"
                  onClick={() => setSelectedCategory(active ? 'All' : cat)}
                  aria-pressed={active}
                  className={`p-5 rounded-2xl border text-left transition-colors cursor-pointer ${
                    active
                      ? 'bg-blue-500/15 border-blue-500/45 text-white'
                      : 'bg-[#13161F] hover:bg-[#1A1E2A] border-white/[0.08] hover:border-white/20 text-slate-100'
                  }`}
                >
                  <div className="flex items-center justify-between gap-2 mb-3">
                    <span className="w-9 h-9 rounded-xl bg-white/[0.07] flex items-center justify-center text-blue-300">
                      <Grid2x2 className="w-4 h-4" aria-hidden="true" />
                    </span>
                    {info.live > 0 && <LiveBadge label={`${info.live} LIVE`} />}
                  </div>
                  <h2 className="font-display text-base font-semibold text-white">{cat}</h2>
                  <p className="text-xs text-slate-400 mt-1">
                    {info.live} live · {info.total} total channel{info.total === 1 ? '' : 's'}
                  </p>
                </button>
              );
            })}
          </div>
        </section>
      )}

      {/* SEARCH & FILTER BAR (for Home, Browse, Categories, Search) */}
      {section !== 'following' && (
        <section aria-label="Filter broadcasts" className="space-y-4">
          <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3">
            <h2 className="font-display text-lg font-semibold text-white">
              {section === 'home'
                ? 'Live Broadcasts'
                : selectedCategory === 'All'
                  ? `Showing ${filteredChannels.length} Channel${filteredChannels.length === 1 ? '' : 's'}`
                  : `${selectedCategory} (${filteredChannels.length})`}
            </h2>

            <div className="flex flex-wrap items-center gap-2">
              {(section === 'search' || section === 'browse') && (
                <div className="relative flex-1 sm:w-64">
                  <Search
                    className="w-4 h-4 text-slate-400 absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none"
                    aria-hidden="true"
                  />
                  <input
                    type="search"
                    value={searchQuery}
                    onChange={(e) => handleQueryChange(e.target.value)}
                    placeholder="Filter by title, handle, tag..."
                    aria-label="Filter broadcasts by title, handle, or tag"
                    className="w-full min-h-[40px] pl-9 pr-3 text-sm rounded-xl bg-[#13161F] border border-white/[0.12] text-white placeholder:text-slate-400"
                  />
                </div>
              )}

              <button
                type="button"
                onClick={() => setShowFilters((p) => !p)}
                aria-expanded={showFilters}
                className="min-h-[40px] px-3.5 rounded-xl bg-[#13161F] hover:bg-[#1A1E2A] border border-white/[0.12] text-xs font-medium text-slate-200 inline-flex items-center gap-2 transition-colors cursor-pointer"
              >
                <SlidersHorizontal className="w-3.5 h-3.5" aria-hidden="true" />
                <span>Filters</span>
              </button>
            </div>
          </div>

          {/* Category Chips */}
          <div
            role="tablist"
            aria-label="Filter by category"
            className="flex flex-wrap items-center gap-2"
          >
            {STREAM_CATEGORIES.map((cat) => {
              const active = selectedCategory === cat;
              return (
                <button
                  key={cat}
                  type="button"
                  role="tab"
                  aria-selected={active}
                  onClick={() => setSelectedCategory(cat)}
                  className={`min-h-[36px] px-3.5 py-1.5 rounded-full text-xs font-medium transition-colors cursor-pointer ${
                    active
                      ? 'bg-white text-[#0A0B0F] font-semibold'
                      : 'bg-[#13161F] text-slate-300 hover:bg-[#1A1E2A] hover:text-white border border-white/[0.08]'
                  }`}
                >
                  {cat}
                </button>
              );
            })}
          </div>

          {/* Expandable Access / Quality / Offline Filter Bar */}
          {showFilters && (
            <div className="p-4 rounded-2xl bg-[#13161F] border border-white/[0.08] flex flex-wrap items-center gap-4 text-xs">
              <label className="flex items-center gap-2 text-slate-300">
                <span>Access:</span>
                <select
                  value={accessFilter}
                  onChange={(e) => setAccessFilter(e.target.value as 'all' | StreamAccessPolicy)}
                  className="min-h-[36px] px-2.5 rounded-lg bg-[#0A0B0F] border border-white/[0.14] text-white"
                >
                  <option value="all">All Access</option>
                  <option value="Public">Public</option>
                  <option value="Invite-Only">Invite-only</option>
                </select>
              </label>

              <label className="flex items-center gap-2 text-slate-300">
                <span>Quality:</span>
                <select
                  value={qualityFilter}
                  onChange={(e) => setQualityFilter(e.target.value as 'all' | StreamQualityOption)}
                  className="min-h-[36px] px-2.5 rounded-lg bg-[#0A0B0F] border border-white/[0.14] text-white"
                >
                  <option value="all">Any Quality</option>
                  <option value="1080p">1080p</option>
                  <option value="720p">720p</option>
                  <option value="360p">360p</option>
                </select>
              </label>

              <label className="inline-flex items-center gap-2 text-slate-300 cursor-pointer min-h-[36px]">
                <input
                  type="checkbox"
                  checked={showOffline}
                  onChange={(e) => setShowOffline(e.target.checked)}
                  className="w-4 h-4 accent-[#E11D48] rounded"
                />
                <span>Include offline channels</span>
              </label>

              {backendMode === 'simulation' && (
                <div className="ml-auto flex flex-wrap items-center gap-2 pt-2 sm:pt-0 border-t sm:border-t-0 border-white/[0.06] w-full sm:w-auto">
                  <span className="text-[11px] text-slate-400">Preview state:</span>
                  {(['ready', 'loading', 'offline'] as const).map((st) => (
                    <button
                      key={st}
                      type="button"
                      onClick={() => setSimUiState(st)}
                      className={`px-2.5 py-1 rounded-md text-[11px] font-medium capitalize cursor-pointer ${
                        simUiState === st
                          ? 'bg-white/15 text-white'
                          : 'bg-white/[0.04] text-slate-400 hover:text-white'
                      }`}
                    >
                      {st}
                    </button>
                  ))}
                  <button
                    type="button"
                    onClick={onExpireStaleHeartbeats}
                    className="px-2.5 py-1 rounded-md text-[11px] text-amber-300 bg-amber-500/10 hover:bg-amber-500/20 cursor-pointer"
                  >
                    Expire Stale
                  </button>
                  <button
                    type="button"
                    onClick={onRefreshHeartbeats}
                    className="px-2.5 py-1 rounded-md text-[11px] text-emerald-300 bg-emerald-500/10 hover:bg-emerald-500/20 inline-flex items-center gap-1 cursor-pointer"
                  >
                    <RefreshCw className="w-3 h-3" aria-hidden="true" />
                    <span>Refresh</span>
                  </button>
                </div>
              )}
            </div>
          )}

          {/* Stream Grid / Loading Skeleton / Empty States */}
          {simUiState === 'loading' ? (
            <StreamGridSkeleton count={6} />
          ) : simUiState === 'offline' ? (
            <EmptyState
              tone="warning"
              icon={<WifiOff className="w-6 h-6" />}
              title="Directory Offline"
              description="Unable to reach the peer directory. Check your network connection or refresh directory heartbeats."
              primaryAction={{
                label: 'Reconnect Directory',
                onClick: () => {
                  onRefreshHeartbeats();
                  setSimUiState('ready');
                },
              }}
            />
          ) : filteredChannels.length === 0 ? (
            <EmptyState
              icon={<Search className="w-6 h-6" />}
              title="No matching broadcasts"
              description="Try clearing your search or category filters, or include offline channels."
              primaryAction={{
                label: 'Reset Filters',
                onClick: () => {
                  setSelectedCategory('All');
                  handleQueryChange('');
                  setAccessFilter('all');
                  setQualityFilter('all');
                  setShowOffline(false);
                },
              }}
            />
          ) : (
            <div className="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-3 gap-5">
              {filteredChannels.map(renderChannelCard)}
            </div>
          )}
        </section>
      )}

      {/* Recently Viewed (compact row on Home) */}
      {section === 'home' && recentlyViewed.length > 0 && (
        <section aria-label="Recently watched" className="space-y-3 pt-2">
          <h2 className="font-display text-base font-semibold text-white flex items-center gap-2">
            <History className="w-4 h-4 text-slate-400" aria-hidden="true" />
            <span>Recently Viewed</span>
          </h2>
          <div className="flex flex-wrap gap-2.5">
            {recentlyViewed.map((ch) => (
              <button
                key={ch.agentPubKey}
                type="button"
                onClick={() => onOpenChannel(ch.agentPubKey)}
                className="min-h-[44px] px-3.5 py-2 rounded-xl bg-[#13161F] hover:bg-[#1A1E2A] border border-white/[0.08] flex items-center gap-2.5 text-left transition-colors cursor-pointer"
              >
                <ChannelAvatar
                  displayName={ch.profile.displayName}
                  avatarUrl={ch.profile.avatarUrl}
                  size="sm"
                />
                <span className="text-xs font-medium text-slate-100">
                  {ch.profile.displayName}
                </span>
                {ch.status === 'Active' && (
                  <span className="w-2 h-2 rounded-full bg-[#E11D48]" aria-label="Live" />
                )}
              </button>
            ))}
          </div>
        </section>
      )}
    </div>
  );
};
