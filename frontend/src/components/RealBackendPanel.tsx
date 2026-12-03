import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  AlertTriangle,
  Ban,
  Clock,
  Compass,
  Grid2x2,
  Heart,
  MessageSquareOff,
  Radio,
  RefreshCw,
  Search,
  Server,
  ShieldAlert,
  ShieldCheck,
  Square,
  Tag,
  Tv,
  User,
  UserCog,
  Users,
  Video,
  WifiOff,
} from 'lucide-react';
import { RealBackendClient } from '../api/realBackendClient';
import {
  AppStateView,
  DurableChannelProfile,
  RealBackendError,
  SessionView,
  SocialFollowLists,
  SocialModerationLists,
} from '../api/types';
import type { RealIdentityState } from '../services/activeIdentity';
import { AppView } from './TopBar';
import { ChannelAvatar } from './ChannelAvatar';
import { EmptyState } from './ui/EmptyState';
import { StreamGridSkeleton } from './ui/SkeletonCard';
import {
  AccessBadge,
  ConnectionBadgeState,
  LiveBadge,
  ProvenanceBadge,
} from './ui/StatusBadge';
import { StreamCard } from './ui/StreamCard';
import { VideoPlayerStage } from './ui/VideoPlayerStage';

interface RealBackendPanelProps {
  client: RealBackendClient;
  onIdentityChange?: (identity: RealIdentityState) => void;
  appView: AppView;
  searchQuery?: string;
  onSearchQueryChange?: (q: string) => void;
  theatreModeDefault?: boolean;
  onSelectAppView: (view: AppView) => void;
  onSwitchToSimulation: () => void;
}

const AV1_CODEC = 'av01.0.08M.08';

function formatElapsedSeconds(createdAtSec: number | null, nowMs: number): string {
  if (!createdAtSec) return '00:00';
  const sec = Math.max(0, Math.floor(nowMs / 1000 - createdAtSec));
  const hrs = Math.floor(sec / 3600);
  const mins = Math.floor((sec % 3600) / 60);
  const rem = sec % 60;
  const pad = (n: number) => String(n).padStart(2, '0');
  return hrs > 0 ? `${hrs}:${pad(mins)}:${pad(rem)}` : `${pad(mins)}:${pad(rem)}`;
}

export const RealBackendPanel: React.FC<RealBackendPanelProps> = ({
  client,
  onIdentityChange,
  appView,
  searchQuery = '',
  onSearchQueryChange,
  theatreModeDefault = false,
  onSelectAppView,
  onSwitchToSimulation,
}) => {
  const [appState, setAppState] = useState<AppStateView | null>(null);
  const [sessions, setSessions] = useState<SessionView[]>([]);
  const [backendError, setBackendError] = useState<RealBackendError | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [theatreMode, setTheatreMode] = useState(theatreModeDefault);
  const [nowTick, setNowTick] = useState(() => Date.now());

  // Durable social state (strictly from /api/social/*; never simulated)
  const [socialAvailable, setSocialAvailable] = useState<boolean>(false);
  const [socialNotice, setSocialNotice] = useState<string | null>(null);
  const [profileResult, setLocalProfile] = useState<DurableChannelProfile | null>(null);
  const localProfile = profileResult?.agent === appState?.agent ? profileResult : null;
  const socialAgentRef = useRef<string | null>(null);
  const initializedProfileAgent = useRef<string | null>(null);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);
  useEffect(() => {
    onIdentityChange?.({ appState, profile: socialAvailable ? localProfile : null });
  }, [appState, localProfile, socialAvailable, onIdentityChange]);
  const [profilesByAgent, setProfilesByAgent] = useState<
    Record<string, DurableChannelProfile | null>
  >({});
  const [followLists, setFollowLists] = useState<SocialFollowLists>({
    following: [],
    followers: [],
  });
  const [moderationLists, setModerationLists] = useState<SocialModerationLists>({
    moderators: [],
    banned: [],
  });
  const [categorySlugInput, setCategorySlugInput] = useState('rust-dev');
  const [categoryResults, setCategoryResults] = useState<string[] | null>(null);

  // Profile editor drafts
  const [profileDisplayName, setProfileDisplayName] = useState('');
  const [profileBio, setProfileBio] = useState('');
  const [profileAvatarUrl, setProfileAvatarUrl] = useState('');

  // Moderation target input
  const [modTargetAgent, setModTargetAgent] = useState('');

  // Broadcaster studio form state
  const [shareTitle, setShareTitle] = useState('');
  const [shareSource, setShareSource] = useState<'screen' | 'synthetic'>('synthetic');
  const [shareAccess, setShareAccess] = useState<'public' | 'allowed'>('public');
  const [allowedAgentsText, setAllowedAgentsText] = useState('');

  // Watch ownership token (in memory only for this tab)
  const watchTokenRef = useRef<string | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const [videoStatus, setVideoStatus] = useState<string>('Idle');

  useEffect(() => {
    if (appState?.state !== 'sharing') return;
    const id = window.setInterval(() => setNowTick(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [appState?.state]);

  const refreshSocial = useCallback(
    async (agent: string, discoveredSessions: SessionView[]) => {
      try {
        const [prof, follows, mods] = await Promise.all([
          client.getProfile(agent),
          client.getFollowLists(agent),
          client.getModerationLists(agent),
        ]);
        if (!mounted.current || socialAgentRef.current !== agent) return;
        setSocialAvailable(true);
        setSocialNotice(null);
        setLocalProfile(prof);
        setFollowLists(follows);
        setModerationLists(mods);
        if (prof && initializedProfileAgent.current !== agent) {
          initializedProfileAgent.current = agent;
          setProfileDisplayName(prof.display_name);
          setProfileBio(prof.bio);
          setProfileAvatarUrl(prof.avatar_url ?? '');
        }
        const publishers = Array.from(
          new Set(discoveredSessions.map((s) => s.publisher))
        );
        if (publishers.length > 0) {
          const entries = await Promise.all(
            publishers.map(async (pub) => {
              try {
                const p = await client.getProfile(pub);
                return [pub, p] as const;
              } catch {
                return [pub, null] as const;
              }
            })
          );
          setProfilesByAgent((prev) => ({
            ...prev,
            ...Object.fromEntries(entries),
          }));
        }
      } catch (err) {
        if (!mounted.current || socialAgentRef.current !== agent) return;
        setSocialAvailable(false);
        setLocalProfile(null);
        setProfilesByAgent({});
        setFollowLists({ following: [], followers: [] });
        setModerationLists({ moderators: [], banned: [] });
        setSocialNotice(err instanceof Error ? err.message : String(err));
      }
    },
    [client]
  );

  const refresh = useCallback(async () => {
    try {
      const [st, sess] = await Promise.all([
        client.getState(watchTokenRef.current),
        client.listSessions(),
      ]);
      if (!mounted.current) return;
      if (socialAgentRef.current !== st.agent) {
        setLocalProfile(null);
        setSocialAvailable(false);
        setProfilesByAgent({});
        setFollowLists({ following: [], followers: [] });
        setModerationLists({ moderators: [], banned: [] });
        setProfileDisplayName('');
        setProfileBio('');
        setProfileAvatarUrl('');
        initializedProfileAgent.current = null;
      }
      socialAgentRef.current = st.agent;
      setAppState(st);
      setSessions(sess);
      setBackendError(null);
      if (st.agent) {
        void refreshSocial(st.agent, sess);
      }
    } catch (err) {
      if (err instanceof RealBackendError) {
        setBackendError(err);
      } else {
        setBackendError(
          new RealBackendError(
            err instanceof Error ? err.message : String(err),
            'service_unavailable'
          )
        );
      }
      socialAgentRef.current = null;
      setAppState(null);
      setLocalProfile(null);
      setSocialAvailable(false);
      setFollowLists({ following: [], followers: [] });
      setModerationLists({ moderators: [], banned: [] });
      setSessions([]);
    } finally {
      setLoading(false);
    }
  }, [client, refreshSocial]);

  useEffect(() => {
    void refresh();
    const id = window.setInterval(() => {
      void refresh();
    }, 2500);
    return () => window.clearInterval(id);
  }, [refresh]);

  // Connect real AV1 WebSocket video stream when watching
  const isWatching = appState?.state === 'watching';
  const activeWatchId = appState?.watch?.watch_id ?? null;

  useEffect(() => {
    if (!isWatching || !activeWatchId || !watchTokenRef.current) {
      setVideoStatus('Idle');
      return;
    }
    if (typeof VideoDecoder === 'undefined' || typeof EncodedVideoChunk === 'undefined') {
      setVideoStatus('WebCodecs VideoDecoder unavailable in this browser');
      return;
    }

    let closed = false;
    let decoder: VideoDecoder | null = null;
    let currentEpoch = 0;
    let waitingForKey = true;

    const resetDecoder = () => {
      if (decoder && decoder.state !== 'closed') {
        try {
          decoder.close();
        } catch {
          // ignore
        }
      }
      waitingForKey = true;
      decoder = new VideoDecoder({
        output: (frame) => {
          const canvas = canvasRef.current;
          if (canvas) {
            if (canvas.width !== frame.displayWidth || canvas.height !== frame.displayHeight) {
              canvas.width = frame.displayWidth;
              canvas.height = frame.displayHeight;
            }
            const ctx = canvas.getContext('2d');
            if (ctx) {
              ctx.drawImage(frame, 0, 0, canvas.width, canvas.height);
            }
          }
          frame.close();
          setVideoStatus('Decoding live AV1');
        },
        error: () => {
          waitingForKey = true;
          setVideoStatus('Decoder recovering (waiting for keyframe)');
        },
      });
      try {
        decoder.configure({ codec: AV1_CODEC, optimizeForLatency: true });
      } catch {
        decoder.configure({ codec: AV1_CODEC });
      }
    };

    resetDecoder();
    const ws = new WebSocket(client.videoWebSocketUrl(), [
      'moq-watch.v1',
      `moq-watch-token.${watchTokenRef.current}`,
    ]);
    ws.binaryType = 'arraybuffer';
    setVideoStatus('Connecting video socket...');

    ws.onopen = () => {
      if (!closed) setVideoStatus('Waiting for keyframe...');
    };
    ws.onmessage = (ev) => {
      if (closed || !(ev.data instanceof ArrayBuffer) || ev.data.byteLength < 1) return;
      const view = new DataView(ev.data);
      const opcode = view.getUint8(0);
      if (opcode === 2 && ev.data.byteLength >= 5) {
        currentEpoch = view.getUint32(1, false);
        resetDecoder();
        return;
      }
      if (opcode === 1 && ev.data.byteLength >= 14) {
        const flags = view.getUint8(1);
        const epoch = view.getUint32(2, false);
        const tsMs = Number(view.getBigUint64(6, false));
        const isKey = (flags & 1) !== 0;
        if (epoch !== currentEpoch) return;
        if (waitingForKey && !isKey) return;
        if (isKey) waitingForKey = false;
        const payload = new Uint8Array(ev.data, 14);
        if (decoder && decoder.state === 'configured') {
          try {
            decoder.decode(
              new EncodedVideoChunk({
                type: isKey ? 'key' : 'delta',
                timestamp: tsMs * 1000,
                data: payload,
              })
            );
          } catch {
            waitingForKey = true;
          }
        }
      }
    };
    ws.onclose = (ev) => {
      if (!closed) {
        setVideoStatus(`Video socket closed (${ev.code})`);
      }
    };

    return () => {
      closed = true;
      try {
        ws.close();
      } catch {
        // ignore
      }
      if (decoder && decoder.state !== 'closed') {
        try {
          decoder.close();
        } catch {
          // ignore
        }
      }
    };
  }, [client, isWatching, activeWatchId]);

  const handleStartShare = async (e: React.FormEvent) => {
    e.preventDefault();
    setActionError(null);
    setBusy(true);
    try {
      const allowed_agents =
        shareAccess === 'allowed'
          ? allowedAgentsText
              .split(/[\s,]+/)
              .map((s) => s.trim())
              .filter(Boolean)
          : [];
      const next = await client.startShare({
        source: shareSource,
        access: shareAccess,
        allowed_agents,
        title: shareTitle.trim() || undefined,
      });
      setAppState(next);
      await refresh();
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleStopShare = async () => {
    setActionError(null);
    setBusy(true);
    try {
      const next = await client.stopShare();
      setAppState(next);
      await refresh();
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleJoinSession = async (sessionId: string) => {
    setActionError(null);
    setBusy(true);
    try {
      const next = await client.startWatch({ session_id: sessionId });
      if (next.watch_token) {
        watchTokenRef.current = next.watch_token;
      }
      setAppState(next);
      onSelectAppView('watch');
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleLeaveWatch = async () => {
    const watchId = appState?.watch?.watch_id;
    const token = watchTokenRef.current;
    if (!watchId || !token) return;
    setActionError(null);
    setBusy(true);
    try {
      const next = await client.stopWatch(watchId, token);
      watchTokenRef.current = null;
      setAppState(next);
      await refresh();
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handlePublishProfile = async (e: React.FormEvent) => {
    e.preventDefault();
    setActionError(null);
    setBusy(true);
    try {
      const saved = await client.publishProfile({
        display_name: profileDisplayName.trim(),
        bio: profileBio.trim(),
        avatar_url: profileAvatarUrl.trim() || null,
      });
      setLocalProfile(saved);
      await refresh();
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleToggleFollow = async (broadcaster: string) => {
    setActionError(null);
    setBusy(true);
    try {
      const currentlyFollowing = followLists.following.includes(broadcaster);
      if (currentlyFollowing) {
        await client.unfollowChannel(broadcaster);
      } else {
        await client.followChannel(broadcaster);
      }
      await refresh();
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleBrowseCategory = async (e: React.FormEvent) => {
    e.preventDefault();
    setActionError(null);
    try {
      const res = await client.getChannelsByCategory(categorySlugInput);
      setCategoryResults(res);
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleTagSelfCategory = async () => {
    setActionError(null);
    setBusy(true);
    try {
      await client.setChannelCategory(categorySlugInput);
      const res = await client.getChannelsByCategory(categorySlugInput);
      setCategoryResults(res);
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleModAction = async (
    kind: 'assign_mod' | 'revoke_mod' | 'ban' | 'unban',
    target: string
  ) => {
    if (!target.trim()) return;
    setActionError(null);
    setBusy(true);
    try {
      if (kind === 'assign_mod') await client.assignModerator(target.trim());
      else if (kind === 'revoke_mod') await client.revokeModerator(target.trim());
      else if (kind === 'ban') await client.banUser(target.trim());
      else await client.unbanUser(target.trim());
      setModTargetAgent('');
      await refresh();
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const filteredSessions = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    if (!q) return sessions;
    return sessions.filter((s) => {
      const prof = profilesByAgent[s.publisher];
      return (
        (s.title ?? '').toLowerCase().includes(q) ||
        s.publisher.toLowerCase().includes(q) ||
        s.session_id.toLowerCase().includes(q) ||
        (prof?.display_name ?? '').toLowerCase().includes(q)
      );
    });
  }, [sessions, profilesByAgent, searchQuery]);

  const followedSessions = useMemo(
    () => sessions.filter((s) => followLists.following.includes(s.publisher)),
    [sessions, followLists.following]
  );

  const watchConnectionState: ConnectionBadgeState = useMemo(() => {
    const st = appState?.watch?.state;
    if (st === 'live') return 'connected';
    if (st === 'connecting' || st === 'discovering' || st === 'selecting') return 'connecting';
    if (st === 'reconnecting') return 'reconnecting';
    if (st === 'ended') return 'ended';
    if (st === 'expired') return 'expired';
    if (st === 'unauthorized' || appState?.last_error_kind === 'unauthorized') {
      return 'unauthorized';
    }
    return 'offline';
  }, [appState?.watch?.state, appState?.last_error_kind]);

  const watchTerminalOverlay = useMemo(() => {
    const st = appState?.watch?.state;
    if (st === 'ended') {
      return {
        kind: 'ended' as const,
        heading: 'Broadcast Ended',
        message: 'The broadcaster ended this live MoQ session.',
        actionLabel: 'Browse Live Sessions',
        onAction: () => onSelectAppView('browse'),
      };
    }
    if (st === 'expired') {
      return {
        kind: 'expired' as const,
        heading: 'Session Expired',
        message: 'This directory session expired before the stream could continue.',
        actionLabel: 'Browse Live Sessions',
        onAction: () => onSelectAppView('browse'),
      };
    }
    if (st === 'unauthorized' || appState?.last_error_kind === 'unauthorized') {
      return {
        kind: 'unauthorized' as const,
        heading: 'Admission Rejected',
        message:
          appState?.last_error ??
          'Your Holochain agent identity is not on this invite-only stream allowlist.',
        actionLabel: 'Back to Directory',
        onAction: () => onSelectAppView('browse'),
      };
    }
    return null;
  }, [appState?.watch?.state, appState?.last_error_kind, appState?.last_error, onSelectAppView]);

  const watchedSession = useMemo(
    () => sessions.find((s) => s.session_id === appState?.watch?.session_id) ?? null,
    [sessions, appState?.watch?.session_id]
  );

  const renderSessionCard = (s: SessionView) => {
    const prof = profilesByAgent[s.publisher];
    const isFollowed = followLists.following.includes(s.publisher);
    const isSelf = appState?.agent === s.publisher;
    return (
      <div key={s.session_id} className="flex flex-col gap-2">
        <StreamCard
          title={s.title || 'Untitled Broadcast'}
          channelName={prof?.display_name ?? `${s.publisher.slice(0, 14)}…`}
          avatarUrl={prof?.avatar_url ?? null}
          isLive={s.state !== 'ended'}
          isPrivate={s.private}
          sourceLabel={s.source}
          metaText={`Session ${s.session_id.slice(0, 12)}…`}
          disabled={busy || appState?.state !== 'ready'}
          onWatch={() => void handleJoinSession(s.session_id)}
        />
        {socialAvailable && !isSelf && (
          <button
            type="button"
            disabled={busy}
            onClick={() => void handleToggleFollow(s.publisher)}
            aria-pressed={isFollowed}
            className={`min-h-[40px] px-3 rounded-xl text-xs font-medium border inline-flex items-center justify-center gap-1.5 transition-colors cursor-pointer ${
              isFollowed
                ? 'bg-rose-500/15 text-rose-200 border-rose-500/35'
                : 'bg-[#13161F] text-slate-200 border-white/[0.1] hover:bg-[#1A1E2A]'
            }`}
          >
            <Heart
              className={`w-3.5 h-3.5 ${isFollowed ? 'fill-current' : ''}`}
              aria-hidden="true"
            />
            <span>{isFollowed ? 'Following' : 'Follow Channel'}</span>
          </button>
        )}
      </div>
    );
  };

  if (backendError) {
    return (
      <EmptyState
        testId="real-backend-unavailable"
        tone="error"
        icon={<WifiOff className="w-6 h-6" />}
        title="Real Backend Unavailable"
        description={`${backendError.message} — Real Backend Mode never falls back to simulated channels or metrics.`}
        primaryAction={{
          label: 'Retry Connection',
          onClick: () => void refresh(),
        }}
        secondaryAction={{
          label: 'Switch to Simulation Mode',
          onClick: onSwitchToSimulation,
        }}
      />
    );
  }

  return (
    <div className="space-y-6">
      {/* Subtle Connected Status Strip */}
      <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-2.5 rounded-xl bg-[#13161F] border border-white/[0.08] text-xs">
        <div className="flex items-center gap-2.5 min-w-0">
          <Server className="w-4 h-4 text-emerald-400 shrink-0" aria-hidden="true" />
          <span className="font-medium text-slate-100 truncate">
            {loading
              ? 'Connecting to Holochain MoQ app-web...'
              : `Real Backend Connected · ${appState?.state ?? 'ready'}${
                  localProfile ? ` · ${localProfile.display_name}` : ''
                }`}
          </span>
        </div>
        <div className="flex flex-wrap items-center gap-2 min-w-0">
          {watchTokenRef.current && appState?.watch && appView !== 'watch' && (
            <button type="button" onClick={() => onSelectAppView('watch')} className="min-h-[44px] px-3 rounded-lg bg-blue-600 text-white">
              Resume Watching
            </button>
          )}
          <ProvenanceBadge provenance="measured" />
          <button
            type="button"
            onClick={() => void refresh()}
            className="min-h-[34px] px-2.5 rounded-lg bg-white/[0.06] hover:bg-white/[0.12] text-slate-200 inline-flex items-center gap-1.5 cursor-pointer"
          >
            <RefreshCw className="w-3.5 h-3.5" aria-hidden="true" />
            <span>Refresh</span>
          </button>
        </div>
      </div>

      {!socialAvailable && socialNotice && (
        <div
          role="status"
          className="rounded-xl border border-amber-500/30 bg-amber-500/10 px-4 py-3 text-xs text-amber-200 flex items-center gap-2"
        >
          <AlertTriangle className="w-4 h-4 shrink-0" aria-hidden="true" />
          <span>Durable Social DNA unavailable: {socialNotice}</span>
        </div>
      )}

      {actionError && (
        <div
          role="alert"
          className="rounded-xl border border-red-500/40 bg-red-500/10 p-4 flex items-start gap-3 text-sm text-red-200"
        >
          <ShieldAlert className="w-5 h-5 shrink-0 mt-0.5 text-red-400" aria-hidden="true" />
          <div>{actionError}</div>
        </div>
      )}

      {appState?.last_error && (
        <div
          role="alert"
          className="rounded-xl border border-amber-500/40 bg-amber-500/10 p-4 flex items-start gap-3 text-sm text-amber-200"
        >
          <AlertTriangle className="w-5 h-5 shrink-0 mt-0.5 text-amber-400" aria-hidden="true" />
          <div>
            <span className="font-semibold">
              {appState.last_error_kind ? `[${appState.last_error_kind}] ` : ''}
            </span>
            {appState.last_error}
          </div>
        </div>
      )}

      {/* HOME / BROWSE / SEARCH */}
      {(appView === 'browse' || appView === 'directory' || appView === 'search') && (
        <section className="space-y-6">
          <header className="flex flex-col sm:flex-row sm:items-end justify-between gap-4 pb-4 border-b border-white/[0.08]">
            <div className="space-y-1">
              <h1 className="font-display text-2xl sm:text-3xl font-bold tracking-tight text-white flex items-center gap-2.5">
                {appView === 'search' ? (
                  <Search className="w-6 h-6 text-blue-400" aria-hidden="true" />
                ) : (
                  <Compass className="w-6 h-6 text-blue-400" aria-hidden="true" />
                )}
                <span>
                  {appView === 'search'
                    ? 'Search Live Sessions'
                    : 'Live Holochain Broadcasts'}
                </span>
              </h1>
              <p className="text-sm text-slate-300">
                Genuine sessions discovered on <code className="font-mono text-xs">moq_directory</code> enriched with durable <code className="font-mono text-xs">moq_social</code> profiles.
              </p>
            </div>
            <button
              type="button"
              onClick={() => onSelectAppView('studio')}
              className="min-h-[44px] px-5 rounded-xl bg-[#E11D48] hover:bg-[#BE123C] text-white text-sm font-semibold inline-flex items-center gap-2 transition-colors cursor-pointer self-start sm:self-auto"
            >
              <Video className="w-4 h-4" aria-hidden="true" />
              <span>Go Live</span>
            </button>
          </header>

          {appView === 'search' && (
            <div className="max-w-md">
              <input
                type="search"
                value={searchQuery}
                onChange={(e) => onSearchQueryChange?.(e.target.value)}
                placeholder="Filter discovered sessions by title or publisher..."
                aria-label="Filter discovered sessions"
                className="w-full min-h-[44px] px-4 text-sm rounded-xl bg-[#13161F] border border-white/[0.14] text-white placeholder:text-slate-400"
              />
            </div>
          )}

          {loading ? (
            <StreamGridSkeleton count={3} label="Discovering live Holochain sessions..." />
          ) : filteredSessions.length === 0 ? (
            <EmptyState
              icon={<Radio className="w-6 h-6" />}
              title={
                sessions.length === 0
                  ? 'No active broadcasts on this DHT yet'
                  : 'No sessions match your search'
              }
              description={
                sessions.length === 0
                  ? 'The real Holochain directory is currently empty. Start a live broadcast from Studio or connect another peer on the same DHT.'
                  : 'Try clearing your search query to view all discovered sessions.'
              }
              primaryAction={{
                label: 'Open Broadcaster Studio',
                onClick: () => onSelectAppView('studio'),
              }}
            />
          ) : (
            <div className="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-3 gap-5">
              {filteredSessions.map(renderSessionCard)}
            </div>
          )}
        </section>
      )}

      {/* FOLLOWING */}
      {appView === 'following' && (
        <section className="space-y-6">
          <header className="pb-4 border-b border-white/[0.08] space-y-1">
            <h1 className="font-display text-2xl sm:text-3xl font-bold text-white flex items-center gap-2.5">
              <Heart className="w-6 h-6 text-[#E11D48]" aria-hidden="true" />
              <span>Following ({followLists.following.length})</span>
            </h1>
            <p className="text-sm text-slate-300">
              Durable follow relationships stored in <code className="font-mono text-xs">moq_social</code>.
            </p>
          </header>

          {followedSessions.length > 0 && (
            <div className="space-y-3">
              <h2 className="font-display text-base font-semibold text-white">
                Live Now From Followed Channels
              </h2>
              <div className="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-3 gap-5">
                {followedSessions.map(renderSessionCard)}
              </div>
            </div>
          )}

          {followLists.following.length === 0 ? (
            <EmptyState
              icon={<Heart className="w-6 h-6" />}
              title="Not following any channels yet"
              description="Follow broadcasters from live sessions in Browse to see them here."
              primaryAction={{
                label: 'Browse Live Sessions',
                onClick: () => onSelectAppView('browse'),
              }}
            />
          ) : (
            <div className="rounded-2xl bg-[#13161F] border border-white/[0.08] p-5 space-y-3">
              <h2 className="font-display text-sm font-semibold text-white">
                All Followed Agent Keys ({followLists.following.length})
              </h2>
              <ul className="space-y-2">
                {followLists.following.map((agent) => (
                  <li
                    key={agent}
                    className="px-3.5 py-2.5 rounded-xl bg-[#0A0B0F] border border-white/[0.06] flex items-center justify-between gap-3 text-xs"
                  >
                    <span className="font-mono text-slate-200 truncate">
                      {profilesByAgent[agent]?.display_name ?? agent}
                    </span>
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => void handleToggleFollow(agent)}
                      className="min-h-[34px] px-3 rounded-lg bg-white/[0.06] hover:bg-white/[0.12] text-slate-200 cursor-pointer shrink-0"
                    >
                      Unfollow
                    </button>
                  </li>
                ))}
              </ul>
            </div>
          )}
        </section>
      )}

      {/* CATEGORIES */}
      {appView === 'categories' && (
        <section className="space-y-6 max-w-3xl">
          <header className="pb-4 border-b border-white/[0.08] space-y-1">
            <h1 className="font-display text-2xl sm:text-3xl font-bold text-white flex items-center gap-2.5">
              <Grid2x2 className="w-6 h-6 text-blue-400" aria-hidden="true" />
              <span>Category Index</span>
            </h1>
            <p className="text-sm text-slate-300">
              Query canonical category slugs and tag your channel in <code className="font-mono text-xs">moq_social</code>.
            </p>
          </header>

          {!socialAvailable ? (
            <EmptyState
              tone="warning"
              icon={<Tag className="w-6 h-6" />}
              title={socialNotice ? 'Durable Social DNA Unavailable' : 'Loading categories…'}
              description={socialNotice ? 'Connect the moq_social role to query or update channel categories.' : 'Checking the durable social service.'}
            />
          ) : (
            <div className="rounded-2xl bg-[#13161F] border border-white/[0.08] p-6 space-y-4">
              <form
                onSubmit={(e) => void handleBrowseCategory(e)}
                className="flex flex-col sm:flex-row gap-2.5"
              >
                <input
                  type="text"
                  value={categorySlugInput}
                  onChange={(e) => setCategorySlugInput(e.target.value)}
                  placeholder="canonical slug, e.g. rust-dev"
                  aria-label="Category slug"
                  className="flex-1 min-h-[44px] px-3.5 text-sm font-mono bg-[#0A0B0F] border border-white/[0.14] rounded-xl text-white"
                />
                <button
                  type="submit"
                  className="min-h-[44px] px-5 text-sm font-semibold text-white bg-blue-600 hover:bg-blue-500 rounded-xl cursor-pointer"
                >
                  Query Category
                </button>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handleTagSelfCategory()}
                  className="min-h-[44px] px-4 text-sm font-medium text-slate-100 bg-white/[0.07] hover:bg-white/[0.12] border border-white/12 rounded-xl cursor-pointer"
                >
                  Tag My Channel
                </button>
              </form>

              {categoryResults !== null && (
                <div className="pt-3 border-t border-white/[0.08] space-y-2 text-xs">
                  <p className="text-slate-300 font-medium">
                    Channels in <code className="font-mono text-white">{categorySlugInput}</code> ({categoryResults.length})
                  </p>
                  {categoryResults.length === 0 ? (
                    <p className="text-slate-400">No channels registered in this category yet.</p>
                  ) : (
                    <ul className="space-y-1.5 font-mono">
                      {categoryResults.map((agent) => (
                        <li
                          key={agent}
                          className="px-3 py-2 rounded-lg bg-[#0A0B0F] border border-white/[0.06] text-slate-200 truncate"
                        >
                          {agent}
                        </li>
                      ))}
                    </ul>
                  )}
                </div>
              )}
            </div>
          )}
        </section>
      )}

      {/* WATCH */}
      {appView === 'watch' && (
        <section className="space-y-5">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div>
              <h1 className="font-display text-xl sm:text-2xl font-bold text-white">
                {watchedSession?.title || 'Live MoQ Broadcast'}
              </h1>
              <p className="text-xs text-slate-400 mt-0.5 font-mono">
                {appState?.watch?.session_id
                  ? `Session ${appState.watch.session_id} · ${videoStatus}`
                  : 'No active watch session'}
              </p>
            </div>
            {appState?.watch && (
              <button
                type="button"
                disabled={busy}
                onClick={() => void handleLeaveWatch()}
                className="min-h-[44px] px-4 rounded-xl text-xs font-semibold text-white bg-red-600 hover:bg-red-500 disabled:opacity-50 transition-colors cursor-pointer"
              >
                Leave Stream
              </button>
            )}
          </div>

          {!appState?.watch ? (
            <EmptyState
              icon={<Tv className="w-6 h-6" />}
              title="No Active Watch Session"
              description="Choose a live broadcast from the Holochain directory to begin AV1 WebCodecs playback."
              primaryAction={{
                label: 'Browse Live Broadcasts',
                onClick: () => onSelectAppView('browse'),
              }}
            />
          ) : (
            <div
              className={`grid gap-6 ${
                theatreMode ? 'grid-cols-1' : 'grid-cols-1 xl:grid-cols-12'
              }`}
            >
              <div className={theatreMode ? '' : 'xl:col-span-8'}>
                <VideoPlayerStage
                  title={watchedSession?.title || 'Live MoQ Broadcast'}
                  isLive={appState.watch.state === 'live'}
                  isPrivate={Boolean(watchedSession?.private)}
                  connectionState={watchConnectionState}
                  connectionLabel={
                    appState.watch.state === 'reconnecting' && appState.watch.reconnect_attempt
                      ? `Reconnecting (#${appState.watch.reconnect_attempt})`
                      : undefined
                  }
                  statusDetail={videoStatus}
                  codecLabel="AV1"
                  resolutionLabel={
                    appState.watch.width > 0
                      ? `${appState.watch.width}×${appState.watch.height}`
                      : undefined
                  }
                  theatreMode={theatreMode}
                  onToggleTheatreMode={() => setTheatreMode((t) => !t)}
                  terminalOverlay={watchTerminalOverlay}
                  diagnosticsContent={
                    <div className="space-y-3">
                      <div className="flex items-center justify-between">
                        <h2 className="font-display text-sm font-semibold text-white">
                          Real-Backend Stream Telemetry
                        </h2>
                        <ProvenanceBadge provenance="measured" />
                      </div>
                      <div className="grid grid-cols-2 sm:grid-cols-4 gap-3 text-xs">
                        <div className="p-3 rounded-xl bg-[#0A0B0F] border border-white/[0.08]">
                          <span className="text-slate-400 block">Watch State</span>
                          <span className="font-mono text-white font-medium mt-0.5 block">
                            {appState.watch.state}
                          </span>
                        </div>
                        <div className="p-3 rounded-xl bg-[#0A0B0F] border border-white/[0.08]">
                          <span className="text-slate-400 block">Decoded Pictures</span>
                          <span className="font-mono text-white font-medium mt-0.5 block tabular-nums">
                            {appState.watch.pictures.toLocaleString()}
                          </span>
                        </div>
                        <div className="p-3 rounded-xl bg-[#0A0B0F] border border-white/[0.08]">
                          <span className="text-slate-400 block">Decoder Epoch</span>
                          <span className="font-mono text-white font-medium mt-0.5 block tabular-nums">
                            {appState.watch.epoch}
                          </span>
                        </div>
                        <div className="p-3 rounded-xl bg-[#0A0B0F] border border-white/[0.08]">
                          <span className="text-slate-400 block">Connection</span>
                          <span className="font-mono text-white font-medium mt-0.5 block">
                            {appState.watch.connection_state ?? 'n/a'}
                          </span>
                        </div>
                      </div>
                    </div>
                  }
                >
                  <canvas ref={canvasRef} className="w-full h-full object-contain" />
                </VideoPlayerStage>
              </div>

              <aside className={theatreMode ? '' : 'xl:col-span-4'}>
                <div className="rounded-2xl bg-[#13161F] border border-white/[0.08] p-5 space-y-4">
                  <div className="flex items-center justify-between pb-3 border-b border-white/[0.08]">
                    <h2 className="font-display text-base font-semibold text-white">
                      Live Chat &amp; Presence
                    </h2>
                    <span className="px-2 py-0.5 text-[11px] rounded-full bg-white/[0.06] text-slate-300 border border-white/10">
                      Deferred (Phase 7)
                    </span>
                  </div>
                  <div className="py-5 px-4 rounded-xl bg-[#0A0B0F] border border-white/[0.06] text-center space-y-2">
                    <MessageSquareOff className="w-5 h-5 text-slate-400 mx-auto" aria-hidden="true" />
                    <p className="text-xs text-slate-300 leading-relaxed">
                      Realtime live chat and viewer presence are deferred backend features and are not enabled in this milestone.
                    </p>
                  </div>
                </div>
              </aside>
            </div>
          )}
        </section>
      )}

      {/* BROADCASTER STUDIO */}
      {appView === 'studio' && (
        <div className="space-y-6">
          <header className="flex flex-col sm:flex-row sm:items-center justify-between gap-4 pb-4 border-b border-white/[0.08]">
            <div>
              <div className="flex items-center gap-2.5">
                <h1 className="font-display text-2xl font-bold text-white">
                  Broadcaster Studio
                </h1>
                {appState?.state === 'sharing' && <LiveBadge label="ON AIR" size="md" />}
              </div>
              <p className="text-xs text-slate-400 mt-1">
                Publishes a genuine Holochain session and native AV1 MoQ/QUIC stream via <code className="font-mono">POST /api/share</code>.
              </p>
            </div>
            {appState?.state === 'sharing' && (
              <button
                type="button"
                disabled={busy}
                onClick={() => void handleStopShare()}
                className="min-h-[44px] px-5 rounded-xl text-sm font-semibold text-white bg-red-600 hover:bg-red-500 disabled:opacity-50 inline-flex items-center gap-2 cursor-pointer"
              >
                <Square className="w-4 h-4 fill-current" aria-hidden="true" />
                <span>End Broadcast</span>
              </button>
            )}
          </header>

          <div className="grid grid-cols-1 xl:grid-cols-12 gap-6 items-start">
            <section className="xl:col-span-7 rounded-2xl border border-white/[0.08] bg-[#13161F] p-6 space-y-5">
              {appState?.share ? (
                <div className="space-y-4">
                  <div className="flex items-center justify-between gap-3">
                    <div className="flex items-center gap-2">
                      <LiveBadge label={`LIVE · ${appState.share.state}`} size="md" />
                      <AccessBadge isPrivate={appState.share.access === 'allowed'} />
                    </div>
                    <span className="text-xs font-mono text-slate-300 inline-flex items-center gap-1.5 tabular-nums">
                      <Clock className="w-3.5 h-3.5 text-slate-400" aria-hidden="true" />
                      <span>{formatElapsedSeconds(appState.share.created_at, nowTick)}</span>
                    </span>
                  </div>

                  <h2 className="font-display text-lg font-bold text-white">
                    {appState.share.title || 'Active Live Broadcast'}
                  </h2>

                  <div className="grid grid-cols-2 sm:grid-cols-4 gap-3 text-xs">
                    <div className="p-3 rounded-xl bg-[#0A0B0F] border border-white/[0.06]">
                      <span className="text-slate-400 block">Source</span>
                      <span className="font-mono text-white font-semibold mt-0.5 block">
                        {appState.share.source ?? 'unknown'}
                      </span>
                    </div>
                    <div className="p-3 rounded-xl bg-[#0A0B0F] border border-white/[0.06]">
                      <span className="text-slate-400 block">Viewers</span>
                      <span className="font-mono text-white font-semibold mt-0.5 block tabular-nums">
                        {appState.share.viewers ?? 0}
                      </span>
                    </div>
                    <div className="p-3 rounded-xl bg-[#0A0B0F] border border-white/[0.06]">
                      <span className="text-slate-400 block">Objects Published</span>
                      <span className="font-mono text-white font-semibold mt-0.5 block tabular-nums">
                        {appState.share.objects_published ?? 0}
                      </span>
                    </div>
                    <div className="p-3 rounded-xl bg-[#0A0B0F] border border-white/[0.06]">
                      <span className="text-slate-400 block">Session ID</span>
                      <span className="font-mono text-white font-medium mt-0.5 block truncate">
                        {appState.share.session_id}
                      </span>
                    </div>
                  </div>
                </div>
              ) : (
                <form onSubmit={(e) => void handleStartShare(e)} className="space-y-4">
                  <div className="space-y-1.5">
                    <label
                      htmlFor="real-share-title"
                      className="block text-xs font-medium text-slate-200"
                    >
                      Stream Title
                    </label>
                    <input
                      id="real-share-title"
                      type="text"
                      value={shareTitle}
                      onChange={(e) => setShareTitle(e.target.value)}
                      placeholder="e.g. Live Holochain MoQ Screen Share"
                      className="w-full min-h-[44px] px-3.5 text-sm bg-[#0A0B0F] border border-white/[0.14] rounded-xl text-white"
                    />
                  </div>
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                    <div className="space-y-1.5">
                      <label
                        htmlFor="real-share-source"
                        className="block text-xs font-medium text-slate-200"
                      >
                        Capture Source (Native Rust Backend)
                      </label>
                      <select
                        id="real-share-source"
                        value={shareSource}
                        onChange={(e) =>
                          setShareSource(e.target.value as 'screen' | 'synthetic')
                        }
                        className="w-full min-h-[44px] px-3 text-sm bg-[#0A0B0F] border border-white/[0.14] rounded-xl text-white"
                      >
                        <option value="synthetic">Synthetic Test Pattern (AV1)</option>
                        <option value="screen">Linux Screen Capture (AV1)</option>
                      </select>
                    </div>
                    <div className="space-y-1.5">
                      <label
                        htmlFor="real-share-access"
                        className="block text-xs font-medium text-slate-200"
                      >
                        Admission Policy
                      </label>
                      <select
                        id="real-share-access"
                        value={shareAccess}
                        onChange={(e) =>
                          setShareAccess(e.target.value as 'public' | 'allowed')
                        }
                        className="w-full min-h-[44px] px-3 text-sm bg-[#0A0B0F] border border-white/[0.14] rounded-xl text-white"
                      >
                        <option value="public">Public (Anyone)</option>
                        <option value="allowed">Invite-Only (Allowlist)</option>
                      </select>
                    </div>
                  </div>
                  {shareAccess === 'allowed' && (
                    <div className="space-y-1.5">
                      <label
                        htmlFor="real-allowed-agents"
                        className="block text-xs font-medium text-slate-200"
                      >
                        Allowed AgentPubKeys (comma or newline separated)
                      </label>
                      <textarea
                        id="real-allowed-agents"
                        rows={3}
                        value={allowedAgentsText}
                        onChange={(e) => setAllowedAgentsText(e.target.value)}
                        placeholder="uhCAk..."
                        className="w-full p-3 text-xs font-mono bg-[#0A0B0F] border border-white/[0.14] rounded-xl text-white"
                      />
                    </div>
                  )}
                  <button
                    type="submit"
                    disabled={busy || appState?.state !== 'ready'}
                    className="min-h-[44px] px-6 rounded-xl text-sm font-semibold text-white bg-[#E11D48] hover:bg-[#BE123C] disabled:opacity-50 inline-flex items-center gap-2 transition-colors cursor-pointer"
                  >
                    <Radio className="w-4 h-4" aria-hidden="true" />
                    <span>Start Broadcast</span>
                  </button>
                </form>
              )}
            </section>

            {/* Durable Moderation Panel (Real Backend) */}
            {socialAvailable && (
              <section className="xl:col-span-5 rounded-2xl border border-white/[0.08] bg-[#13161F] p-5 space-y-4">
                <div>
                  <h2 className="font-display text-base font-semibold text-white flex items-center gap-2">
                    <ShieldCheck className="w-4 h-4 text-emerald-400" aria-hidden="true" />
                    <span>Durable Moderators &amp; Bans</span>
                  </h2>
                  <p className="text-xs text-slate-400 mt-1">
                    Stored in <code className="font-mono">moq_social</code>. Temporary timeouts remain deferred.
                  </p>
                </div>

                <div className="flex flex-wrap gap-2">
                  <input
                    type="text"
                    value={modTargetAgent}
                    onChange={(e) => setModTargetAgent(e.target.value)}
                    placeholder="Target AgentPubKey (uhCAk...)"
                    aria-label="Target agent public key"
                    className="flex-1 min-w-[180px] min-h-[40px] px-3 text-xs font-mono bg-[#0A0B0F] border border-white/[0.14] rounded-xl text-white"
                  />
                  <button
                    type="button"
                    disabled={busy || !modTargetAgent.trim()}
                    onClick={() => void handleModAction('assign_mod', modTargetAgent)}
                    className="min-h-[40px] px-3 text-xs font-semibold text-white bg-blue-600 hover:bg-blue-500 disabled:opacity-50 rounded-xl cursor-pointer"
                  >
                    Assign Mod
                  </button>
                  <button
                    type="button"
                    disabled={busy || !modTargetAgent.trim()}
                    onClick={() => void handleModAction('ban', modTargetAgent)}
                    className="min-h-[40px] px-3 text-xs font-semibold text-white bg-red-600 hover:bg-red-500 disabled:opacity-50 rounded-xl inline-flex items-center gap-1 cursor-pointer"
                  >
                    <Ban className="w-3.5 h-3.5" aria-hidden="true" />
                    <span>Ban</span>
                  </button>
                </div>

                <div className="grid grid-cols-1 sm:grid-cols-2 gap-4 text-xs">
                  <div className="space-y-1.5">
                    <div className="font-medium text-slate-200">
                      Moderators ({moderationLists.moderators.length})
                    </div>
                    {moderationLists.moderators.length === 0 ? (
                      <div className="text-slate-400">None assigned</div>
                    ) : (
                      moderationLists.moderators.map((m) => (
                        <div
                          key={m}
                          className="flex items-center justify-between gap-2 bg-[#0A0B0F] px-3 py-2 rounded-xl border border-white/[0.08]"
                        >
                          <span className="font-mono text-[11px] truncate">{m}</span>
                          <button
                            type="button"
                            onClick={() => void handleModAction('revoke_mod', m)}
                            className="text-red-300 hover:text-red-200 shrink-0 cursor-pointer"
                          >
                            Revoke
                          </button>
                        </div>
                      ))
                    )}
                  </div>
                  <div className="space-y-1.5">
                    <div className="font-medium text-slate-200">
                      Durable Bans ({moderationLists.banned.length})
                    </div>
                    {moderationLists.banned.length === 0 ? (
                      <div className="text-slate-400">None banned</div>
                    ) : (
                      moderationLists.banned.map((b) => (
                        <div
                          key={b}
                          className="flex items-center justify-between gap-2 bg-[#0A0B0F] px-3 py-2 rounded-xl border border-white/[0.08]"
                        >
                          <span className="font-mono text-[11px] truncate">{b}</span>
                          <button
                            type="button"
                            onClick={() => void handleModAction('unban', b)}
                            className="text-emerald-300 hover:text-emerald-200 shrink-0 cursor-pointer"
                          >
                            Unban
                          </button>
                        </div>
                      ))
                    )}
                  </div>
                </div>
              </section>
            )}
          </div>
        </div>
      )}

      {/* CHANNEL PROFILE (Real Durable Social Profile) */}
      {appView === 'profile' && (
        <section className="max-w-4xl space-y-6">
          <div className="rounded-2xl bg-[#13161F] border border-white/[0.08] p-6 flex flex-col sm:flex-row sm:items-center justify-between gap-4">
            <div className="flex items-center gap-4 min-w-0">
              <ChannelAvatar
                displayName={localProfile?.display_name ?? 'Local Broadcaster'}
                avatarUrl={localProfile?.avatar_url ?? null}
                size="xl"
              />
              <div className="min-w-0 space-y-1">
                <h1 className="font-display text-2xl font-bold text-white truncate">
                  {localProfile?.display_name ?? 'Unnamed Channel'}
                </h1>
                <p className="text-xs font-mono text-slate-400 truncate">
                  {appState?.agent ?? 'Connecting identity...'}
                </p>
                <p className="text-xs text-slate-300 flex items-center gap-3">
                  <span className="inline-flex items-center gap-1">
                    <Users className="w-3.5 h-3.5 text-slate-400" aria-hidden="true" />
                    {socialAvailable ? `${followLists.followers.length} followers` : 'Followers unavailable'}
                  </span>
                  <span>{socialAvailable ? `${followLists.following.length} following` : 'Following unavailable'}</span>
                </p>
              </div>
            </div>
          </div>

          {socialAvailable ? (
            <form
              onSubmit={(e) => void handlePublishProfile(e)}
              className="rounded-2xl bg-[#13161F] border border-white/[0.08] p-6 space-y-4"
            >
              <div className="flex items-center gap-2">
                <UserCog className="w-4 h-4 text-blue-400" aria-hidden="true" />
                <h2 className="font-display text-base font-semibold text-white">
                  Publish Durable Channel Profile (Append-Only)
                </h2>
              </div>
              <div className="space-y-1.5">
                <label htmlFor="real-prof-name" className="block text-xs text-slate-200">
                  Display Name (max 64 bytes)
                </label>
                <input
                  id="real-prof-name"
                  type="text"
                  value={profileDisplayName}
                  onChange={(e) => setProfileDisplayName(e.target.value)}
                  className="w-full min-h-[44px] px-3.5 text-sm bg-[#0A0B0F] border border-white/[0.14] rounded-xl text-white"
                />
              </div>
              <div className="space-y-1.5">
                <label htmlFor="real-prof-bio" className="block text-xs text-slate-200">
                  Biography (max 512 bytes)
                </label>
                <textarea
                  id="real-prof-bio"
                  rows={3}
                  value={profileBio}
                  onChange={(e) => setProfileBio(e.target.value)}
                  className="w-full p-3.5 text-sm bg-[#0A0B0F] border border-white/[0.14] rounded-xl text-white"
                />
              </div>
              <div className="space-y-1.5">
                <label htmlFor="real-prof-avatar" className="block text-xs text-slate-200">
                  Avatar URL (optional, http:// or https://)
                </label>
                <input
                  id="real-prof-avatar"
                  type="url"
                  value={profileAvatarUrl}
                  onChange={(e) => setProfileAvatarUrl(e.target.value)}
                  placeholder="https://..."
                  className="w-full min-h-[44px] px-3.5 text-sm font-mono bg-[#0A0B0F] border border-white/[0.14] rounded-xl text-white"
                />
              </div>
              <button
                type="submit"
                disabled={busy || !profileDisplayName.trim()}
                className="min-h-[44px] px-5 rounded-xl text-sm font-semibold text-white bg-blue-600 hover:bg-blue-500 disabled:opacity-50 cursor-pointer"
              >
                Publish Profile to DHT
              </button>
            </form>
          ) : (
            <EmptyState
              tone="warning"
              icon={<User className="w-6 h-6" />}
              title="Durable Social DNA Unavailable"
              description="Connect moq_social to publish or view durable channel profiles."
            />
          )}
        </section>
      )}
    </div>
  );
};
