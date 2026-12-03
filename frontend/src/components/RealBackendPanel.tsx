import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  AlertTriangle,
  Lock,
  Radio,
  RefreshCw,
  Server,
  ShieldAlert,
  Square,
  Tv,
  Users,
} from 'lucide-react';
import { RealBackendClient } from '../api/realBackendClient';
import {
  AppStateView,
  RealBackendError,
  SessionView,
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

  // Broadcaster studio form state
  const [shareTitle, setShareTitle] = useState('');
  const [shareSource, setShareSource] = useState<'screen' | 'synthetic'>('synthetic');
  const [shareAccess, setShareAccess] = useState<'public' | 'allowed'>('public');
  const [allowedAgentsText, setAllowedAgentsText] = useState('');

  // Watch ownership token (in memory only for this tab)
  const watchTokenRef = useRef<string | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const [videoStatus, setVideoStatus] = useState<string>('Idle');

  const refresh = useCallback(async () => {
    try {
      const [st, sess] = await Promise.all([
        client.getState(watchTokenRef.current),
        client.listSessions(),
      ]);
      setAppState(st);
      setSessions(sess);
      setBackendError(null);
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
  }, [client]);

  useEffect(() => {
    void refresh();
    const id = window.setInterval(() => {
      void refresh();
    }, 2000);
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
      `holochain-moq-watch.${watchTokenRef.current}`,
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
        // EpochStarted: [0x02, epoch:u32 BE]
        currentEpoch = view.getUint32(1, false);
        resetDecoder();
        return;
      }
      if (opcode === 1 && ev.data.byteLength >= 14) {
        // Media: [0x01, flags:u8, epoch:u32 BE, timestamp_ms:u64 BE, payload...]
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
                  : `Connected to Real Backend · State: ${appState?.state ?? 'unknown'}`}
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
        <section className="space-y-4">
          <div className="flex items-center justify-between">
            <div>
              <h1 className="font-display text-2xl font-bold text-white">
                Discovered Holochain Sessions
              </h1>
              <p className="text-sm text-slate-400">
                Live, unexpired sessions discovered via <code className="font-mono">/api/sessions</code> on the real <code className="font-mono">moq_directory</code> DNA.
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
              {sessions.map((s) => (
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
                    <p className="text-xs font-mono text-slate-400 truncate">
                      Publisher: {s.publisher}
                    </p>
                    <p className="text-[11px] font-mono text-slate-500 truncate">
                      Session: {s.session_id}
                    </p>
                  </div>
                  <button
                    type="button"
                    disabled={busy || appState?.state !== 'ready'}
                    onClick={() => void handleJoinSession(s.session_id)}
                    className="w-full inline-flex items-center justify-center gap-2 px-3 py-2 text-xs font-semibold text-white bg-blue-600 hover:bg-blue-500 disabled:opacity-50 rounded-lg transition-colors cursor-pointer"
                  >
                    <Tv className="w-3.5 h-3.5" aria-hidden="true" />
                    <span>Watch Stream</span>
                  </button>
                </div>
              ))}
            </div>
          )}
        </section>
      )}

      {!backendError && appView === 'studio' && (
        <section className="rounded-xl border border-white/10 bg-[#121721] p-6 space-y-5 max-w-2xl">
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
            <canvas
              ref={canvasRef}
              className="w-full h-full object-contain"
            />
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
