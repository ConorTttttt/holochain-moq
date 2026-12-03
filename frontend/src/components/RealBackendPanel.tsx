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
import {
  AppStateView,
  DurableChannelProfile,
  RealBackendError,
  SessionView,
  SocialFollowLists,
  SocialModerationLists,
} from '../api/types';
import { AppView } from './TopBar';

interface RealBackendPanelProps {
  client: RealBackendClient;
  appView: AppView;
  onSelectAppView: (view: AppView) => void;
  onSwitchToSimulation: () => void;
}

const AV1_CODEC = 'av01.0.08M.08';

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

  // Watch ownership token (in memory only for this tab)
  const watchTokenRef = useRef<string | null>(null);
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
    try {
      const [st, sess] = await Promise.all([
        client.getState(watchTokenRef.current),
        client.listSessions(),
      ]);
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
      setAppState(null);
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

  const statusTone = useMemo(() => {
    if (backendError) return 'border-red-500/30 bg-red-500/10 text-red-200';
    if (appState?.state === 'sharing')
      return 'border-emerald-500/30 bg-emerald-500/10 text-emerald-200';
    if (appState?.state === 'watching')
      return 'border-blue-500/30 bg-blue-500/10 text-blue-200';
    return 'border-white/10 bg-[#121721] text-slate-200';
  }, [backendError, appState?.state]);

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
              {appState?.state === 'sharing' && (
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
              <div className="rounded-lg border border-emerald-500/30 bg-emerald-500/10 p-4 space-y-2 text-xs">
                <div className="font-semibold text-emerald-200">
                  Broadcast Active ({appState.share.state})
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
            {appState?.watch && (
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
