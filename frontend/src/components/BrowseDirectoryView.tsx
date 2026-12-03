import React, { useMemo, useState } from 'react';
import {
  AlertTriangle,
  Calendar,
  Clock,
  History,
  Lock,
  Radio,
  RefreshCw,
  Search,
  ShieldCheck,
  Sparkles,
  User,
  Users,
  Video,
  WifiOff,
} from 'lucide-react';
import {
  HEARTBEAT_TTL_MS,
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

export type DirectoryUiSimulationState = 'ready' | 'loading' | 'offline' | 'error';

interface BrowseDirectoryViewProps {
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
  const [searchQuery, setSearchQuery] = useState('');
  const [accessFilter, setAccessFilter] = useState<'all' | StreamAccessPolicy>('all');
  const [qualityFilter, setQualityFilter] = useState<'all' | StreamQualityOption>('all');
  const [showOffline, setShowOffline] = useState(false);
  const [simUiState, setSimUiState] = useState<DirectoryUiSimulationState>('ready');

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

  const featuredChannels = useMemo(
    () => social.channels.filter((c) => c.featured && c.status === 'Active'),
    [social.channels]
  );

  const recentlyViewedChannels = useMemo(
    () =>
      social.recentlyViewedChannelKeys
        .map((key) => social.channels.find((c) => c.agentPubKey === key))
        .filter((c): c is StreamChannel => Boolean(c)),
    [social.channels, social.recentlyViewedChannelKeys]
  );

  const upcomingBroadcasts = useMemo(() => {
    return social.channels
      .flatMap((ch) =>
        (ch.profile.upcomingSchedule ?? []).map((item) => ({
          ...item,
          channel: ch,
        }))
      )
      .sort((a, b) => a.scheduledForIso.localeCompare(b.scheduledForIso))
      .slice(0, 4);
  }, [social.channels]);

  const filteredChannels = useMemo(
    () =>
      filterDirectoryChannelsAdvanced(social.channels, {
        category: selectedCategory,
        query: searchQuery,
        includeOffline: showOffline,
        accessFilter,
        qualityFilter,
      }),
    [social.channels, selectedCategory, searchQuery, showOffline, accessFilter, qualityFilter]
  );

  const liveCount = social.channels.filter((c) => c.status === 'Active').length;
  const offlineCount = social.channels.length - liveCount;
  const localChannel = social.channels.find((c) => c.isLocalBroadcaster);

  const resetAllFilters = () => {
    setSelectedCategory('All');
    setSearchQuery('');
    setAccessFilter('all');
    setQualityFilter('all');
    setShowOffline(true);
  };

  return (
    <div className="flex flex-col-reverse lg:flex-row gap-6 items-start">
      {/* Left Sidebar: Following, Recently Viewed & Presence Lifecycle */}
      <aside
        aria-label="Followed channels and presence sidebar"
        className="w-full lg:w-[272px] shrink-0 bg-[#121721] border border-white/10 rounded-xl p-4 space-y-5"
      >
        {/* Followed Channels */}
        <div className="space-y-3">
          <div className="flex items-center justify-between">
            <h2 className="font-display text-sm font-semibold text-slate-100">
              Following
            </h2>
            <span className="font-mono text-xs text-slate-400 tabular-nums">
              {isRealBackendUnavailable ? '—' : `${liveFollowedChannels.length} live`}
            </span>
          </div>

          {isRealBackendUnavailable ? (
            <p className="text-xs text-slate-400 leading-relaxed">
              Social DNA unavailable in Real Backend mode. Follows cannot be loaded without a connected conductor.
            </p>
          ) : followedChannels.length === 0 ? (
            <p className="text-xs text-slate-400 leading-relaxed">
              You aren&apos;t following any channels yet. Open a channel profile or stream and click Follow to create a durable{' '}
              <code className="font-mono text-slate-300">AgentToChannel</code> link.
            </p>
          ) : (
            <ul className="space-y-1.5">
              {followedChannels.map((ch) => {
                const isLive = ch.status === 'Active';
                return (
                  <li key={ch.agentPubKey} className="flex items-center gap-1">
                    <button
                      type="button"
                      onClick={() => onOpenChannel(ch.agentPubKey)}
                      className="flex-1 min-w-0 flex items-center gap-2.5 px-2 py-2 rounded-lg text-left hover:bg-white/[0.06] transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500 cursor-pointer"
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
                    <button
                      type="button"
                      onClick={() => onOpenChannelProfile(ch.agentPubKey)}
                      aria-label={`View ${ch.profile.displayName} channel profile`}
                      title="Channel Profile"
                      className="p-1.5 rounded-lg text-slate-400 hover:text-white hover:bg-white/[0.08] shrink-0 cursor-pointer"
                    >
                      <User className="w-3.5 h-3.5" aria-hidden="true" />
                    </button>
                  </li>
                );
              })}
            </ul>
          )}
        </div>

        {/* Recently Viewed Channels (Browser-Local) */}
        <div className="pt-4 border-t border-white/10 space-y-2.5">
          <div className="flex items-center justify-between">
            <h2 className="text-xs font-medium text-slate-200 flex items-center gap-1.5">
              <History className="w-3.5 h-3.5 text-slate-400" aria-hidden="true" />
              <span>Recently Viewed</span>
            </h2>
            <span className="font-mono text-[10px] text-slate-500">
              Browser-local
            </span>
          </div>
          {recentlyViewedChannels.length === 0 ? (
            <p className="text-[11px] text-slate-500">
              Channels you watch appear here locally without any central tracking server.
            </p>
          ) : (
            <ul className="space-y-1">
              {recentlyViewedChannels.slice(0, 4).map((ch) => (
                <li key={ch.agentPubKey}>
                  <button
                    type="button"
                    onClick={() => onOpenChannelProfile(ch.agentPubKey)}
                    className="w-full flex items-center justify-between gap-2 px-2 py-1.5 rounded-md text-left hover:bg-white/[0.06] transition-colors text-xs cursor-pointer"
                  >
                    <span className="text-slate-200 truncate">
                      {ch.profile.displayName}
                    </span>
                    <span className="font-mono text-[10px] text-slate-500 shrink-0">
                      @{ch.profile.handle}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>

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
            Decentralized peer directory — no central recommendation engine. Streams expire automatically when heartbeats lapse.
          </p>
          <div className="grid grid-cols-2 gap-2">
            <button
              type="button"
              disabled={isRealBackendUnavailable}
              onClick={onExpireStaleHeartbeats}
              className="inline-flex items-center justify-center gap-1.5 px-2.5 py-1.5 text-xs font-medium text-amber-200 bg-amber-500/10 hover:bg-amber-500/20 border border-amber-500/25 rounded-lg transition-colors whitespace-nowrap disabled:opacity-40 cursor-pointer"
            >
              <Clock className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
              <span>Expire Stale</span>
            </button>
            <button
              type="button"
              disabled={isRealBackendUnavailable}
              onClick={onRefreshHeartbeats}
              className="inline-flex items-center justify-center gap-1.5 px-2.5 py-1.5 text-xs font-medium text-slate-200 bg-white/[0.06] hover:bg-white/[0.11] border border-white/10 rounded-lg transition-colors whitespace-nowrap disabled:opacity-40 cursor-pointer"
            >
              <RefreshCw className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
              <span>Heartbeat</span>
            </button>
          </div>
        </div>

        {/* Three-Plane Boundary Invariants */}
        <div className="pt-4 border-t border-white/10 space-y-2 text-xs">
          <div className="text-slate-300 font-medium">Three-Plane Invariants</div>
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
            <span className="text-slate-400">Data Source</span>
            <span className={backendMode === 'real_backend' ? 'text-amber-300' : 'text-blue-400'}>
              {backendMode === 'real_backend' ? 'Real Backend' : 'Simulated'}
            </span>
          </div>
        </div>
      </aside>

      {/* Main Personalized Home & Discovery Canvas */}
      <div className="flex-1 min-w-0 space-y-6">
        {/* Page Header */}
        <section className="flex flex-col md:flex-row md:items-end justify-between gap-4 pb-5 border-b border-white/10">
          <div className="space-y-1.5 max-w-2xl">
            <p className="text-xs font-medium text-blue-400">
              {backendMode === 'real_backend'
                ? 'Real Backend Mode · Holochain Directory Control Plane'
                : 'Simulation Mode · Decentralized Live Directory (Simulated Peer Data)'}
            </p>
            <h1 className="font-display text-2xl sm:text-3xl font-bold tracking-tight text-white text-balance">
              Home &amp; Discovery
            </h1>
            <p className="text-sm text-slate-400 leading-relaxed">
              Discover live broadcasts published directly via Holochain peer heartbeats and stream AV1 + Opus over QUIC with verified SHA-256 TLS pins.
            </p>
          </div>

          <div className="flex flex-wrap items-center gap-2.5 shrink-0">
            {localChannel && (
              <button
                type="button"
                onClick={() => onOpenChannelProfile(localChannel.agentPubKey)}
                className="inline-flex items-center gap-2 px-3.5 py-2 text-xs font-medium text-slate-200 bg-[#121721] hover:bg-white/[0.08] border border-white/10 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
              >
                <User className="w-3.5 h-3.5 text-slate-300" aria-hidden="true" />
                <span>My Channel</span>
              </button>
            )}
            <button
              type="button"
              onClick={onOpenStudio}
              className="inline-flex items-center gap-2 px-4 py-2 text-sm font-medium text-white bg-blue-600 hover:bg-blue-500 rounded-lg transition-colors whitespace-nowrap shrink-0 cursor-pointer"
            >
              <Radio className="w-4 h-4" aria-hidden="true" />
              <span>
                {localChannel?.status === 'Active'
                  ? 'Studio (Live)'
                  : 'Go Live in Studio'}
              </span>
            </button>
          </div>
        </section>

        {/* Strict Real-Backend Unavailable State (ZERO silent fallback to simulated broadcasts) */}
        {isRealBackendUnavailable ? (
          <section
            data-testid="real-backend-unavailable-banner"
            role="alert"
            className="bg-[#121721] border border-amber-500/35 rounded-xl p-8 space-y-4"
          >
            <div className="flex items-start gap-3">
              <AlertTriangle
                className="w-6 h-6 text-amber-400 shrink-0 mt-0.5"
                aria-hidden="true"
              />
              <div className="space-y-1.5">
                <h2 className="font-display text-lg font-semibold text-white">
                  Holochain Directory Backend Unavailable
                </h2>
                <p className="text-sm text-slate-300 leading-relaxed max-w-2xl">
                  {healthProbe.detail}
                </p>
                <p className="text-xs text-slate-400">
                  Real-backend mode never substitutes simulated broadcasts when the Rust/Holochain gateway is unreachable.
                </p>
              </div>
            </div>
            <div className="flex flex-wrap items-center gap-3 pt-1">
              <button
                type="button"
                onClick={onOpenDiagnostics}
                className="px-4 py-2 text-xs font-medium text-white bg-blue-600 hover:bg-blue-500 rounded-lg transition-colors cursor-pointer"
              >
                Inspect Backend Diagnostics
              </button>
              <button
                type="button"
                onClick={onSwitchToSimulation}
                className="px-4 py-2 text-xs font-medium text-slate-200 bg-white/[0.06] hover:bg-white/[0.12] border border-white/10 rounded-lg transition-colors cursor-pointer"
              >
                Switch Explicitly to Simulation Mode
              </button>
            </div>
          </section>
        ) : (
          <>
            {/* Simulation UI State Inspector Bar (testable loading / offline / error states) */}
            <div className="flex flex-wrap items-center justify-between gap-3 px-3.5 py-2.5 bg-[#121721] border border-white/10 rounded-lg text-xs">
              <span className="text-slate-400">
                Directory State Preview{' '}
                <span className="font-mono text-[11px] text-slate-500">
                  (Simulation Test Control)
                </span>
              </span>
              <div
                role="group"
                aria-label="Preview directory interface states"
                className="inline-flex items-center gap-1"
              >
                {(
                  [
                    { id: 'ready', label: 'Ready' },
                    { id: 'loading', label: 'Loading' },
                    { id: 'offline', label: 'Offline' },
                    { id: 'error', label: 'Error' },
                  ] as const
                ).map((st) => (
                  <button
                    key={st.id}
                    type="button"
                    onClick={() => setSimUiState(st.id)}
                    aria-pressed={simUiState === st.id}
                    data-testid={`dir-state-${st.id}`}
                    className={`px-2.5 py-1 rounded-md text-[11px] font-medium transition-colors cursor-pointer ${
                      simUiState === st.id
                        ? 'bg-blue-600 text-white'
                        : 'text-slate-400 hover:text-white hover:bg-white/[0.06]'
                    }`}
                  >
                    {st.label}
                  </button>
                ))}
              </div>
            </div>

            {simUiState === 'loading' ? (
              <section
                aria-label="Loading live broadcasts"
                data-testid="directory-loading-state"
                className="space-y-4"
              >
                <div className="text-xs font-mono text-slate-400">
                  Querying Holochain Directory DNA for active StreamSession entries…
                </div>
                <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-5">
                  {[1, 2, 3].map((n) => (
                    <div
                      key={n}
                      className="bg-[#121721] border border-white/10 rounded-xl overflow-hidden animate-pulse"
                    >
                      <div className="aspect-video bg-white/[0.05]" />
                      <div className="p-4 space-y-2.5">
                        <div className="h-4 bg-white/[0.08] rounded w-3/4" />
                        <div className="h-3 bg-white/[0.05] rounded w-1/2" />
                      </div>
                    </div>
                  ))}
                </div>
              </section>
            ) : simUiState === 'offline' ? (
              <section
                data-testid="directory-offline-state"
                role="status"
                className="bg-[#121721] border border-white/10 rounded-xl p-10 text-center space-y-3"
              >
                <WifiOff className="w-8 h-8 text-amber-400 mx-auto" aria-hidden="true" />
                <h2 className="font-display text-base font-semibold text-white">
                  Local Conductor Offline
                </h2>
                <p className="text-sm text-slate-400 max-w-md mx-auto">
                  Peer gossip and Directory DNA queries are paused while offline. Reconnect to refresh live StreamSession heartbeats.
                </p>
                <button
                  type="button"
                  onClick={() => {
                    setSimUiState('ready');
                    onRefreshHeartbeats();
                  }}
                  className="px-4 py-2 text-xs font-medium text-white bg-blue-600 hover:bg-blue-500 rounded-lg transition-colors cursor-pointer"
                >
                  Reconnect &amp; Refresh Heartbeats
                </button>
              </section>
            ) : simUiState === 'error' ? (
              <section
                data-testid="directory-error-state"
                role="alert"
                className="bg-[#121721] border border-red-500/30 rounded-xl p-10 text-center space-y-3"
              >
                <AlertTriangle className="w-8 h-8 text-red-400 mx-auto" aria-hidden="true" />
                <h2 className="font-display text-base font-semibold text-white">
                  Failed to Load Directory Entries
                </h2>
                <p className="text-sm text-slate-400 max-w-md mx-auto">
                  Directory DNA query timed out waiting for peer validation receipts. Retry or inspect conductor diagnostics.
                </p>
                <div className="flex items-center justify-center gap-3 pt-1">
                  <button
                    type="button"
                    onClick={() => setSimUiState('ready')}
                    className="px-4 py-2 text-xs font-medium text-white bg-blue-600 hover:bg-blue-500 rounded-lg transition-colors cursor-pointer"
                  >
                    Retry Directory Query
                  </button>
                  <button
                    type="button"
                    onClick={onOpenDiagnostics}
                    className="px-4 py-2 text-xs font-medium text-slate-200 bg-white/[0.06] hover:bg-white/[0.12] border border-white/10 rounded-lg transition-colors cursor-pointer"
                  >
                    Open Diagnostics
                  </button>
                </div>
              </section>
            ) : (
              <>
                {/* Featured Live Broadcasts (Clearly Labelled Simulated Data) */}
                {featuredChannels.length > 0 &&
                  selectedCategory === 'All' &&
                  !searchQuery &&
                  accessFilter === 'all' &&
                  qualityFilter === 'all' && (
                    <section aria-label="Featured live broadcasts" className="space-y-3">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <h2 className="font-display text-sm font-semibold text-white flex items-center gap-2">
                          <Sparkles className="w-4 h-4 text-blue-400" aria-hidden="true" />
                          <span>Featured Live Broadcasts</span>
                        </h2>
                        <span className="font-mono text-[11px] text-amber-300">
                          Simulated Featured Data · No central recommendation server
                        </span>
                      </div>
                      <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                        {featuredChannels.map((ch) => (
                          <div
                            key={ch.agentPubKey}
                            className="bg-[#121721] border border-blue-500/25 hover:border-blue-400/50 rounded-xl p-4 flex flex-col sm:flex-row gap-4 transition-colors"
                          >
                            <button
                              type="button"
                              onClick={() => onOpenChannel(ch.agentPubKey)}
                              className="relative sm:w-44 aspect-video shrink-0 rounded-lg overflow-hidden bg-[#090C11] cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500"
                            >
                              <img
                                src={ch.thumbnailUrl}
                                alt={`${ch.profile.displayName} featured stream`}
                                className="w-full h-full object-cover"
                              />
                              <span className="absolute top-2 left-2 px-1.5 py-0.5 rounded bg-red-600 text-white font-mono text-[10px] font-semibold">
                                LIVE
                              </span>
                            </button>
                            <div className="min-w-0 flex-1 flex flex-col justify-between gap-2">
                              <div className="space-y-1">
                                <button
                                  type="button"
                                  onClick={() => onOpenChannel(ch.agentPubKey)}
                                  className="text-left font-display text-sm font-semibold text-white hover:text-blue-400 transition-colors line-clamp-2 cursor-pointer"
                                >
                                  {ch.title}
                                </button>
                                <div className="flex items-center gap-2 text-xs text-slate-400">
                                  <button
                                    type="button"
                                    onClick={() => onOpenChannelProfile(ch.agentPubKey)}
                                    className="text-slate-200 hover:text-blue-400 font-medium cursor-pointer"
                                  >
                                    {ch.profile.displayName}
                                  </button>
                                  <span aria-hidden="true">·</span>
                                  <span>{ch.category}</span>
                                </div>
                              </div>
                              <div className="flex items-center justify-between gap-2 text-xs font-mono text-slate-400 tabular-nums">
                                <span>{ch.viewerCount} viewers</span>
                                <button
                                  type="button"
                                  onClick={() => onOpenChannel(ch.agentPubKey)}
                                  className="text-blue-400 hover:text-blue-300 font-sans font-medium cursor-pointer"
                                >
                                  Watch Stream →
                                </button>
                              </div>
                            </div>
                          </div>
                        ))}
                      </div>
                    </section>
                  )}

                {/* Search, Access Policy, Quality & Category Filter Controls */}
                <section aria-label="Search and filter broadcasts" className="space-y-4">
                  <div className="flex flex-col xl:flex-row xl:items-center justify-between gap-3">
                    <div className="relative flex-1 max-w-md">
                      <Search
                        className="w-4 h-4 text-slate-400 absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none"
                        aria-hidden="true"
                      />
                      <label htmlFor="directory-search" className="sr-only">
                        Search channels, stream titles, categories, or tags
                      </label>
                      <input
                        id="directory-search"
                        type="search"
                        value={searchQuery}
                        onChange={(e) => setSearchQuery(e.target.value)}
                        placeholder="Search channels, titles, categories, or tags..."
                        className="w-full pl-9 pr-3 py-2 text-sm bg-[#121721] border border-white/10 rounded-lg text-slate-100 placeholder:text-slate-500 focus:outline-none focus:ring-2 focus:ring-blue-500 focus:border-blue-500"
                      />
                    </div>

                    <div className="flex flex-wrap items-center gap-2.5 text-xs">
                      <label htmlFor="filter-access-policy" className="sr-only">
                        Filter by public or invite-only access
                      </label>
                      <select
                        id="filter-access-policy"
                        value={accessFilter}
                        onChange={(e) =>
                          setAccessFilter(e.target.value as 'all' | StreamAccessPolicy)
                        }
                        className="px-2.5 py-2 bg-[#121721] border border-white/10 rounded-lg text-slate-200 focus:outline-none focus:ring-2 focus:ring-blue-500 cursor-pointer"
                      >
                        <option value="all">All Access</option>
                        <option value="Public">Public Only</option>
                        <option value="Invite-Only">Invite-Only</option>
                      </select>

                      <label htmlFor="filter-stream-quality" className="sr-only">
                        Filter by available stream quality
                      </label>
                      <select
                        id="filter-stream-quality"
                        value={qualityFilter}
                        onChange={(e) =>
                          setQualityFilter(e.target.value as 'all' | StreamQualityOption)
                        }
                        className="px-2.5 py-2 bg-[#121721] border border-white/10 rounded-lg text-slate-200 focus:outline-none focus:ring-2 focus:ring-blue-500 cursor-pointer"
                      >
                        <option value="all">All Qualities</option>
                        <option value="video-720p">720p Available</option>
                        <option value="video-360p">360p Available</option>
                        <option value="video-180p">180p Available</option>
                      </select>

                      <label className="inline-flex items-center gap-2 text-slate-300 cursor-pointer whitespace-nowrap pl-1">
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
                  <div className="flex flex-wrap items-center justify-between gap-3">
                    <div
                      role="group"
                      aria-label="Browse by category"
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
                    <span className="font-mono text-xs text-slate-400 tabular-nums">
                      {liveCount} live · {offlineCount} offline
                    </span>
                  </div>
                </section>

                {/* Live Stream Grid */}
                {filteredChannels.length === 0 ? (
                  <section
                    data-testid="directory-empty-state"
                    className="bg-[#121721] border border-white/10 rounded-xl p-10 text-center space-y-3"
                  >
                    <Video className="w-8 h-8 text-slate-500 mx-auto" aria-hidden="true" />
                    <h2 className="font-display text-base font-semibold text-slate-100">
                      No broadcasts match your current filters
                    </h2>
                    <p className="text-sm text-slate-400 max-w-md mx-auto">
                      Clear your search query, relax the quality or access policy filter, or refresh peer presence heartbeats.
                    </p>
                    <div className="flex items-center justify-center gap-3 pt-1">
                      <button
                        type="button"
                        onClick={resetAllFilters}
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
                          ch.isLocalBroadcaster
                            ? pipeline.activeRendition
                            : ch.availableQualities?.[0] ?? 'video-720p'
                        }
                        onWatch={() => onOpenChannel(ch.agentPubKey)}
                        onOpenProfile={() => onOpenChannelProfile(ch.agentPubKey)}
                      />
                    ))}
                  </section>
                )}

                {/* Upcoming Broadcasts (Clearly tagged Proposed Future Extension / Simulated) */}
                {upcomingBroadcasts.length > 0 && (
                  <section
                    aria-label="Upcoming broadcasts"
                    className="pt-4 border-t border-white/10 space-y-3"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <h2 className="font-display text-sm font-semibold text-white flex items-center gap-2">
                        <Calendar className="w-4 h-4 text-slate-400" aria-hidden="true" />
                        <span>Upcoming Broadcasts</span>
                      </h2>
                      <span className="font-mono text-[11px] text-slate-400">
                        Simulated · Proposed Social DNA Extension
                      </span>
                    </div>
                    <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
                      {upcomingBroadcasts.map((item) => (
                        <div
                          key={item.id}
                          className="bg-[#121721] border border-white/10 rounded-xl p-4 flex items-start justify-between gap-3"
                        >
                          <div className="min-w-0 space-y-1">
                            <div className="text-xs font-semibold text-slate-100 leading-snug">
                              {item.title}
                            </div>
                            <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[11px] text-slate-400">
                              <button
                                type="button"
                                onClick={() =>
                                  onOpenChannelProfile(item.channel.agentPubKey)
                                }
                                className="text-blue-400 hover:text-blue-300 font-medium cursor-pointer"
                              >
                                {item.channel.profile.displayName}
                              </button>
                              <span aria-hidden="true">·</span>
                              <span>{item.category}</span>
                              <span aria-hidden="true">·</span>
                              <span className="font-mono">
                                {item.scheduledForIso.replace('T', ' ').replace(':00Z', ' UTC')}
                              </span>
                            </div>
                          </div>
                          <span className="font-mono text-[10px] text-slate-400 shrink-0">
                            {item.accessPolicy}
                          </span>
                        </div>
                      ))}
                    </div>
                  </section>
                )}
              </>
            )}
          </>
        )}
      </div>
    </div>
  );
};

interface StreamDirectoryCardProps {
  channel: StreamChannel;
  isUnlocked: boolean;
  activeRendition: string;
  onWatch: () => void;
  onOpenProfile: () => void;
}

const StreamDirectoryCard: React.FC<StreamDirectoryCardProps> = ({
  channel,
  isUnlocked,
  activeRendition,
  onWatch,
  onOpenProfile,
}) => {
  const [thumbErr, setThumbErr] = useState(false);
  const isLive = channel.status === 'Active';

  return (
    <article className="group bg-[#121721] border border-white/10 hover:border-blue-500/50 rounded-xl overflow-hidden transition-colors flex flex-col">
      {/* 16:9 Stream Preview Thumbnail Button */}
      <button
        type="button"
        onClick={onWatch}
        aria-label={`Watch ${channel.profile.displayName}: ${channel.title}`}
        className="relative aspect-video w-full bg-[#090C11] overflow-hidden text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500 cursor-pointer"
      >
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

        <div
          aria-hidden="true"
          className="absolute inset-0 bg-gradient-to-t from-black/80 via-black/15 to-black/30"
        />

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
      </button>

      {/* Stream Metadata Body */}
      <div className="p-4 flex items-start gap-3 flex-1">
        <button
          type="button"
          onClick={onOpenProfile}
          aria-label={`Open ${channel.profile.displayName} profile`}
          className="shrink-0 rounded-full focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500 cursor-pointer"
        >
          <ChannelAvatar profile={channel.profile} size="sm" liveRing={isLive} />
        </button>
        <div className="min-w-0 flex-1 space-y-1">
          <button
            type="button"
            onClick={onWatch}
            className="text-left font-display text-sm font-semibold text-slate-100 group-hover:text-blue-400 transition-colors line-clamp-2 leading-snug cursor-pointer"
          >
            {channel.title}
          </button>
          <div className="flex items-center gap-1.5 text-xs text-slate-300 truncate">
            <button
              type="button"
              onClick={onOpenProfile}
              className="hover:text-blue-400 transition-colors truncate cursor-pointer"
            >
              {channel.profile.displayName}
            </button>
            <span className="text-slate-500 truncate">
              @{channel.profile.handle}
            </span>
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
    </article>
  );
};
