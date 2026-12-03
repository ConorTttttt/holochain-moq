import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  Activity,
  AlertTriangle,
  ArrowLeft,
  Ban,
  BookOpen,
  Check,
  Clock,
  Filter,
  Heart,
  HelpCircle,
  KeyRound,
  Lock,
  Maximize2,
  MessageSquare,
  PanelRightClose,
  PanelRightOpen,
  Pause,
  PictureInPicture2,
  Play,
  RectangleHorizontal,
  RefreshCw,
  Send,
  ShieldAlert,
  ShieldCheck,
  Trash2,
  User,
  Users,
  Volume2,
  VolumeX,
  WifiOff,
  Wrench,
} from 'lucide-react';
import {
  INVALID_CAP_SECRET,
  MALLORY_AGENT_KEY,
  VALID_CAP_SECRET,
} from '../engine/controlPlane';
import {
  PipelineSnapshot,
  PublisherConfig,
  VIDEO_RENDITIONS,
} from '../engine/simulation';
import {
  WebCodecsMediaController,
  WebCodecsRuntimeState,
} from '../engine/webcodecs';
import {
  LocalChatFilterPrefs,
  ModerationActionKind,
  SocialPlaneState,
  StreamChannel,
  filterChatMessagesLocally,
  formatUptime,
} from '../engine/socialPlane';
import {
  BackendHealthProbe,
  RuntimeBackendMode,
} from '../services/backendContracts';
import { ChannelAvatar } from './ChannelAvatar';
import { SubscriberVideoCanvas } from './SubscriberVideoCanvas';

export type ViewerPlaybackFaultState =
  | 'nominal'
  | 'expired_session'
  | 'ended_broadcast'
  | 'admission_rejected'
  | 'unsupported_codec'
  | 'unavailable_publisher';

interface WatchChannelViewProps {
  channel: StreamChannel;
  social: SocialPlaneState;
  pipeline: PipelineSnapshot;
  mediaController: WebCodecsMediaController | null;
  mediaState: WebCodecsRuntimeState;
  backendMode: RuntimeBackendMode;
  healthProbe: BackendHealthProbe;
  onBackToBrowse: () => void;
  onOpenChannelProfile: (agentPubKey: string) => void;
  onOpenWorkbench: () => void;
  onToggleFollow: (agentPubKey: string) => void;
  onAttemptUnlock: (
    agentPubKey: string,
    secret: string
  ) => { authorized: boolean; responseCode: string; detail: string };
  onSendChat: (channelAgentKey: string, text: string) => { delivered: boolean; dropReason?: string };
  onSimulatePeerSignal: (
    channelAgentKey: string,
    senderAgentKey: string,
    senderHandle: string,
    text: string
  ) => void;
  onModerationAction: (params: {
    channelAgentKey: string;
    action: ModerationActionKind;
    targetAgentKey?: string;
    targetHandle?: string;
    messageId?: string;
    reason?: string;
  }) => void;
  onUpdateLocalChatFilters: (patch: Partial<LocalChatFilterPrefs>) => void;
  onTogglePauseStream: () => void;
  onUpdatePipelineConfig: (patch: Partial<PublisherConfig>) => void;
}

type QualitySelection = 'auto' | 'video-720p' | 'video-360p' | 'video-180p';

export const WatchChannelView: React.FC<WatchChannelViewProps> = ({
  channel,
  social,
  pipeline,
  mediaController,
  mediaState,
  backendMode,
  healthProbe,
  onBackToBrowse,
  onOpenChannelProfile,
  onOpenWorkbench,
  onToggleFollow,
  onAttemptUnlock,
  onSendChat,
  onSimulatePeerSignal,
  onModerationAction,
  onUpdateLocalChatFilters,
  onTogglePauseStream,
  onUpdatePipelineConfig,
}) => {
  const playerWrapperRef = useRef<HTMLDivElement | null>(null);
  const [muted, setMuted] = useState(true);
  const [volume, setVolume] = useState(78);
  const [theatreMode, setTheatreMode] = useState(false);
  const [chatOpen, setChatOpen] = useState(true);
  const [showTlsDetails, setShowTlsDetails] = useState(false);
  const [showAvDiagnostics, setShowAvDiagnostics] = useState(false);
  const [showShortcuts, setShowShortcuts] = useState(false);
  const [showLocalFilterPanel, setShowLocalFilterPanel] = useState(false);
  const [showRulesPanel, setShowRulesPanel] = useState(false);
  const [keywordDraft, setKeywordDraft] = useState(
    social.chatFilterPrefs.blockedKeywords.join(', ')
  );
  const [chatInput, setChatInput] = useState('');
  const [chatNotice, setChatNotice] = useState<string | null>(null);
  const [secretInput, setSecretInput] = useState('');
  const [unlockFeedback, setUnlockFeedback] = useState<{
    authorized: boolean;
    responseCode: string;
    detail: string;
  } | null>(null);
  const [uptimeTick, setUptimeTick] = useState(0);
  const [thumbFailed, setThumbFailed] = useState(false);
  const [pipNotice, setPipNotice] = useState<string | null>(null);
  const [simFaultState, setSimFaultState] =
    useState<ViewerPlaybackFaultState>('nominal');

  useEffect(() => {
    const id = window.setInterval(() => setUptimeTick((n) => n + 1), 1000);
    return () => window.clearInterval(id);
  }, []);

  const isFollowing = social.followedChannelKeys.includes(channel.agentPubKey);
  const isUnlocked =
    channel.accessPolicy === 'Public' ||
    channel.isLocalBroadcaster ||
    social.unlockedChannelKeys.includes(channel.agentPubKey);

  // Determine effective viewer playback state from real backend/channel/WebCodecs state + simulation test preview
  const effectiveFaultState: ViewerPlaybackFaultState = useMemo(() => {
    if (backendMode === 'real_backend' && !healthProbe.moqGatewayReachable) {
      return 'unavailable_publisher';
    }
    if (simFaultState !== 'nominal') {
      return simFaultState;
    }
    if (channel.status === 'Expired') return 'expired_session';
    if (
      channel.status === 'Ended' ||
      (channel.isLocalBroadcaster &&
        (pipeline.status === 'Finished' || pipeline.status === 'Aborted'))
    ) {
      return 'ended_broadcast';
    }
    if (!mediaState.supported && channel.isLocalBroadcaster) {
      return 'unsupported_codec';
    }
    return 'nominal';
  }, [
    backendMode,
    healthProbe.moqGatewayReachable,
    simFaultState,
    channel.status,
    channel.isLocalBroadcaster,
    pipeline.status,
    mediaState.supported,
  ]);

  const isStreamPlayable = isUnlocked && effectiveFaultState === 'nominal';

  // Picture-in-Picture requires a real <video> element and browser PiP support.
  // Because our player renders live WebCodecs frames onto a <canvas>, PiP is cleanly marked unsupported unless a real video track PiP surface exists.
  const pipSupported = false;

  const handleFullscreen = useCallback(() => {
    const el = playerWrapperRef.current;
    if (!el) return;
    if (document.fullscreenElement) {
      void document.exitFullscreen().catch(() => {});
    } else if (typeof el.requestFullscreen === 'function') {
      void el.requestFullscreen().catch(() => {});
    }
  }, []);

  const handlePictureInPicture = useCallback(() => {
    if (!pipSupported) {
      setPipNotice(
        'Picture-in-Picture is unavailable for direct WebCodecs canvas rendering in this browser.'
      );
      window.setTimeout(() => setPipNotice(null), 3200);
    }
  }, [pipSupported]);

  // Accessible Keyboard Shortcuts (ignores input/textarea/select focus)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === 'INPUT' ||
          target.tagName === 'TEXTAREA' ||
          target.tagName === 'SELECT' ||
          target.isContentEditable)
      ) {
        return;
      }
      if (e.metaKey || e.ctrlKey || e.altKey) return;

      const key = e.key.toLowerCase();
      if (key === 'm') {
        e.preventDefault();
        setMuted((m) => !m);
      } else if (key === 't') {
        e.preventDefault();
        setTheatreMode((t) => !t);
      } else if (key === 'f') {
        e.preventDefault();
        handleFullscreen();
      } else if (key === 'p') {
        e.preventDefault();
        handlePictureInPicture();
      } else if (key === 'k' || (e.code === 'Space' && isStreamPlayable)) {
        e.preventDefault();
        if (isStreamPlayable) onTogglePauseStream();
      } else if (e.key === '?') {
        e.preventDefault();
        setShowShortcuts((s) => !s);
      } else if (key === 'escape') {
        setShowShortcuts(false);
        setShowTlsDetails(false);
      }
    };

    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [handleFullscreen, handlePictureInPicture, isStreamPlayable, onTogglePauseStream]);

  const localProfile =
    social.channels.find((c) => c.isLocalBroadcaster)?.profile ?? channel.profile;

  const moderators = social.moderatorsByChannel[channel.agentPubKey] ?? [];
  const bans = social.bansByChannel[channel.agentPubKey] ?? [];
  const rawMessages = social.chatByChannel[channel.agentPubKey] ?? [];
  const { visible: visibleMessages, hiddenLocallyCount } = useMemo(
    () => filterChatMessagesLocally(rawMessages, social.chatFilterPrefs),
    [rawMessages, social.chatFilterPrefs]
  );
  const droppedHere = social.droppedSignals.filter(
    (d) => d.channelAgentKey === channel.agentPubKey
  );
  const slowModeSeconds =
    social.slowModeSecondsByChannel[channel.agentPubKey] ?? 0;

  const canModerate =
    channel.isLocalBroadcaster ||
    moderators.some((m) => m.agentPubKey === social.localAgentKey);

  const primarySub = pipeline.subscribers[0];
  const avDriftMs = primarySub?.avSyncDriftMs ?? 1;
  const audioOnlyFallback = primarySub?.audioOnlyFallback ?? false;
  const isReconnecting = primarySub?.terminationStatus === 'Reconnecting';
  const liveLatencyMs =
    pipeline.config.topology === 'moq_relay'
      ? pipeline.relay.estimatedRttMs + (primarySub?.audioJitterBufferMs ?? 20)
      : 14 + (primarySub?.audioJitterBufferMs ?? 20);

  const activeQuality: QualitySelection = pipeline.config.abrEnabled
    ? 'auto'
    : pipeline.activeRendition;

  const handleQualityChange = (val: QualitySelection) => {
    if (val === 'auto') {
      onUpdatePipelineConfig({ abrEnabled: true, bandwidthKbps: 2000 });
    } else if (val === 'video-720p') {
      onUpdatePipelineConfig({ abrEnabled: false, bandwidthKbps: 2000 });
    } else if (val === 'video-360p') {
      onUpdatePipelineConfig({ abrEnabled: false, bandwidthKbps: 750 });
    } else {
      onUpdatePipelineConfig({ abrEnabled: false, bandwidthKbps: 280 });
    }
  };

  const handleUnlockSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    const res = onAttemptUnlock(channel.agentPubKey, secretInput);
    setUnlockFeedback(res);
  };

  const handleChatSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    if (!chatInput.trim()) return;
    const res = onSendChat(channel.agentPubKey, chatInput);
    if (!res.delivered && res.dropReason) {
      setChatNotice(res.dropReason);
    } else {
      setChatNotice(null);
      setChatInput('');
    }
  };

  const handleApplyLocalKeywords = (e: React.FormEvent) => {
    e.preventDefault();
    const keywords = keywordDraft
      .split(',')
      .map((k) => k.trim())
      .filter(Boolean);
    onUpdateLocalChatFilters({ blockedKeywords: keywords });
  };

  const uptimeMs = isStreamPlayable
    ? Math.max(0, social.nowMs - channel.startedAtMs + uptimeTick * 1000)
    : 0;

  const renditionLabel = VIDEO_RENDITIONS[pipeline.activeRendition].label;
  const malloryBanned = bans.some((b) => b.targetAgentKey === MALLORY_AGENT_KEY);
  const channelRules = channel.profile.channelRules ?? [];

  return (
    <div className="space-y-4">
      {/* Compact Watch Sub-bar */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3 min-w-0">
          <button
            type="button"
            onClick={onBackToBrowse}
            className="inline-flex items-center gap-1.5 text-xs font-medium text-slate-300 hover:text-white transition-colors whitespace-nowrap cursor-pointer"
          >
            <ArrowLeft className="w-3.5 h-3.5" aria-hidden="true" />
            <span>Back to Home</span>
          </button>
          <span aria-hidden="true" className="text-slate-600">
            /
          </span>
          <span className="font-mono text-xs text-slate-400 truncate">
            /channel/{channel.agentPubKey.slice(0, 18)}…
          </span>
        </div>

        <div className="flex flex-wrap items-center gap-2 shrink-0">
          <button
            type="button"
            onClick={() => onOpenChannelProfile(channel.agentPubKey)}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium text-slate-200 bg-[#121721] hover:bg-white/[0.08] border border-white/10 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
          >
            <User className="w-3.5 h-3.5 text-slate-400" aria-hidden="true" />
            <span>Channel Profile</span>
          </button>
          <button
            type="button"
            onClick={onOpenWorkbench}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium text-slate-200 bg-[#121721] hover:bg-white/[0.08] border border-white/10 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
          >
            <Wrench className="w-3.5 h-3.5 text-blue-400" aria-hidden="true" />
            <span>Workbench</span>
          </button>
          <button
            type="button"
            onClick={() => setChatOpen((prev) => !prev)}
            aria-expanded={chatOpen}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium text-slate-200 bg-[#121721] hover:bg-white/[0.08] border border-white/10 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
          >
            {chatOpen ? (
              <PanelRightClose className="w-3.5 h-3.5" aria-hidden="true" />
            ) : (
              <PanelRightOpen className="w-3.5 h-3.5" aria-hidden="true" />
            )}
            <span>{chatOpen ? 'Hide Chat' : 'Show Chat'}</span>
          </button>
        </div>
      </div>

      {/* Simulation Mode Test Selector for Viewer Edge States */}
      {backendMode === 'simulation' && (
        <div className="flex flex-wrap items-center justify-between gap-2 px-3.5 py-2 bg-[#121721] border border-white/10 rounded-lg text-xs">
          <span className="text-slate-400">
            Viewer Edge-State Inspector{' '}
            <span className="font-mono text-[11px] text-slate-500">
              (Simulation)
            </span>
          </span>
          <div
            role="group"
            aria-label="Test viewer playback edge states"
            className="flex flex-wrap items-center gap-1"
          >
            {(
              [
                { id: 'nominal', label: 'Live Nominal' },
                { id: 'expired_session', label: 'Expired Session' },
                { id: 'ended_broadcast', label: 'Ended Broadcast' },
                { id: 'admission_rejected', label: 'Admission Rejected' },
                { id: 'unsupported_codec', label: 'Unsupported Codec' },
                { id: 'unavailable_publisher', label: 'Publisher Unavailable' },
              ] as const
            ).map((opt) => (
              <button
                key={opt.id}
                type="button"
                onClick={() => setSimFaultState(opt.id)}
                aria-pressed={simFaultState === opt.id}
                data-testid={`viewer-state-${opt.id}`}
                className={`px-2 py-1 rounded text-[11px] font-medium transition-colors cursor-pointer ${
                  simFaultState === opt.id
                    ? 'bg-blue-600 text-white'
                    : 'text-slate-400 hover:text-white hover:bg-white/[0.06]'
                }`}
              >
                {opt.label}
              </button>
            ))}
          </div>
        </div>
      )}

      {/* Main Watch Layout */}
      <div
        className={`grid gap-5 items-start ${
          theatreMode || !chatOpen
            ? 'grid-cols-1'
            : 'grid-cols-1 xl:grid-cols-12'
        }`}
      >
        {/* LEFT / PRIMARY PLAYER STAGE */}
        <div
          className={
            theatreMode || !chatOpen ? 'space-y-4' : 'xl:col-span-8 space-y-4'
          }
        >
          {/* Embedded Live Video + Opus Audio Player */}
          <section
            ref={playerWrapperRef}
            aria-label="Live MoQ video and Opus audio player"
            className="bg-[#080A0F] border border-white/10 rounded-xl overflow-hidden"
          >
            <div className="relative aspect-video w-full bg-[#06080C] overflow-hidden">
              {!isUnlocked ? (
                /* Invite-Only Holochain CapGrant Gate */
                <div
                  data-testid="capgrant-watch-gate"
                  className="absolute inset-0 flex items-center justify-center p-6 bg-gradient-to-b from-[#0E131D] to-[#080B10]"
                >
                  <div className="w-full max-w-md bg-[#121721] border border-white/15 rounded-xl p-6 space-y-4">
                    <div className="flex items-start gap-3">
                      <div className="p-2 rounded-lg bg-amber-500/15 text-amber-300 shrink-0">
                        <Lock className="w-5 h-5" aria-hidden="true" />
                      </div>
                      <div className="space-y-1">
                        <h2 className="font-display text-base font-semibold text-white">
                          Invite-Only Broadcast ({channel.capGrantType} CapGrant)
                        </h2>
                        <p className="text-xs text-slate-400 leading-relaxed">
                          {channel.profile.displayName} gated this broadcast. Present an authorized invite token for server-enforced watch admission.
                        </p>
                      </div>
                    </div>

                    <form onSubmit={handleUnlockSubmit} className="space-y-3">
                      <div>
                        <label
                          htmlFor="watch-cap-secret"
                          className="block text-xs font-medium text-slate-300 mb-1.5"
                        >
                          Invite Token (CapSecret)
                        </label>
                        <input
                          id="watch-cap-secret"
                          type="password"
                          value={secretInput}
                          onChange={(e) => setSecretInput(e.target.value)}
                          placeholder="Enter invite token..."
                          className="w-full px-3 py-2 text-xs font-mono bg-[#0B0E14] border border-white/15 rounded-lg text-white placeholder:text-slate-500 focus:outline-none focus:ring-2 focus:ring-blue-500"
                        />
                      </div>

                      <div className="flex flex-wrap items-center gap-2">
                        <button
                          type="submit"
                          className="inline-flex items-center gap-1.5 px-4 py-2 text-xs font-medium text-white bg-blue-600 hover:bg-blue-500 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
                        >
                          <KeyRound className="w-3.5 h-3.5" aria-hidden="true" />
                          <span>Request Admission</span>
                        </button>
                        {backendMode === 'simulation' && (
                          <>
                            <button
                              type="button"
                              onClick={() => {
                                setSecretInput(INVALID_CAP_SECRET);
                                setUnlockFeedback(
                                  onAttemptUnlock(channel.agentPubKey, INVALID_CAP_SECRET)
                                );
                              }}
                              className="px-3 py-2 text-xs font-medium text-red-300 bg-red-500/10 hover:bg-red-500/20 border border-red-500/25 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
                            >
                              Test Rejected Token
                            </button>
                            <button
                              type="button"
                              onClick={() => {
                                setSecretInput(channel.capSecret || VALID_CAP_SECRET);
                                setUnlockFeedback(
                                  onAttemptUnlock(
                                    channel.agentPubKey,
                                    channel.capSecret || VALID_CAP_SECRET
                                  )
                                );
                              }}
                              className="px-3 py-2 text-xs font-medium text-emerald-300 bg-emerald-500/10 hover:bg-emerald-500/20 border border-emerald-500/25 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
                            >
                              Use Simulated Invite
                            </button>
                          </>
                        )}
                      </div>
                    </form>

                    {unlockFeedback && !unlockFeedback.authorized && (
                      <div
                        role="alert"
                        className="p-3 rounded-lg bg-red-500/10 border border-red-500/30 text-xs text-red-200 space-y-1"
                      >
                        <div className="font-mono font-semibold text-red-300">
                          {unlockFeedback.responseCode}
                        </div>
                        <p className="text-red-200/90 leading-relaxed">
                          {unlockFeedback.detail}
                        </p>
                      </div>
                    )}
                  </div>
                </div>
              ) : effectiveFaultState !== 'nominal' ? (
                /* Explicit Edge / Failure UI States */
                <div
                  data-testid={`watch-fault-${effectiveFaultState}`}
                  role="alert"
                  className="absolute inset-0 flex flex-col items-center justify-center p-6 text-center bg-[#0B0E14]"
                >
                  {effectiveFaultState === 'expired_session' && (
                    <>
                      <Clock className="w-9 h-9 text-amber-400" aria-hidden="true" />
                      <h2 className="font-display text-lg font-semibold text-white mt-3">
                        Watch Session Expired
                      </h2>
                      <p className="text-xs text-slate-400 max-w-md mt-1.5 leading-relaxed">
                        The scoped watch admission grant or stream heartbeat TTL expired. Request a fresh watch session from the directory control plane to resume.
                      </p>
                    </>
                  )}
                  {effectiveFaultState === 'ended_broadcast' && (
                    <>
                      <ChannelAvatar profile={channel.profile} size="lg" />
                      <h2 className="font-display text-lg font-semibold text-white mt-3">
                        Broadcast Has Ended
                      </h2>
                      <p className="text-xs text-slate-400 max-w-md mt-1.5 leading-relaxed">
                        {channel.profile.displayName} transitioned <code className="font-mono text-slate-300">StreamSession</code> to Ended and closed the MoQ live track with <code className="font-mono text-slate-300">PUBLISH_DONE(TrackEnded)</code>.
                      </p>
                    </>
                  )}
                  {effectiveFaultState === 'admission_rejected' && (
                    <>
                      <ShieldAlert className="w-9 h-9 text-red-400" aria-hidden="true" />
                      <h2 className="font-display text-lg font-semibold text-white mt-3">
                        Stream Admission Rejected
                      </h2>
                      <p className="text-xs text-slate-400 max-w-md mt-1.5 leading-relaxed">
                        The control plane rejected watch admission (revoked CapGrant, invalid invite token, or active channel ban). Media endpoints are withheld.
                      </p>
                    </>
                  )}
                  {effectiveFaultState === 'unsupported_codec' && (
                    <>
                      <AlertTriangle className="w-9 h-9 text-amber-400" aria-hidden="true" />
                      <h2 className="font-display text-lg font-semibold text-white mt-3">
                        Unsupported Video Codec
                      </h2>
                      <p className="text-xs text-slate-400 max-w-md mt-1.5 leading-relaxed">
                        This browser does not expose a compatible WebCodecs decoder for AV1/VP9/VP8. Audio-only fallback or a Chromium-based browser with WebCodecs is required.
                      </p>
                    </>
                  )}
                  {effectiveFaultState === 'unavailable_publisher' && (
                    <>
                      <WifiOff className="w-9 h-9 text-red-400" aria-hidden="true" />
                      <h2 className="font-display text-lg font-semibold text-white mt-3">
                        Publisher Unavailable
                      </h2>
                      <p className="text-xs text-slate-400 max-w-md mt-1.5 leading-relaxed">
                        {backendMode === 'real_backend'
                          ? healthProbe.detail
                          : 'Could not establish QUIC/MoQ transport to the publisher or relay hop. Check network reachability or retry.'}
                      </p>
                    </>
                  )}

                  <div className="flex flex-wrap items-center justify-center gap-2.5 mt-5">
                    {simFaultState !== 'nominal' && (
                      <button
                        type="button"
                        onClick={() => setSimFaultState('nominal')}
                        className="inline-flex items-center gap-1.5 px-4 py-2 text-xs font-medium text-white bg-blue-600 hover:bg-blue-500 rounded-lg transition-colors cursor-pointer"
                      >
                        <RefreshCw className="w-3.5 h-3.5" aria-hidden="true" />
                        <span>Reconnect / Return to Live</span>
                      </button>
                    )}
                    <button
                      type="button"
                      onClick={onBackToBrowse}
                      className="px-4 py-2 text-xs font-medium text-slate-200 bg-white/[0.06] hover:bg-white/[0.12] border border-white/10 rounded-lg transition-colors cursor-pointer"
                    >
                      Browse Other Channels
                    </button>
                  </div>
                </div>
              ) : (
                /* Live WebCodecs Video + Opus Player Surface */
                <>
                  {channel.isLocalBroadcaster &&
                  mediaState.supported &&
                  mediaState.sourceMode !== 'synthetic' ? (
                    <SubscriberVideoCanvas
                      controller={mediaController}
                      subscriberId={primarySub?.id ?? 'sub-a'}
                      fallbackFrameIndex={
                        primarySub?.lastDecodedObject?.captureSeq ?? 0
                      }
                      frozen={
                        primarySub !== undefined &&
                        primarySub.decoderState !== 'Normal'
                      }
                      reconnecting={isReconnecting}
                      ended={pipeline.status === 'Finished'}
                      errored={pipeline.status === 'Aborted'}
                      label={`${channel.profile.displayName} live WebCodecs video stream`}
                      className="w-full h-full border-0 rounded-none"
                      testId="watch-main-decoder-canvas"
                    />
                  ) : !thumbFailed ? (
                    <img
                      src={channel.thumbnailUrl}
                      alt={`${channel.profile.displayName} live video stream`}
                      referrerPolicy="no-referrer"
                      onError={() => setThumbFailed(true)}
                      className={`w-full h-full object-cover transition-all duration-300 ${
                        audioOnlyFallback
                          ? 'opacity-25 blur-sm'
                          : pipeline.activeRendition === 'video-180p'
                          ? 'opacity-85 contrast-95'
                          : 'opacity-95'
                      }`}
                    />
                  ) : (
                    <div className="w-full h-full bg-slate-900" />
                  )}

                  <div
                    aria-hidden="true"
                    className="absolute inset-0 bg-gradient-to-t from-black/85 via-transparent to-black/55"
                  />

                  {/* Top-left Status Telemetry + Top-right Live Decoder Monitor */}
                  <div className="absolute top-3.5 left-3.5 right-3.5 flex items-start justify-between gap-3">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="inline-flex items-center px-2 py-0.5 rounded bg-red-600 text-white font-mono text-[11px] font-semibold">
                        {isReconnecting ? 'RECONNECTING' : 'LIVE'}
                      </span>
                      <button
                        type="button"
                        onClick={() => setShowAvDiagnostics((v) => !v)}
                        data-testid="watch-latency-pill"
                        className="inline-flex items-center gap-1.5 px-2.5 py-0.5 rounded bg-black/75 hover:bg-black/90 border border-white/15 font-mono text-[11px] text-slate-200 tabular-nums cursor-pointer"
                      >
                        <Activity className="w-3 h-3 text-blue-400" aria-hidden="true" />
                        <span>{liveLatencyMs} ms</span>
                        <span aria-hidden="true" className="text-slate-500">
                          ·
                        </span>
                        <span
                          className={
                            Math.abs(avDriftMs) <= 15
                              ? 'text-emerald-400'
                              : 'text-amber-300'
                          }
                        >
                          A/V {avDriftMs >= 0 ? `+${avDriftMs}` : avDriftMs} ms
                        </span>
                      </button>

                      <button
                        type="button"
                        onClick={() => setShowTlsDetails((v) => !v)}
                        data-testid="tls-pin-badge"
                        className="inline-flex items-center gap-1.5 px-2.5 py-0.5 rounded bg-emerald-950/85 hover:bg-emerald-900/85 border border-emerald-400/35 font-mono text-[11px] text-emerald-300 transition-colors whitespace-nowrap cursor-pointer"
                      >
                        <ShieldCheck className="w-3.5 h-3.5" aria-hidden="true" />
                        <span>TLS Pin Verified</span>
                      </button>
                    </div>

                    {/* Live Decoded WebCodecs Temporal Unit Monitor */}
                    <div className="hidden sm:flex items-center gap-2.5 bg-black/75 border border-white/15 rounded-lg p-1.5 pr-2.5 backdrop-blur-xs">
                      <SubscriberVideoCanvas
                        controller={mediaController}
                        subscriberId={primarySub?.id ?? 'sub-a'}
                        fallbackFrameIndex={
                          primarySub?.lastDecodedObject?.captureSeq ??
                          Math.max(0, pipeline.encodedFrames - 1)
                        }
                        frozen={
                          primarySub !== undefined &&
                          primarySub.decoderState !== 'Normal'
                        }
                        reconnecting={isReconnecting}
                        ended={pipeline.status === 'Finished'}
                        errored={pipeline.status === 'Aborted'}
                        label="Live decoded WebCodecs stream monitor"
                        width={76}
                        height={44}
                      />
                      <div className="font-mono text-[10px] leading-tight text-slate-300 tabular-nums">
                        <div className="text-white font-semibold">
                          {mediaState.activeCodec ?? pipeline.activeRendition}
                        </div>
                        <div>Chunk #{pipeline.encodedFrames}</div>
                        <div className="text-emerald-400">
                          Opus {pipeline.publishedAudioFrames}f (prio 0)
                        </div>
                      </div>
                    </div>
                  </div>

                  {/* Audio-Only Fallback / Reconnection Overlay */}
                  {(audioOnlyFallback || isReconnecting) && (
                    <div className="absolute inset-0 flex items-center justify-center pointer-events-none">
                      <div className="px-4 py-2.5 rounded-lg bg-black/85 border border-amber-400/40 text-amber-200 text-xs font-mono">
                        {isReconnecting
                          ? `Reconnecting QUIC session (attempt #${primarySub?.reconnectAttempts ?? 1})… awaiting keyframe`
                          : 'Audio-Only Fallback Active (Opus prio 0 uninterrupted · waiting for video keyframe)'}
                      </div>
                    </div>
                  )}

                  {/* TLS SHA-256 Pinning Popover */}
                  {showTlsDetails && (
                    <div className="absolute top-12 left-3.5 z-20 max-w-md bg-[#0E131D]/95 border border-emerald-400/35 rounded-lg p-3 text-xs space-y-1.5 backdrop-blur-sm">
                      <div className="flex items-center justify-between gap-2 text-emerald-300 font-medium">
                        <span>Pinned QUIC/TLS 1.3 Identity (SHA-256)</span>
                        <button
                          type="button"
                          onClick={() => setShowTlsDetails(false)}
                          className="text-slate-400 hover:text-white text-[11px] cursor-pointer"
                        >
                          Close
                        </button>
                      </div>
                      <div className="font-mono text-[11px] text-slate-200 break-all">
                        {channel.certFingerprintSha256}
                      </div>
                      <p className="text-[11px] text-slate-400">
                        Verified against the certificate fingerprint published on Holochain 0.7.
                      </p>
                    </div>
                  )}

                  {/* Keyboard Shortcuts Overlay */}
                  {showShortcuts && (
                    <div
                      data-testid="keyboard-shortcuts-overlay"
                      role="dialog"
                      aria-label="Player keyboard shortcuts"
                      className="absolute inset-0 z-30 flex items-center justify-center bg-black/80 p-4"
                    >
                      <div className="w-full max-w-sm bg-[#121721] border border-white/15 rounded-xl p-5 space-y-3">
                        <div className="flex items-center justify-between">
                          <h3 className="font-display text-sm font-semibold text-white">
                            Player Keyboard Shortcuts
                          </h3>
                          <button
                            type="button"
                            onClick={() => setShowShortcuts(false)}
                            className="text-xs text-slate-400 hover:text-white cursor-pointer"
                          >
                            Esc / Close
                          </button>
                        </div>
                        <dl className="grid grid-cols-2 gap-y-2 text-xs">
                          <dt className="font-mono text-blue-400">Space / K</dt>
                          <dd className="text-slate-200">Play / Pause</dd>
                          <dt className="font-mono text-blue-400">M</dt>
                          <dd className="text-slate-200">Mute / Unmute</dd>
                          <dt className="font-mono text-blue-400">T</dt>
                          <dd className="text-slate-200">Theatre Mode</dd>
                          <dt className="font-mono text-blue-400">F</dt>
                          <dd className="text-slate-200">Fullscreen</dd>
                          <dt className="font-mono text-blue-400">P</dt>
                          <dd className="text-slate-200">Picture-in-Picture</dd>
                          <dt className="font-mono text-blue-400">?</dt>
                          <dd className="text-slate-200">Toggle Shortcuts</dd>
                        </dl>
                      </div>
                    </div>
                  )}

                  {/* Bottom Transport & Rendition Overlay */}
                  <div className="absolute bottom-3 left-3.5 right-3.5 flex items-center justify-between text-[11px] font-mono text-slate-300 pointer-events-none">
                    <span>
                      {pipeline.config.topology === 'moq_relay'
                        ? 'MoQ Relay Hop (0 B inspected)'
                        : pipeline.config.topology === 'nat_traversal'
                        ? 'NAT Punch Direct QUIC'
                        : 'Direct QUIC (draft-14)'}
                    </span>
                    <span className="tabular-nums">
                      {renditionLabel} · Opus 20 ms ({muted ? 'Muted' : `${volume}%`})
                    </span>
                  </div>
                </>
              )}
            </div>

            {/* Collapsible A/V Sync & Connection Diagnostics Drawer */}
            {showAvDiagnostics && isStreamPlayable && (
              <div className="px-4 py-3 bg-[#0B0E14] border-t border-white/10 grid grid-cols-2 sm:grid-cols-4 gap-3 text-xs font-mono tabular-nums">
                <div>
                  <div className="text-[10px] text-slate-400">Live Latency (Est.)</div>
                  <div className="text-slate-100">{liveLatencyMs} ms</div>
                </div>
                <div>
                  <div className="text-[10px] text-slate-400">A/V Sync Drift (Sim.)</div>
                  <div className="text-emerald-400">
                    {avDriftMs >= 0 ? `+${avDriftMs}` : avDriftMs} ms
                  </div>
                </div>
                <div>
                  <div className="text-[10px] text-slate-400">Audio Jitter Buffer</div>
                  <div className="text-slate-100">
                    {primarySub?.audioJitterBufferMs ?? 20} ms
                  </div>
                </div>
                <div>
                  <div className="text-[10px] text-slate-400">WebCodecs Decoder</div>
                  <div className="text-blue-400">
                    {mediaState.activeCodec ?? 'fallback'}
                  </div>
                </div>
              </div>
            )}

            {pipNotice && (
              <div
                role="status"
                className="px-4 py-2 bg-amber-500/10 border-t border-amber-500/25 text-[11px] text-amber-200"
              >
                {pipNotice}
              </div>
            )}

            {/* Player Control Bar */}
            <div className="px-4 py-2.5 bg-[#0E131D] border-t border-white/10 flex flex-wrap items-center justify-between gap-3">
              <div className="flex items-center gap-3">
                <button
                  type="button"
                  onClick={onTogglePauseStream}
                  disabled={!isStreamPlayable}
                  aria-label={
                    pipeline.status === 'Running' ? 'Pause stream (K)' : 'Play stream (K)'
                  }
                  className="p-1.5 rounded-lg text-slate-200 hover:text-white hover:bg-white/10 disabled:opacity-40 transition-colors cursor-pointer"
                >
                  {pipeline.status === 'Running' ? (
                    <Pause className="w-4 h-4" aria-hidden="true" />
                  ) : (
                    <Play className="w-4 h-4" aria-hidden="true" />
                  )}
                </button>

                {/* Opus Audio Mute + Volume */}
                <div className="flex items-center gap-2">
                  <button
                    type="button"
                    onClick={() => setMuted((m) => !m)}
                    aria-label={muted ? 'Unmute Opus audio (M)' : 'Mute Opus audio (M)'}
                    className="p-1.5 rounded-lg text-slate-200 hover:text-white hover:bg-white/10 transition-colors cursor-pointer"
                  >
                    {muted || volume === 0 ? (
                      <VolumeX className="w-4 h-4 text-slate-400" aria-hidden="true" />
                    ) : (
                      <Volume2 className="w-4 h-4 text-emerald-400" aria-hidden="true" />
                    )}
                  </button>
                  <label htmlFor="watch-audio-volume" className="sr-only">
                    Opus audio volume
                  </label>
                  <input
                    id="watch-audio-volume"
                    type="range"
                    min={0}
                    max={100}
                    value={muted ? 0 : volume}
                    onChange={(e) => {
                      const next = Number(e.target.value);
                      setVolume(next);
                      setMuted(next === 0);
                    }}
                    className="w-20 accent-blue-500 cursor-pointer"
                  />
                </div>
              </div>

              {/* Right Controls: Quality/ABR, PiP, Shortcuts, Theatre, Fullscreen */}
              <div className="flex flex-wrap items-center gap-2">
                <label htmlFor="watch-quality-select" className="sr-only">
                  Video quality and ABR selector
                </label>
                <select
                  id="watch-quality-select"
                  value={activeQuality}
                  onChange={(e) =>
                    handleQualityChange(e.target.value as QualitySelection)
                  }
                  disabled={!isStreamPlayable}
                  className="px-2.5 py-1 text-xs font-mono bg-[#121721] border border-white/15 rounded-md text-slate-200 focus:outline-none focus:ring-2 focus:ring-blue-500 disabled:opacity-40 cursor-pointer"
                >
                  <option value="auto">
                    Auto ABR ({pipeline.activeRendition.replace('video-', '')})
                  </option>
                  <option value="video-720p">720p · 1800 kbps</option>
                  <option value="video-360p">360p · 650 kbps</option>
                  <option value="video-180p">180p · 220 kbps</option>
                </select>

                <button
                  type="button"
                  onClick={handlePictureInPicture}
                  aria-label="Picture-in-Picture (unavailable for canvas player)"
                  title="Picture-in-Picture unavailable for direct WebCodecs canvas"
                  className="p-1.5 rounded-md text-slate-500 bg-[#121721] border border-white/10 hover:text-slate-300 transition-colors cursor-pointer"
                >
                  <PictureInPicture2 className="w-3.5 h-3.5" aria-hidden="true" />
                </button>

                <button
                  type="button"
                  onClick={() => setShowShortcuts((s) => !s)}
                  aria-label="Toggle keyboard shortcuts (?)"
                  title="Keyboard shortcuts (?)"
                  className="p-1.5 rounded-md text-slate-300 hover:text-white bg-[#121721] border border-white/10 hover:bg-white/10 transition-colors cursor-pointer"
                >
                  <HelpCircle className="w-3.5 h-3.5" aria-hidden="true" />
                </button>

                <button
                  type="button"
                  onClick={() => setTheatreMode((t) => !t)}
                  aria-pressed={theatreMode}
                  aria-label="Toggle theatre mode (T)"
                  className={`inline-flex items-center gap-1.5 px-2.5 py-1 text-xs font-medium rounded-md border transition-colors whitespace-nowrap cursor-pointer ${
                    theatreMode
                      ? 'bg-blue-600 text-white border-blue-500'
                      : 'bg-[#121721] text-slate-300 border-white/10 hover:text-white'
                  }`}
                >
                  <RectangleHorizontal className="w-3.5 h-3.5" aria-hidden="true" />
                  <span className="hidden sm:inline">Theatre</span>
                </button>

                <button
                  type="button"
                  onClick={handleFullscreen}
                  aria-label="Toggle fullscreen player (F)"
                  className="p-1.5 rounded-md text-slate-300 hover:text-white bg-[#121721] border border-white/10 hover:bg-white/10 transition-colors cursor-pointer"
                >
                  <Maximize2 className="w-3.5 h-3.5" aria-hidden="true" />
                </button>
              </div>
            </div>
          </section>

          {/* Broadcaster Info & Follow Bar */}
          <section className="bg-[#121721] border border-white/10 rounded-xl p-5 flex flex-col md:flex-row md:items-start justify-between gap-4">
            <div className="flex items-start gap-3.5 min-w-0">
              <button
                type="button"
                onClick={() => onOpenChannelProfile(channel.agentPubKey)}
                aria-label={`Open ${channel.profile.displayName} profile`}
                className="shrink-0 rounded-full focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500 cursor-pointer"
              >
                <ChannelAvatar
                  profile={channel.profile}
                  size="md"
                  liveRing={isStreamPlayable}
                />
              </button>
              <div className="min-w-0 space-y-1.5">
                <h1 className="font-display text-lg sm:text-xl font-bold text-white leading-snug text-balance">
                  {channel.title}
                </h1>
                <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-slate-300">
                  <button
                    type="button"
                    onClick={() => onOpenChannelProfile(channel.agentPubKey)}
                    className="font-semibold text-white hover:text-blue-400 transition-colors cursor-pointer"
                  >
                    {channel.profile.displayName}
                  </button>
                  <span className="text-slate-400">@{channel.profile.handle}</span>
                  <span aria-hidden="true" className="text-slate-600">
                    ·
                  </span>
                  <span className="text-blue-400 font-medium">
                    {channel.category}
                  </span>
                  {channel.tags.map((tag) => (
                    <React.Fragment key={tag}>
                      <span aria-hidden="true" className="text-slate-600">
                        ·
                      </span>
                      <span className="text-slate-400">{tag}</span>
                    </React.Fragment>
                  ))}
                </div>
                <p className="text-xs text-slate-400 leading-relaxed max-w-2xl">
                  {channel.description ?? channel.profile.bio}
                </p>
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-3 shrink-0">
              <div className="flex items-center gap-4 text-xs font-mono tabular-nums text-slate-300 pr-2">
                <span className="inline-flex items-center gap-1.5">
                  <Users className="w-3.5 h-3.5 text-red-400" aria-hidden="true" />
                  <span>{isStreamPlayable ? channel.viewerCount : 0}</span>
                </span>
                <span className="inline-flex items-center gap-1.5">
                  <Clock className="w-3.5 h-3.5 text-slate-400" aria-hidden="true" />
                  <span>{isStreamPlayable ? formatUptime(uptimeMs) : '00:00'}</span>
                </span>
              </div>

              <button
                type="button"
                onClick={() => onToggleFollow(channel.agentPubKey)}
                aria-pressed={isFollowing}
                data-testid="follow-channel-btn"
                className={`inline-flex items-center gap-2 px-4 py-2 text-xs font-medium rounded-lg transition-colors whitespace-nowrap shrink-0 cursor-pointer ${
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
                <span>
                  {isFollowing ? 'Following' : 'Follow'} (
                  <span className="font-mono tabular-nums">
                    {channel.followerCount}
                  </span>
                  )
                </span>
              </button>
            </div>
          </section>
        </div>

        {/* RIGHT / COLLAPSIBLE LIVE CHAT & MODERATION SIDEBAR */}
        {chatOpen && (
          <aside
            aria-label="Live Chat Sidebar"
            className={`${
              theatreMode ? 'w-full' : 'xl:col-span-4'
            } bg-[#121721] border border-white/10 rounded-xl flex flex-col overflow-hidden`}
          >
            {/* Chat Header */}
            <div className="px-4 py-3 border-b border-white/10 flex items-center justify-between gap-2">
              <div className="min-w-0">
                <h2 className="font-display text-sm font-semibold text-white flex items-center gap-2">
                  <MessageSquare className="w-4 h-4 text-blue-400 shrink-0" aria-hidden="true" />
                  <span>Live Chat</span>
                </h2>
                <p className="text-[11px] font-mono text-slate-400 truncate mt-0.5">
                  Realtime Plane (Simulated) · {social.dhtChatWrites} DHT writes
                </p>
              </div>
              <div className="flex items-center gap-1 shrink-0">
                <button
                  type="button"
                  onClick={() => setShowRulesPanel((v) => !v)}
                  aria-label="Toggle channel rules"
                  title="Channel rules"
                  className={`p-1.5 rounded-md transition-colors cursor-pointer ${
                    showRulesPanel
                      ? 'bg-blue-600 text-white'
                      : 'text-slate-400 hover:text-white hover:bg-white/10'
                  }`}
                >
                  <BookOpen className="w-3.5 h-3.5" aria-hidden="true" />
                </button>
                <button
                  type="button"
                  onClick={() => setShowLocalFilterPanel((v) => !v)}
                  aria-label="Local chat display filters"
                  title="Local chat display filters (not moderation)"
                  className={`p-1.5 rounded-md transition-colors cursor-pointer ${
                    showLocalFilterPanel
                      ? 'bg-blue-600 text-white'
                      : 'text-slate-400 hover:text-white hover:bg-white/10'
                  }`}
                >
                  <Filter className="w-3.5 h-3.5" aria-hidden="true" />
                </button>
              </div>
            </div>

            {/* Channel Rules Drawer */}
            {showRulesPanel && (
              <div className="px-4 py-3 bg-[#0E131D] border-b border-white/10 space-y-1.5 text-xs">
                <div className="font-medium text-slate-200">
                  Channel Rules (Durable Social Policy)
                </div>
                {channelRules.length === 0 ? (
                  <p className="text-slate-400 text-[11px]">No channel rules set.</p>
                ) : (
                  <ol className="list-decimal list-inside space-y-1 text-[11px] text-slate-300">
                    {channelRules.map((rule, idx) => (
                      <li key={idx}>{rule}</li>
                    ))}
                  </ol>
                )}
              </div>
            )}

            {/* Browser-Local Viewer Display Filter Drawer (Explicitly NOT authenticated moderation) */}
            {showLocalFilterPanel && (
              <div className="px-4 py-3 bg-[#0E131D] border-b border-white/10 space-y-2.5 text-xs">
                <div className="flex items-center justify-between gap-2">
                  <span className="font-medium text-slate-200">
                    Local Display Filter
                  </span>
                  <span className="font-mono text-[10px] text-amber-300">
                    Browser-local · Not moderation
                  </span>
                </div>
                <label className="flex items-center gap-2 text-[11px] text-slate-300 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={social.chatFilterPrefs.hideDeleted}
                    onChange={(e) =>
                      onUpdateLocalChatFilters({ hideDeleted: e.target.checked })
                    }
                    className="h-3.5 w-3.5 rounded border-slate-600 bg-slate-900 text-blue-600"
                  />
                  <span>Hide removed messages locally</span>
                </label>
                <form
                  onSubmit={handleApplyLocalKeywords}
                  className="flex items-center gap-1.5"
                >
                  <label htmlFor="local-chat-keywords" className="sr-only">
                    Mute keywords locally
                  </label>
                  <input
                    id="local-chat-keywords"
                    type="text"
                    value={keywordDraft}
                    onChange={(e) => setKeywordDraft(e.target.value)}
                    placeholder="Mute keywords locally (comma-separated)"
                    className="flex-1 min-w-0 px-2.5 py-1.5 text-[11px] bg-[#121721] border border-white/15 rounded text-white placeholder:text-slate-500"
                  />
                  <button
                    type="submit"
                    className="px-2.5 py-1.5 text-[11px] font-medium bg-white/10 hover:bg-white/15 text-slate-200 rounded cursor-pointer"
                  >
                    Apply
                  </button>
                </form>
                {hiddenLocallyCount > 0 && (
                  <p className="text-[11px] text-slate-400">
                    {hiddenLocallyCount} message{hiddenLocallyCount === 1 ? '' : 's'} hidden locally in your browser.
                  </p>
                )}
              </div>
            )}

            {/* Slow Mode Active Indicator */}
            {slowModeSeconds > 0 && (
              <div className="px-4 py-2 bg-blue-500/10 border-b border-blue-500/25 text-[11px] font-mono text-blue-300">
                Slow mode active ({slowModeSeconds}s cooldown · temporary live-session setting)
              </div>
            )}

            {/* Moderation Indicator & Simulation Trigger */}
            {canModerate && backendMode === 'simulation' && (
              <div className="px-4 py-2.5 bg-[#0E131D] border-b border-white/10 flex flex-wrap items-center justify-between gap-2 text-[11px]">
                <span className="text-slate-400">
                  Moderation active ({moderators.length} mod, {bans.length} restricted)
                </span>
                <button
                  type="button"
                  onClick={() =>
                    onSimulatePeerSignal(
                      channel.agentPubKey,
                      MALLORY_AGENT_KEY,
                      'mallory_spoofer',
                      malloryBanned
                        ? 'Attempting to bypass channel ban!'
                        : 'Testing simulated peer chat delivery.'
                    )
                  }
                  className="px-2.5 py-1 rounded bg-white/[0.06] hover:bg-white/[0.12] border border-white/10 text-slate-200 font-medium transition-colors whitespace-nowrap cursor-pointer"
                >
                  Simulate Peer Message
                </button>
              </div>
            )}

            {/* Dropped Banned Signals Flag Banner */}
            {droppedHere.length > 0 && (
              <div
                data-testid="dropped-chat-signals"
                className="px-4 py-2.5 bg-red-500/10 border-b border-red-500/25 space-y-1"
              >
                <div className="flex items-center gap-1.5 text-[11px] font-mono font-semibold text-red-300">
                  <ShieldAlert className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
                  <span>
                    {droppedHere.length} banned/timed-out message
                    {droppedHere.length === 1 ? '' : 's'} rejected
                  </span>
                </div>
                <p className="text-[11px] text-red-200/90 leading-snug">
                  {droppedHere[0].detail}
                </p>
              </div>
            )}

            {/* Chat Message Feed */}
            <div className="p-4 space-y-3 max-h-[420px] min-h-[260px] overflow-y-auto flex-1">
              {!isUnlocked ? (
                <p className="text-xs text-slate-400 leading-relaxed">
                  Complete watch admission to view authenticated live chat.
                </p>
              ) : backendMode === 'real_backend' && !healthProbe.moqGatewayReachable ? (
                <p className="text-xs text-slate-400 leading-relaxed">
                  Authenticated live chat requires the realtime backend websocket (proposed contract). No simulated chat messages are shown in Real Backend mode.
                </p>
              ) : visibleMessages.length === 0 ? (
                <p className="text-xs text-slate-400 leading-relaxed">
                  No chat messages visible. Ephemeral chat never writes to the Holochain DHT.
                </p>
              ) : (
                visibleMessages.map((msg) => {
                  const isTargetOwner = msg.senderAgentKey === channel.agentPubKey;
                  return (
                    <div
                      key={msg.id}
                      className="group text-xs leading-relaxed space-y-1"
                    >
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex items-center gap-1.5 min-w-0">
                          <span
                            className={`font-semibold truncate ${
                              msg.senderRole === 'Broadcaster'
                                ? 'text-blue-400'
                                : msg.senderRole === 'Moderator'
                                ? 'text-emerald-400'
                                : 'text-slate-200'
                            }`}
                          >
                            @{msg.senderHandle}
                          </span>
                          {msg.senderRole !== 'Viewer' && (
                            <span className="font-mono text-[10px] text-slate-400">
                              [{msg.senderRole === 'Broadcaster' ? 'Host' : 'Mod'}]
                            </span>
                          )}
                        </div>

                        {canModerate && !msg.deleted && (
                          <div className="flex items-center gap-1 shrink-0">
                            <button
                              type="button"
                              onClick={() =>
                                onModerationAction({
                                  channelAgentKey: channel.agentPubKey,
                                  action: 'delete_message',
                                  messageId: msg.id,
                                })
                              }
                              aria-label={`Delete message from ${msg.senderHandle}`}
                              title="Delete message (Live Session)"
                              className="p-1 rounded text-slate-400 hover:text-white hover:bg-white/10 transition-colors cursor-pointer"
                            >
                              <Trash2 className="w-3 h-3" aria-hidden="true" />
                            </button>
                            {!isTargetOwner && (
                              <>
                                <button
                                  type="button"
                                  onClick={() =>
                                    onModerationAction({
                                      channelAgentKey: channel.agentPubKey,
                                      action: 'timeout_user',
                                      targetAgentKey: msg.senderAgentKey,
                                      targetHandle: msg.senderHandle,
                                      reason: '5-minute live-session timeout',
                                    })
                                  }
                                  aria-label={`Timeout ${msg.senderHandle}`}
                                  title="Timeout 5m (Live Session)"
                                  className="p-1 rounded text-amber-400/80 hover:text-amber-300 hover:bg-amber-500/15 transition-colors cursor-pointer"
                                >
                                  <Clock className="w-3 h-3" aria-hidden="true" />
                                </button>
                                <button
                                  type="button"
                                  onClick={() =>
                                    onModerationAction({
                                      channelAgentKey: channel.agentPubKey,
                                      action: 'ban_user',
                                      targetAgentKey: msg.senderAgentKey,
                                      targetHandle: msg.senderHandle,
                                      reason: 'Durable channel ban',
                                    })
                                  }
                                  aria-label={`Ban ${msg.senderHandle}`}
                                  title="Durable channel ban (Social DNA)"
                                  className="p-1 rounded text-red-400/80 hover:text-red-300 hover:bg-red-500/15 transition-colors cursor-pointer"
                                >
                                  <Ban className="w-3 h-3" aria-hidden="true" />
                                </button>
                              </>
                            )}
                          </div>
                        )}
                      </div>

                      {msg.deleted ? (
                        <p className="italic text-slate-500">
                          [message removed by @{msg.deletedByHandle ?? 'moderator'}]
                        </p>
                      ) : (
                        <p className="text-slate-300 break-words">{msg.text}</p>
                      )}
                    </div>
                  );
                })
              )}
            </div>

            {chatNotice && (
              <div
                role="status"
                className="px-3.5 py-2 bg-amber-500/10 border-t border-amber-500/25 text-[11px] text-amber-200"
              >
                {chatNotice}
              </div>
            )}

            {/* Chat Input Form */}
            <form
              onSubmit={handleChatSubmit}
              className="p-3 border-t border-white/10 bg-[#0E131D] space-y-2"
            >
              <div className="flex items-center gap-2">
                <label htmlFor="p2p-chat-input" className="sr-only">
                  Send live chat message as {localProfile.handle}
                </label>
                <input
                  id="p2p-chat-input"
                  type="text"
                  value={chatInput}
                  onChange={(e) => setChatInput(e.target.value)}
                  disabled={
                    !isUnlocked ||
                    (backendMode === 'real_backend' && !healthProbe.moqGatewayReachable)
                  }
                  placeholder={
                    isUnlocked
                      ? `Send live chat as @${localProfile.handle}...`
                      : 'Complete admission to chat...'
                  }
                  className="flex-1 min-w-0 px-3 py-2 text-xs bg-[#121721] border border-white/15 rounded-lg text-white placeholder:text-slate-500 focus:outline-none focus:ring-2 focus:ring-blue-500 disabled:opacity-40"
                />
                <button
                  type="submit"
                  disabled={
                    !isUnlocked ||
                    !chatInput.trim() ||
                    (backendMode === 'real_backend' && !healthProbe.moqGatewayReachable)
                  }
                  aria-label="Send live chat message"
                  className="inline-flex items-center justify-center p-2 rounded-lg bg-blue-600 hover:bg-blue-500 disabled:opacity-40 text-white transition-colors shrink-0 cursor-pointer"
                >
                  <Send className="w-4 h-4" aria-hidden="true" />
                </button>
              </div>
              <p className="text-[10px] text-slate-500">
                Production chat authentication &amp; enforcement are handled by the backend realtime plane — never by client-side display filters.
              </p>
            </form>
          </aside>
        )}
      </div>
    </div>
  );
};
