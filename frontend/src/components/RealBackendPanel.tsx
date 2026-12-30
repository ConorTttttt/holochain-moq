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
import { playWatchVideo } from '../api/watchVideo';
import { readWatchCredential, storeWatchCredential, type WatchCredential } from '../api/watchCredential';
import {
  AppStateView,
  DurableChannelProfile,
  EncoderBackend,
  RealBackendError,
  SessionView,
  SocialFollowLists,
  SocialModerationLists,
  StreamCapabilitiesView,
  SoundInputChange,
  SoundSource,
  StreamProfileId,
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
import { SHARE_SOUNDS, ShareSoundControl } from './ui/ShareSoundControl';
import { WatchAudioControls } from './ui/WatchAudioControls';
import { useWatchAudio } from '../audio/hooks';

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
  const [shareSound, setShareSound] = useState<SoundSource>('none');
  const [shareAccess, setShareAccess] = useState<'public' | 'allowed'>('public');
  const [allowedAgentsText, setAllowedAgentsText] = useState('');
  const [capabilities, setCapabilities] = useState<StreamCapabilitiesView | null>(null);
  const [shareProfile, setShareProfile] = useState<StreamProfileId>('standard');
  const [shareEncoder, setShareEncoder] = useState<EncoderBackend>('rav1e');
  const [shareKeyframeMs, setShareKeyframeMs] = useState<number>(333);
  const [sharePreset, setSharePreset] = useState<string>('');
  const [shareQuality, setShareQuality] = useState<string>('');
  const [allowExploratory, setAllowExploratory] = useState<boolean>(false);

  // Watch ownership credential (tab-scoped sessionStorage keyed by backend video URL)
  const videoUrl = client.videoWebSocketUrl();
  const watchCredential = useRef<WatchCredential | null | undefined>(undefined);
  if (watchCredential.current === undefined) watchCredential.current = readWatchCredential(videoUrl);
  const restoringWatch = useRef(watchCredential.current !== null);
  const isRefreshRecoveryRef = useRef(watchCredential.current !== null);
  const setWatchCredential = useCallback(
    (credential: WatchCredential | null) => {
      watchCredential.current = credential;
      storeWatchCredential(videoUrl, credential);
    },
    [videoUrl]
  );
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
    const presented = watchCredential.current;
    try {
      const st = await client.getState(presented?.token);
      if (!mounted.current || watchCredential.current !== presented) return;
      if (presented && (st.watch_owned !== true || st.watch?.watch_id !== presented.id)) {
        setWatchCredential(null);
      }
      if (restoringWatch.current) {
        restoringWatch.current = false;
        if (watchCredential.current) onSelectAppView('watch');
      }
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
      setBackendError(null);
      setLoading(false);
      // Restore playback as soon as state confirms ownership. Discovery can take
      // longer than the local state request and is independent of the video socket.
      if (st.state === 'watching') {
        void client.listSessions().then((sess) => {
          if (!mounted.current) return;
          setSessions(sess);
          if (st.agent) void refreshSocial(st.agent, sess);
        }, () => {});
        return;
      }
      const current = watchCredential.current;
      const sess = await client.listSessions();
      if (!mounted.current || watchCredential.current !== current) return;
      setSessions(sess);
      if (st.agent) {
        void refreshSocial(st.agent, sess);
      }
    } catch (err) {
      if (!mounted.current || watchCredential.current !== presented) return;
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
      if (mounted.current) setLoading(false);
    }
  }, [client, onSelectAppView, refreshSocial, setWatchCredential]);

  useEffect(() => {
    void refresh();
    void client.getCapabilities().then((caps) => {
      if (mounted.current) setCapabilities(caps);
    }, () => {});
    const id = window.setInterval(() => {
      void refresh();
    }, 2500);
    return () => window.clearInterval(id);
  }, [client, refresh]);

  const watch = appState?.state === 'watching' ? appState.watch : null;
  const ownedWatch = watch?.watch_id === watchCredential.current?.id ? watch : null;
  const activeWatchId = ownedWatch?.finished ? null : ownedWatch?.watch_id ?? null;
  const activeWatchToken =
    activeWatchId && watchCredential.current?.id === activeWatchId
      ? watchCredential.current.token
      : null;
  const watchAudio = useWatchAudio({
    audioUrl: client.audioWebSocketUrl(),
    token: activeWatchToken,
    watchId: activeWatchId,
    ownsWatch: () => Boolean(activeWatchId && watchCredential.current?.id === activeWatchId),
    available: Boolean(ownedWatch?.sound),
  });

  const workerVideoEnabled = new URLSearchParams(window.location.search).get('videoPipeline') === 'worker';
  const videoSurfaceVisible = !workerVideoEnabled || appView === 'watch';
  const evaluateVideoFrame = watchAudio.evaluateVideoFrame;
  useEffect(() => {
    const credential = watchCredential.current;
    if (!activeWatchId || !credential || credential.id !== activeWatchId) {
      setVideoStatus('Idle');
      return;
    }
    // The transferred surface belongs to this mount of the Watch view.
    if (!videoSurfaceVisible) return;

    const isRefreshRecovery = isRefreshRecoveryRef.current;
    isRefreshRecoveryRef.current = false;

    const canvas = canvasRef.current;
    return playWatchVideo({
      experimentalWorker: workerVideoEnabled && canvas ? { canvas, evaluateVideoFrame } : undefined,
      url: videoUrl,
      token: credential.token,
      ownsWatch: () => watchCredential.current === credential,
      evaluateVideoFrame,
      isRefreshRecovery,
      drawFrame(frame) {
        const canvas = canvasRef.current;
        if (!canvas) return;
        if (canvas.width !== frame.displayWidth || canvas.height !== frame.displayHeight) {
          canvas.width = frame.displayWidth;
          canvas.height = frame.displayHeight;
        }
        canvas.getContext('2d')?.drawImage(frame, 0, 0, canvas.width, canvas.height);
      },
      setStatus: setVideoStatus,
      onTelemetry(report) {
        void client.postWatchTelemetry(credential.id, credential.token, report).catch(() => {});
      },
    });
  }, [client, videoUrl, activeWatchId, activeWatchToken, workerVideoEnabled, videoSurfaceVisible, evaluateVideoFrame]);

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
      const parsedPreset = sharePreset.trim() !== '' ? Number(sharePreset) : undefined;
      const parsedQuality = shareQuality.trim() !== '' ? Number(shareQuality) : undefined;
      const next = await client.startShare({
        source: shareSource,
        sound: shareSound,
        access: shareAccess,
        allowed_agents,
        title: shareTitle.trim() || undefined,
        stream_config: {
          profile: shareProfile,
          encoder: shareEncoder,
          keyframe_interval_ms: shareKeyframeMs,
          ...(parsedPreset !== undefined && !Number.isNaN(parsedPreset) ? { preset: parsedPreset } : {}),
          ...(parsedQuality !== undefined && !Number.isNaN(parsedQuality) ? { quality: parsedQuality } : {}),
          ...(allowExploratory ? { allow_exploratory: true } : {}),
        },
      });
      setAppState(next);
      await refresh();
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleSetShareSound = async (change: SoundInputChange) => {
    const sessionId = appState?.share?.session_id;
    if (!sessionId) return;
    setActionError(null);
    try {
      setAppState(await client.setShareSound(sessionId, change));
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleStopShare = async () => {
    setActionError(null);
    setBusy(true);
    try {
      const next = await client.stopShare(appState?.share?.session_id);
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
      isRefreshRecoveryRef.current = false;
      const { watch_token, ...next } = await client.startWatch({ session_id: sessionId });
      if (watch_token && next.watch?.watch_id) {
        setWatchCredential({ id: next.watch.watch_id, token: watch_token });
      }
      setAppState(next);
      onSelectAppView('watch');
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const leavingWatch = useRef<WatchCredential | null>(null);
  const handleLeaveWatch = useCallback(async () => {
    const credential = watchCredential.current;
    if (!credential || credential.id !== ownedWatch?.watch_id || leavingWatch.current === credential) return;
    leavingWatch.current = credential;
    setActionError(null);
    setBusy(true);
    try {
      const next = await client.stopWatch(credential.id, credential.token);
      if (watchCredential.current === credential) {
        setWatchCredential(null);
        setAppState(next);
        await refresh();
      }
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
      if (err instanceof RealBackendError && (err.category === 'unauthorized' || err.category === 'not_found')) {
        await refresh();
      }
    } finally {
      leavingWatch.current = null;
      setBusy(false);
    }
  }, [client, ownedWatch?.watch_id, refresh, setWatchCredential]);

  useEffect(() => {
    if (ownedWatch?.finished) void handleLeaveWatch();
  }, [ownedWatch?.finished, handleLeaveWatch]);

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
          {ownedWatch && appView !== 'watch' && (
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
                  className="min-h-[44px] px-5 text-sm font-semibold text-white bg-blue-700 hover:bg-blue-600 rounded-xl cursor-pointer"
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
            {ownedWatch && (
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
                  audioControlsSlot={<WatchAudioControls {...watchAudio} />}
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
                {appState?.state === 'sharing' && !appState.share?.finished && (
                  <LiveBadge label="ON AIR" size="md" />
                )}
              </div>
              <p className="text-xs text-slate-400 mt-1">
                Publishes a genuine Holochain session and native AV1 MoQ/QUIC stream via <code className="font-mono">POST /api/share</code>.
              </p>
            </div>
            {appState?.state === 'sharing' && !appState.share?.finished && (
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
                      {appState.share.finished ? (
                        <span className="px-2.5 py-1 rounded-full text-xs font-semibold bg-white/[0.08] text-slate-200 border border-white/10">
                          Broadcast Ended
                        </span>
                      ) : (
                        <LiveBadge label={`LIVE · ${appState.share.state}`} size="md" />
                      )}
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
                  {appState.share.sound && !appState.share.finished && (
                    <ShareSoundControl
                      sound={appState.share.sound}
                      onChange={(change) => void handleSetShareSound(change)}
                    />
                  )}
                  {appState.share.effective_config && (
                    <div className="p-3.5 rounded-xl bg-[#0A0B0F] border border-white/[0.06] text-[11px] font-mono text-slate-300 flex flex-wrap gap-x-4 gap-y-1.5">
                      <span>
                        Profile: {appState.share.effective_config.profile}
                        {appState.share.effective_config.exploratory ? ' (exploratory)' : ''}
                      </span>
                      <span>
                        Output: {appState.share.effective_config.width}×{appState.share.effective_config.height}@{appState.share.effective_config.fps}fps
                      </span>
                      <span>
                        Encoder: {appState.share.effective_config.encoder}
                        {appState.share.effective_config.encoder_version ? ` ${appState.share.effective_config.encoder_version}` : ''}
                      </span>
                      <span>Preset: {appState.share.effective_config.preset}</span>
                      <span>
                        {appState.share.effective_config.quality_mode}: {appState.share.effective_config.quality_value}
                      </span>
                      <span>
                        Keyframe: {appState.share.effective_config.keyframe_interval_frames}f ({appState.share.effective_config.keyframe_interval_ms}ms)
                      </span>
                    </div>
                  )}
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
                  <div className="space-y-1.5">
                    <label
                      htmlFor="real-share-sound"
                      className="block text-xs font-medium text-slate-200"
                    >
                      Sound
                    </label>
                    <select
                      id="real-share-sound"
                      value={shareSound}
                      onChange={(e) => setShareSound(e.target.value as SoundSource)}
                      aria-describedby="real-share-sound-hint"
                      className="w-full min-h-[44px] px-3 text-sm bg-[#0A0B0F] border border-white/[0.14] rounded-xl text-white"
                    >
                      <option value="none">No sound</option>
                      {SHARE_SOUNDS.map(({ id, label }) => (
                        <option
                          key={id}
                          value={id}
                          disabled={!capabilities?.sound_sources?.includes(id)}
                        >
                          {label}
                        </option>
                      ))}
                    </select>
                    <p id="real-share-sound-hint" className="text-xs text-slate-400">
                      {SHARE_SOUNDS.find(({ id }) => id === shareSound)?.hint ??
                        'Viewers hear nothing unless you choose a sound.'}{' '}
                      You can mute it while sharing.
                    </p>
                  </div>
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                    <div className="space-y-1.5">
                      <label
                        htmlFor="real-share-profile"
                        className="block text-xs font-medium text-slate-200"
                      >
                        Quality Profile
                      </label>
                      <select
                        id="real-share-profile"
                        value={shareProfile}
                        onChange={(e) => setShareProfile(e.target.value as StreamProfileId)}
                        className="w-full min-h-[44px] px-3 text-sm bg-[#0A0B0F] border border-white/[0.14] rounded-xl text-white"
                      >
                        {(capabilities?.profiles ?? [
                          { id: 'low_bandwidth' as const, label: 'Low bandwidth (360p15)', width: 640, height: 360, fps: 15, exploratory: false },
                          { id: 'standard' as const, label: 'Standard (720p15)', width: 1280, height: 720, fps: 15, exploratory: false },
                          { id: 'smooth' as const, label: 'Smooth (720p30)', width: 1280, height: 720, fps: 30, exploratory: false },
                          { id: 'high_quality' as const, label: 'High quality (1080p30)', width: 1920, height: 1080, fps: 30, exploratory: false },
                          { id: 'high_performance' as const, label: 'High performance (1080p60 — exploratory)', width: 1920, height: 1080, fps: 60, exploratory: true },
                        ]).map((p) => (
                          <option
                            key={p.id}
                            value={p.id}
                            disabled={p.exploratory && !allowExploratory}
                          >
                            {p.label}
                          </option>
                        ))}
                      </select>
                    </div>
                    <div className="space-y-1.5">
                      <label
                        htmlFor="real-share-encoder"
                        className="block text-xs font-medium text-slate-200"
                      >
                        AV1 Encoder
                      </label>
                      <select
                        id="real-share-encoder"
                        value={shareEncoder}
                        onChange={(e) => {
                          setShareEncoder(e.target.value as EncoderBackend);
                          setSharePreset('');
                          setShareQuality('');
                        }}
                        className="w-full min-h-[44px] px-3 text-sm bg-[#0A0B0F] border border-white/[0.14] rounded-xl text-white"
                      >
                        {(capabilities?.encoders ?? [
                          { id: 'rav1e' as const, label: 'rav1e (pure Rust AV1 — default)', available: true, reason: null },
                        ]).map((enc) => (
                          <option key={enc.id} value={enc.id} disabled={!enc.available}>
                            {enc.label}{enc.available ? '' : ' (unavailable)'}
                          </option>
                        ))}
                      </select>
                    </div>
                  </div>
                  <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
                    <div className="space-y-1.5">
                      <label
                        htmlFor="real-share-keyframe"
                        className="block text-xs font-medium text-slate-200"
                      >
                        Keyframe Interval
                      </label>
                      <select
                        id="real-share-keyframe"
                        value={shareKeyframeMs}
                        onChange={(e) => setShareKeyframeMs(Number(e.target.value))}
                        className="w-full min-h-[44px] px-3 text-sm bg-[#0A0B0F] border border-white/[0.14] rounded-xl text-white"
                      >
                        <option value={333}>333 ms (default)</option>
                        <option value={500}>500 ms</option>
                        <option value={1000}>1000 ms (1 s)</option>
                        <option value={2000}>2000 ms (2 s)</option>
                      </select>
                    </div>
                    <div className="space-y-1.5">
                      <label
                        htmlFor="real-share-preset"
                        className="block text-xs font-medium text-slate-200"
                      >
                        Preset ({shareEncoder === 'svt_av1' ? '0–13, def 10' : '0–10, def 10'})
                      </label>
                      <input
                        id="real-share-preset"
                        type="number"
                        min={0}
                        max={shareEncoder === 'svt_av1' ? 13 : 10}
                        value={sharePreset}
                        onChange={(e) => setSharePreset(e.target.value)}
                        placeholder="10"
                        className="w-full min-h-[44px] px-3.5 text-sm bg-[#0A0B0F] border border-white/[0.14] rounded-xl text-white"
                      />
                    </div>
                    <div className="space-y-1.5">
                      <label
                        htmlFor="real-share-quality"
                        className="block text-xs font-medium text-slate-200"
                      >
                        {shareEncoder === 'svt_av1' ? 'CRF (1–63, def 35)' : 'Quantizer (0–255, def 60)'}
                      </label>
                      <input
                        id="real-share-quality"
                        type="number"
                        min={shareEncoder === 'svt_av1' ? 1 : 0}
                        max={shareEncoder === 'svt_av1' ? 63 : 255}
                        value={shareQuality}
                        onChange={(e) => setShareQuality(e.target.value)}
                        placeholder={shareEncoder === 'svt_av1' ? '35' : '60'}
                        className="w-full min-h-[44px] px-3.5 text-sm bg-[#0A0B0F] border border-white/[0.14] rounded-xl text-white"
                      />
                    </div>
                  </div>
                  <label className="inline-flex items-center gap-2 text-xs text-slate-300 cursor-pointer">
                    <input
                      type="checkbox"
                      checked={allowExploratory}
                      onChange={(e) => {
                        const next = e.target.checked;
                        setAllowExploratory(next);
                        if (!next && shareProfile === 'high_performance') {
                          setShareProfile('standard');
                        }
                      }}
                      className="rounded border-white/20 bg-[#0A0B0F]"
                    />
                    <span>Enable exploratory profiles (&gt;30 FPS, e.g. 1080p60 — experimental)</span>
                  </label>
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
                        aria-describedby="real-allowed-agents-hint"
                        className="w-full p-3 text-xs font-mono bg-[#0A0B0F] border border-white/[0.14] rounded-xl text-white"
                      />
                      <p id="real-allowed-agents-hint" className="text-xs text-slate-400">
                        The list stays on this computer. Everyone on the network can still see that
                        you are sharing, the title and your address.
                      </p>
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
