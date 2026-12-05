import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  AlertTriangle,
  Ban,
  Heart,
  Lock,
  Radio,
  RefreshCw,
  Server,
  ShieldAlert,
  ShieldCheck,
  Square,
  Tag,
  Tv,
  UserCog,
  Users,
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
  StreamProfileId,
} from '../api/types';
import { AppView } from './TopBar';

interface RealBackendPanelProps {
  client: RealBackendClient;
  appView: AppView;
  onSelectAppView: (view: AppView) => void;
  onSwitchToSimulation: () => void;
}

export const RealBackendPanel: React.FC<RealBackendPanelProps> = ({
  client,
  appView,
  onSelectAppView,
  onSwitchToSimulation,
}) => {
  const [appState, setAppState] = useState<AppStateView | null>(null);
  const [sessions, setSessions] = useState<SessionView[]>([]);
  const [backendError, setBackendError] = useState<RealBackendError | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);

  // Durable social state (strictly from /api/social/*; never simulated)
  const [socialAvailable, setSocialAvailable] = useState<boolean>(true);
  const [socialNotice, setSocialNotice] = useState<string | null>(null);
  const [localProfile, setLocalProfile] = useState<DurableChannelProfile | null>(null);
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
  const [capabilities, setCapabilities] = useState<StreamCapabilitiesView | null>(null);
  const [shareProfile, setShareProfile] = useState<StreamProfileId>('standard');
  const [shareEncoder, setShareEncoder] = useState<EncoderBackend>('rav1e');
  const [shareKeyframeMs, setShareKeyframeMs] = useState<number>(333);
  const [sharePreset, setSharePreset] = useState<string>('');
  const [shareQuality, setShareQuality] = useState<string>('');
  const [allowExploratory, setAllowExploratory] = useState<boolean>(false);

  const videoUrl = client.videoWebSocketUrl();
  const watchCredential = useRef<WatchCredential | null | undefined>(undefined);
  if (watchCredential.current === undefined) watchCredential.current = readWatchCredential(videoUrl);
  const restoringWatch = useRef(watchCredential.current !== null);
  const setWatchCredential = useCallback((credential: WatchCredential | null) => {
    watchCredential.current = credential;
    storeWatchCredential(videoUrl, credential);
  }, [videoUrl]);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const [videoStatus, setVideoStatus] = useState<string>('Idle');

  const refreshSocial = useCallback(
    async (agent: string, discoveredSessions: SessionView[]) => {
      try {
        const [prof, follows, mods] = await Promise.all([
          client.getProfile(agent),
          client.getFollowLists(agent),
          client.getModerationLists(agent),
        ]);
        setSocialAvailable(true);
        setSocialNotice(null);
        setLocalProfile(prof);
        setFollowLists(follows);
        setModerationLists(mods);
        if (prof && !profileDisplayName) {
          setProfileDisplayName(prof.display_name);
          setProfileBio(prof.bio);
          setProfileAvatarUrl(prof.avatar_url ?? '');
        }
        // Fetch profiles for discovered publishers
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
        if (err instanceof RealBackendError && err.category === 'service_unavailable') {
          setSocialAvailable(false);
          setSocialNotice(err.message);
        }
      }
    },
    [client, profileDisplayName]
  );

  const refresh = useCallback(async () => {
    const presented = watchCredential.current;
    try {
      const st = await client.getState(presented?.token);
      if (watchCredential.current !== presented) return;
      if (presented && (st.watch_owned !== true || st.watch?.watch_id !== presented.id)) {
        setWatchCredential(null);
      }
      if (restoringWatch.current) {
        restoringWatch.current = false;
        if (watchCredential.current) onSelectAppView('watch');
      }
      setAppState(st);
      setBackendError(null);
      setLoading(false);
      // Restore playback as soon as state confirms ownership. Discovery can take
      // longer than the local state request and is independent of the video socket.
      if (st.state === 'watching') {
        void client.listSessions().then(setSessions, () => {});
        return;
      }
      const current = watchCredential.current;
      const sess = await client.listSessions();
      if (watchCredential.current !== current) return;
      setSessions(sess);
      if (st.agent) {
        void refreshSocial(st.agent, sess);
      }
    } catch (err) {
      if (watchCredential.current !== presented) return;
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
      setAppState(null);
      setSessions([]);
    } finally {
      setLoading(false);
    }
  }, [client, onSelectAppView, refreshSocial, setWatchCredential]);

  useEffect(() => {
    void refresh();
    void client.getCapabilities().then(setCapabilities, () => {});
    const id = window.setInterval(() => {
      void refresh();
    }, 2500);
    return () => window.clearInterval(id);
  }, [client, refresh]);

  const watch = appState?.state === 'watching' ? appState.watch : null;
  const ownedWatch = watch?.watch_id === watchCredential.current?.id ? watch : null;
  const activeWatchId = ownedWatch?.finished ? null : ownedWatch?.watch_id ?? null;

  useEffect(() => {
    const credential = watchCredential.current;
    if (!activeWatchId || !credential) {
      setVideoStatus('Idle');
      return;
    }

    return playWatchVideo({
      url: videoUrl,
      token: credential.token,
      ownsWatch: () => watchCredential.current === credential,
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
  }, [client, videoUrl, activeWatchId]);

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

  const statusTone = useMemo(() => {
    if (backendError) return 'border-red-500/30 bg-red-500/10 text-red-200';
    if (appState?.state === 'sharing' && !appState.share?.finished)
      return 'border-emerald-500/30 bg-emerald-500/10 text-emerald-200';
    if (appState?.state === 'watching')
      return 'border-blue-500/30 bg-blue-500/10 text-blue-200';
    return 'border-white/10 bg-[#121721] text-slate-200';
  }, [backendError, appState?.state, appState?.share?.finished]);

  return (
    <div className="space-y-6">
      {/* Real Backend Status Bar */}
      <section
        className={`rounded-xl border p-4 flex flex-col sm:flex-row sm:items-center justify-between gap-3 ${statusTone}`}
      >
        <div className="flex items-start gap-3 min-w-0">
          <Server className="w-5 h-5 mt-0.5 shrink-0" aria-hidden="true" />
          <div className="min-w-0">
            <div className="text-sm font-semibold">
              {backendError
                ? 'Real Backend Unavailable (No Simulation Fallback)'
                : loading
                  ? 'Connecting to Holochain MoQ app-web...'
                  : `Connected to Real Backend · State: ${appState?.state ?? 'unknown'}${
                      localProfile ? ` · ${localProfile.display_name}` : ''
                    }`}
            </div>
            <div className="text-xs opacity-80 font-mono truncate">
              {backendError
                ? backendError.message
                : appState?.agent
                  ? `AgentPubKey: ${appState.agent}`
                  : 'Waiting for Holochain identity...'}
            </div>
          </div>
        </div>
        <div className="flex items-center gap-2 shrink-0">
          <button
            type="button"
            onClick={() => void refresh()}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium bg-white/10 hover:bg-white/15 rounded-lg transition-colors cursor-pointer"
          >
            <RefreshCw className="w-3.5 h-3.5" aria-hidden="true" />
            <span>Refresh</span>
          </button>
          {backendError && (
            <button
              type="button"
              onClick={onSwitchToSimulation}
              className="inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium bg-amber-500/20 hover:bg-amber-500/30 text-amber-100 border border-amber-400/30 rounded-lg transition-colors cursor-pointer"
            >
              <span>Switch to Simulation</span>
            </button>
          )}
        </div>
      </section>

      {!backendError && !socialAvailable && socialNotice && (
        <div className="rounded-xl border border-amber-500/30 bg-amber-500/10 px-4 py-3 text-xs text-amber-200 flex items-center gap-2">
          <AlertTriangle className="w-4 h-4 shrink-0" aria-hidden="true" />
          <span>Durable Social DNA status: {socialNotice}</span>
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

      {!backendError && appView === 'browse' && (
        <div className="space-y-6">
          <section className="space-y-4">
            <div className="flex items-center justify-between gap-3 flex-wrap">
              <div>
                <h1 className="font-display text-2xl font-bold text-white">
                  Discovered Holochain Sessions
                </h1>
                <p className="text-sm text-slate-400">
                  Live sessions from <code className="font-mono">moq_directory</code> enriched with durable profiles &amp; follows from <code className="font-mono">moq_social</code>.
                </p>
              </div>
              <button
                type="button"
                onClick={() => onSelectAppView('studio')}
                className="inline-flex items-center gap-2 px-4 py-2 text-sm font-medium text-white bg-blue-600 hover:bg-blue-500 rounded-lg transition-colors cursor-pointer"
              >
                <Radio className="w-4 h-4" aria-hidden="true" />
                <span>Open Broadcaster Studio</span>
              </button>
            </div>

            {sessions.length === 0 ? (
              <div className="rounded-xl border border-white/10 bg-[#121721] p-8 text-center space-y-2">
                <p className="text-sm text-slate-300 font-medium">
                  No active Holochain sessions discovered yet.
                </p>
                <p className="text-xs text-slate-400">
                  Start a broadcast in Studio or connect another peer on the same Holochain DHT.
                </p>
              </div>
            ) : (
              <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-4">
                {sessions.map((s) => {
                  const prof = profilesByAgent[s.publisher];
                  const isFollowed = followLists.following.includes(s.publisher);
                  const isSelf = appState?.agent === s.publisher;
                  return (
                    <div
                      key={s.session_id}
                      className="rounded-xl border border-white/10 bg-[#121721] p-5 space-y-3 flex flex-col justify-between"
                    >
                      <div className="space-y-2">
                        <div className="flex items-center justify-between gap-2">
                          <span className="inline-flex items-center gap-1.5 px-2 py-0.5 text-[11px] font-semibold rounded bg-red-500/20 text-red-300">
                            LIVE · {s.source}
                          </span>
                          {s.private && (
                            <span className="inline-flex items-center gap-1 text-[11px] text-amber-300">
                              <Lock className="w-3 h-3" aria-hidden="true" />
                              Invite-Only
                            </span>
                          )}
                        </div>
                        <h2 className="text-base font-semibold text-white truncate">
                          {s.title || 'Untitled Broadcast'}
                        </h2>
                        <p className="text-xs text-slate-300 truncate">
                          {prof ? prof.display_name : s.publisher}
                        </p>
                        <p className="text-[11px] font-mono text-slate-500 truncate">
                          Session: {s.session_id}
                        </p>
                      </div>
                      <div className="flex items-center gap-2">
                        <button
                          type="button"
                          disabled={busy || appState?.state !== 'ready'}
                          onClick={() => void handleJoinSession(s.session_id)}
                          className="flex-1 inline-flex items-center justify-center gap-2 px-3 py-2 text-xs font-semibold text-white bg-blue-600 hover:bg-blue-500 disabled:opacity-50 rounded-lg transition-colors cursor-pointer"
                        >
                          <Tv className="w-3.5 h-3.5" aria-hidden="true" />
                          <span>Watch</span>
                        </button>
                        {socialAvailable && !isSelf && (
                          <button
                            type="button"
                            disabled={busy}
                            onClick={() => void handleToggleFollow(s.publisher)}
                            className={`inline-flex items-center gap-1.5 px-3 py-2 text-xs font-medium rounded-lg border transition-colors cursor-pointer ${
                              isFollowed
                                ? 'bg-pink-500/20 text-pink-200 border-pink-500/35'
                                : 'bg-white/[0.06] text-slate-200 border-white/10 hover:bg-white/[0.12]'
                            }`}
                          >
                            <Heart className="w-3.5 h-3.5" aria-hidden="true" />
                            <span>{isFollowed ? 'Following' : 'Follow'}</span>
                          </button>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </section>

          {/* Durable Category Browse (moq_social) */}
          {socialAvailable && (
            <section className="rounded-xl border border-white/10 bg-[#121721] p-5 space-y-4">
              <div className="flex items-center justify-between flex-wrap gap-2">
                <div className="flex items-center gap-2">
                  <Tag className="w-4 h-4 text-blue-400" aria-hidden="true" />
                  <h2 className="text-sm font-semibold text-white">
                    Category Index (Durable Social DNA)
                  </h2>
                </div>
                <span className="text-xs text-slate-400 font-mono">
                  Following: {followLists.following.length} · Followers: {followLists.followers.length}
                </span>
              </div>
              <form
                onSubmit={(e) => void handleBrowseCategory(e)}
                className="flex flex-wrap items-center gap-2"
              >
                <input
                  type="text"
                  value={categorySlugInput}
                  onChange={(e) => setCategorySlugInput(e.target.value)}
                  placeholder="canonical slug, e.g. rust-dev"
                  className="px-3 py-1.5 text-xs font-mono bg-[#0B0E14] border border-white/15 rounded-lg text-white"
                />
                <button
                  type="submit"
                  className="px-3 py-1.5 text-xs font-medium text-white bg-blue-600 hover:bg-blue-500 rounded-lg cursor-pointer"
                >
                  Query Category
                </button>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handleTagSelfCategory()}
                  className="px-3 py-1.5 text-xs font-medium text-slate-200 bg-white/[0.08] hover:bg-white/[0.15] rounded-lg cursor-pointer"
                >
                  Tag My Channel
                </button>
              </form>
              {categoryResults !== null && (
                <div className="text-xs text-slate-300 space-y-1">
                  <div className="text-slate-400">
                    Channels in <code className="font-mono">{categorySlugInput}</code> ({categoryResults.length}):
                  </div>
                  {categoryResults.length === 0 ? (
                    <div className="text-slate-500">None registered yet.</div>
                  ) : (
                    <ul className="space-y-1 font-mono text-[11px]">
                      {categoryResults.map((agent) => (
                        <li key={agent} className="truncate">
                          {agent}
                        </li>
                      ))}
                    </ul>
                  )}
                </div>
              )}
            </section>
          )}
        </div>
      )}

      {!backendError && appView === 'studio' && (
        <div className="grid grid-cols-1 xl:grid-cols-2 gap-6 items-start">
          {/* Broadcast Control */}
          <section className="rounded-xl border border-white/10 bg-[#121721] p-6 space-y-5">
            <div className="flex items-center justify-between gap-3">
              <div>
                <h1 className="font-display text-xl font-bold text-white">
                  Real Broadcaster Studio
                </h1>
                <p className="text-xs text-slate-400">
                  Publishes a real Holochain session and MoQ/QUIC AV1 stream via <code className="font-mono">POST /api/share</code>.
                </p>
              </div>
              {appState?.state === 'sharing' && !appState.share?.finished && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handleStopShare()}
                  className="inline-flex items-center gap-2 px-4 py-2 text-xs font-semibold text-white bg-red-600 hover:bg-red-500 disabled:opacity-50 rounded-lg transition-colors cursor-pointer"
                >
                  <Square className="w-3.5 h-3.5 fill-current" aria-hidden="true" />
                  <span>End Broadcast</span>
                </button>
              )}
            </div>

            {appState?.share ? (
              <div className={`rounded-lg border p-4 space-y-2 text-xs ${
                appState.share.finished ? 'border-white/10 bg-white/5' : 'border-emerald-500/30 bg-emerald-500/10'
              }`}>
                <div className="font-semibold">
                  {appState.share.finished ? 'Broadcast ended' : `Broadcast (${appState.share.state})`}
                </div>
                <div className="font-mono text-slate-200">
                  Session: {appState.share.session_id}
                </div>
                <div className="flex flex-wrap gap-4 text-slate-300">
                  <span>Source: {appState.share.source}</span>
                  <span>Access: {appState.share.access}</span>
                  <span className="inline-flex items-center gap-1">
                    <Users className="w-3.5 h-3.5" aria-hidden="true" />
                    Viewers: {appState.share.viewers ?? 0}
                  </span>
                  <span>Objects: {appState.share.objects_published ?? 0}</span>
                </div>
                {appState.share.effective_config && (
                  <div className="pt-2 border-t border-white/10 text-[11px] font-mono text-slate-300 flex flex-wrap gap-x-4 gap-y-1">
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
                <div>
                  <label className="block text-xs font-medium text-slate-300 mb-1">
                    Stream Title
                  </label>
                  <input
                    type="text"
                    value={shareTitle}
                    onChange={(e) => setShareTitle(e.target.value)}
                    placeholder="e.g. Live Holochain MoQ Screen Share"
                    className="w-full px-3 py-2 text-sm bg-[#0B0E14] border border-white/15 rounded-lg text-white"
                  />
                </div>
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                  <div>
                    <label className="block text-xs font-medium text-slate-300 mb-1">
                      Capture Source
                    </label>
                    <select
                      value={shareSource}
                      onChange={(e) =>
                        setShareSource(e.target.value as 'screen' | 'synthetic')
                      }
                      className="w-full px-3 py-2 text-sm bg-[#0B0E14] border border-white/15 rounded-lg text-white"
                    >
                      <option value="synthetic">Synthetic Test Pattern (AV1)</option>
                      <option value="screen">Linux Screen Capture (AV1)</option>
                    </select>
                  </div>
                  <div>
                    <label className="block text-xs font-medium text-slate-300 mb-1">
                      Admission Policy
                    </label>
                    <select
                      value={shareAccess}
                      onChange={(e) =>
                        setShareAccess(e.target.value as 'public' | 'allowed')
                      }
                      className="w-full px-3 py-2 text-sm bg-[#0B0E14] border border-white/15 rounded-lg text-white"
                    >
                      <option value="public">Public (Anyone)</option>
                      <option value="allowed">Invite-Only (Allowlist)</option>
                    </select>
                  </div>
                </div>
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                  <div>
                    <label className="block text-xs font-medium text-slate-300 mb-1">
                      Quality Profile
                    </label>
                    <select
                      value={shareProfile}
                      onChange={(e) => setShareProfile(e.target.value as StreamProfileId)}
                      className="w-full px-3 py-2 text-sm bg-[#0B0E14] border border-white/15 rounded-lg text-white"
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
                  <div>
                    <label className="block text-xs font-medium text-slate-300 mb-1">
                      AV1 Encoder
                    </label>
                    <select
                      value={shareEncoder}
                      onChange={(e) => {
                        setShareEncoder(e.target.value as EncoderBackend);
                        setSharePreset('');
                        setShareQuality('');
                      }}
                      className="w-full px-3 py-2 text-sm bg-[#0B0E14] border border-white/15 rounded-lg text-white"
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
                  <div>
                    <label className="block text-xs font-medium text-slate-300 mb-1">
                      Keyframe Interval
                    </label>
                    <select
                      value={shareKeyframeMs}
                      onChange={(e) => setShareKeyframeMs(Number(e.target.value))}
                      className="w-full px-3 py-2 text-sm bg-[#0B0E14] border border-white/15 rounded-lg text-white"
                    >
                      <option value={333}>333 ms (default)</option>
                      <option value={500}>500 ms</option>
                      <option value={1000}>1000 ms (1 s)</option>
                      <option value={2000}>2000 ms (2 s)</option>
                    </select>
                  </div>
                  <div>
                    <label className="block text-xs font-medium text-slate-300 mb-1">
                      Preset ({shareEncoder === 'svt_av1' ? '0–13, def 10' : '0–10, def 10'})
                    </label>
                    <input
                      type="number"
                      min={0}
                      max={shareEncoder === 'svt_av1' ? 13 : 10}
                      value={sharePreset}
                      onChange={(e) => setSharePreset(e.target.value)}
                      placeholder="10"
                      className="w-full px-3 py-2 text-sm bg-[#0B0E14] border border-white/15 rounded-lg text-white"
                    />
                  </div>
                  <div>
                    <label className="block text-xs font-medium text-slate-300 mb-1">
                      {shareEncoder === 'svt_av1' ? 'CRF (1–63, def 35)' : 'Quantizer (0–255, def 60)'}
                    </label>
                    <input
                      type="number"
                      min={shareEncoder === 'svt_av1' ? 1 : 0}
                      max={shareEncoder === 'svt_av1' ? 63 : 255}
                      value={shareQuality}
                      onChange={(e) => setShareQuality(e.target.value)}
                      placeholder={shareEncoder === 'svt_av1' ? '35' : '60'}
                      className="w-full px-3 py-2 text-sm bg-[#0B0E14] border border-white/15 rounded-lg text-white"
                    />
                  </div>
                </div>
                <label className="inline-flex items-center gap-2 text-xs text-slate-400 cursor-pointer">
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
                    className="rounded border-white/20 bg-[#0B0E14]"
                  />
                  <span>Enable exploratory profiles (&gt;30 FPS, e.g. 1080p60 — experimental)</span>
                </label>
                {shareAccess === 'allowed' && (
                  <div>
                    <label className="block text-xs font-medium text-slate-300 mb-1">
                      Allowed AgentPubKeys (comma or newline separated)
                    </label>
                    <textarea
                      rows={3}
                      value={allowedAgentsText}
                      onChange={(e) => setAllowedAgentsText(e.target.value)}
                      placeholder="uhCAk..."
                      className="w-full px-3 py-2 text-xs font-mono bg-[#0B0E14] border border-white/15 rounded-lg text-white"
                    />
                  </div>
                )}
                <button
                  type="submit"
                  disabled={busy || appState?.state !== 'ready'}
                  className="inline-flex items-center gap-2 px-4 py-2 text-sm font-semibold text-white bg-emerald-600 hover:bg-emerald-500 disabled:opacity-50 rounded-lg transition-colors cursor-pointer"
                >
                  <Radio className="w-4 h-4" aria-hidden="true" />
                  <span>Start Real Broadcast</span>
                </button>
              </form>
            )}
          </section>

          {/* Durable Profile & Moderation (moq_social) */}
          {socialAvailable && (
            <div className="space-y-6">
              <section className="rounded-xl border border-white/10 bg-[#121721] p-6 space-y-4">
                <div className="flex items-center gap-2">
                  <UserCog className="w-4 h-4 text-blue-400" aria-hidden="true" />
                  <h2 className="text-sm font-semibold text-white">
                    Durable Channel Profile (Append-Only)
                  </h2>
                </div>
                <form onSubmit={(e) => void handlePublishProfile(e)} className="space-y-3">
                  <div>
                    <label className="block text-xs text-slate-300 mb-1">
                      Display Name (max 64 bytes)
                    </label>
                    <input
                      type="text"
                      value={profileDisplayName}
                      onChange={(e) => setProfileDisplayName(e.target.value)}
                      placeholder="Your broadcaster name"
                      className="w-full px-3 py-2 text-sm bg-[#0B0E14] border border-white/15 rounded-lg text-white"
                    />
                  </div>
                  <div>
                    <label className="block text-xs text-slate-300 mb-1">
                      Bio (max 512 bytes)
                    </label>
                    <textarea
                      rows={2}
                      value={profileBio}
                      onChange={(e) => setProfileBio(e.target.value)}
                      placeholder="About your channel..."
                      className="w-full px-3 py-2 text-sm bg-[#0B0E14] border border-white/15 rounded-lg text-white"
                    />
                  </div>
                  <div>
                    <label className="block text-xs text-slate-300 mb-1">
                      Avatar URL (optional, http:// or https://)
                    </label>
                    <input
                      type="text"
                      value={profileAvatarUrl}
                      onChange={(e) => setProfileAvatarUrl(e.target.value)}
                      placeholder="https://..."
                      className="w-full px-3 py-2 text-xs font-mono bg-[#0B0E14] border border-white/15 rounded-lg text-white"
                    />
                  </div>
                  <button
                    type="submit"
                    disabled={busy || !profileDisplayName.trim()}
                    className="px-4 py-2 text-xs font-semibold text-white bg-blue-600 hover:bg-blue-500 disabled:opacity-50 rounded-lg cursor-pointer"
                  >
                    Publish Profile to DHT
                  </button>
                </form>
              </section>

              <section className="rounded-xl border border-white/10 bg-[#121721] p-6 space-y-4">
                <div className="flex items-center gap-2">
                  <ShieldCheck className="w-4 h-4 text-emerald-400" aria-hidden="true" />
                  <h2 className="text-sm font-semibold text-white">
                    Channel Moderators &amp; Durable Bans
                  </h2>
                </div>
                <div className="flex flex-wrap gap-2">
                  <input
                    type="text"
                    value={modTargetAgent}
                    onChange={(e) => setModTargetAgent(e.target.value)}
                    placeholder="Target AgentPubKey (uhCAk...)"
                    className="flex-1 min-w-[200px] px-3 py-1.5 text-xs font-mono bg-[#0B0E14] border border-white/15 rounded-lg text-white"
                  />
                  <button
                    type="button"
                    disabled={busy || !modTargetAgent.trim()}
                    onClick={() => void handleModAction('assign_mod', modTargetAgent)}
                    className="px-3 py-1.5 text-xs font-medium text-white bg-blue-600 hover:bg-blue-500 disabled:opacity-50 rounded-lg cursor-pointer"
                  >
                    Assign Mod
                  </button>
                  <button
                    type="button"
                    disabled={busy || !modTargetAgent.trim()}
                    onClick={() => void handleModAction('ban', modTargetAgent)}
                    className="inline-flex items-center gap-1 px-3 py-1.5 text-xs font-medium text-white bg-red-600 hover:bg-red-500 disabled:opacity-50 rounded-lg cursor-pointer"
                  >
                    <Ban className="w-3.5 h-3.5" aria-hidden="true" />
                    <span>Ban</span>
                  </button>
                </div>

                <div className="grid grid-cols-1 sm:grid-cols-2 gap-4 text-xs">
                  <div className="space-y-1.5">
                    <div className="font-medium text-slate-300">
                      Moderators ({moderationLists.moderators.length})
                    </div>
                    {moderationLists.moderators.length === 0 ? (
                      <div className="text-slate-500">None assigned</div>
                    ) : (
                      moderationLists.moderators.map((m) => (
                        <div
                          key={m}
                          className="flex items-center justify-between gap-2 bg-[#0B0E14] px-2.5 py-1.5 rounded border border-white/10"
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
                    <div className="font-medium text-slate-300">
                      Durable Bans ({moderationLists.banned.length})
                    </div>
                    {moderationLists.banned.length === 0 ? (
                      <div className="text-slate-500">None banned</div>
                    ) : (
                      moderationLists.banned.map((b) => (
                        <div
                          key={b}
                          className="flex items-center justify-between gap-2 bg-[#0B0E14] px-2.5 py-1.5 rounded border border-white/10"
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
            </div>
          )}
        </div>
      )}

      {!backendError && appView === 'watch' && (
        <section className="space-y-4">
          <div className="flex items-center justify-between">
            <div>
              <h1 className="font-display text-xl font-bold text-white">
                Live MoQ Stream Viewer
              </h1>
              <p className="text-xs text-slate-400 font-mono">
                {appState?.watch?.session_id
                  ? `Session ${appState.watch.session_id} · ${appState.watch.state} · ${videoStatus}`
                  : 'No active watch session. Choose a live stream in Browse.'}
              </p>
            </div>
            {ownedWatch && (
              <button
                type="button"
                disabled={busy}
                onClick={() => void handleLeaveWatch()}
                className="px-3.5 py-2 text-xs font-semibold text-white bg-red-600 hover:bg-red-500 disabled:opacity-50 rounded-lg transition-colors cursor-pointer"
              >
                Leave Stream
              </button>
            )}
          </div>

          <div className="rounded-xl border border-white/10 bg-black aspect-video w-full max-w-4xl overflow-hidden flex items-center justify-center relative">
            <canvas ref={canvasRef} className="w-full h-full object-contain" />
            {!appState?.watch && (
              <div className="absolute inset-0 flex flex-col items-center justify-center gap-3 text-slate-400">
                <Tv className="w-8 h-8 opacity-50" aria-hidden="true" />
                <p className="text-sm">Select a live session in Browse to start watching.</p>
                <button
                  type="button"
                  onClick={() => onSelectAppView('browse')}
                  className="px-3 py-1.5 text-xs font-medium text-white bg-blue-600 hover:bg-blue-500 rounded-lg cursor-pointer"
                >
                  Browse Live Sessions
                </button>
              </div>
            )}
          </div>
        </section>
      )}
    </div>
  );
};
