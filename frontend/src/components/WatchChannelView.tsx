import React, { useEffect, useRef, useState } from 'react';
import {
  ArrowLeft,
  Ban,
  Check,
  Clock,
  Heart,
  KeyRound,
  Lock,
  Maximize2,
  MessageSquare,
  PanelRightClose,
  PanelRightOpen,
  Pause,
  Play,
  RectangleHorizontal,
  Send,
  ShieldAlert,
  ShieldCheck,
  Trash2,
  Users,
  Volume2,
  VolumeX,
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
  ModerationActionKind,
  SocialPlaneState,
  StreamChannel,
  formatUptime,
} from '../engine/socialPlane';
import { ChannelAvatar } from './ChannelAvatar';
import { SubscriberVideoCanvas } from './SubscriberVideoCanvas';

interface WatchChannelViewProps {
  channel: StreamChannel;
  social: SocialPlaneState;
  pipeline: PipelineSnapshot;
  mediaController: WebCodecsMediaController | null;
  mediaState: WebCodecsRuntimeState;
  onBackToBrowse: () => void;
  onOpenWorkbench: () => void;
  onToggleFollow: (agentPubKey: string) => void;
  onAttemptUnlock: (
    agentPubKey: string,
    secret: string
  ) => { authorized: boolean; responseCode: string; detail: string };
  onSendChat: (channelAgentKey: string, text: string) => void;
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
  onBackToBrowse,
  onOpenWorkbench,
  onToggleFollow,
  onAttemptUnlock,
  onSendChat,
  onSimulatePeerSignal,
  onModerationAction,
  onTogglePauseStream,
  onUpdatePipelineConfig,
}) => {
  const playerWrapperRef = useRef<HTMLDivElement | null>(null);
  const [muted, setMuted] = useState(true);
  const [volume, setVolume] = useState(78);
  const [theatreMode, setTheatreMode] = useState(false);
  const [chatOpen, setChatOpen] = useState(true);
  const [showTlsDetails, setShowTlsDetails] = useState(false);
  const [chatInput, setChatInput] = useState('');
  const [secretInput, setSecretInput] = useState('');
  const [unlockFeedback, setUnlockFeedback] = useState<{
    authorized: boolean;
    responseCode: string;
    detail: string;
  } | null>(null);
  const [uptimeTick, setUptimeTick] = useState(0);
  const [thumbFailed, setThumbFailed] = useState(false);

  useEffect(() => {
    const id = window.setInterval(() => setUptimeTick((n) => n + 1), 1000);
    return () => window.clearInterval(id);
  }, []);

  const isFollowing = social.followedChannelKeys.includes(channel.agentPubKey);
  const isUnlocked =
    channel.accessPolicy === 'Public' ||
    channel.isLocalBroadcaster ||
    social.unlockedChannelKeys.includes(channel.agentPubKey);

  const isStreamLive =
    channel.status === 'Active' &&
    (!channel.isLocalBroadcaster ||
      (pipeline.status !== 'Finished' && pipeline.status !== 'Aborted'));

  const localProfile =
    social.channels.find((c) => c.isLocalBroadcaster)?.profile ?? channel.profile;

  const moderators = social.moderatorsByChannel[channel.agentPubKey] ?? [];
  const bans = social.bansByChannel[channel.agentPubKey] ?? [];
  const messages = social.chatByChannel[channel.agentPubKey] ?? [];
  const droppedHere = social.droppedSignals.filter(
    (d) => d.channelAgentKey === channel.agentPubKey
  );

  const canModerate =
    channel.isLocalBroadcaster ||
    moderators.some((m) => m.agentPubKey === social.localAgentKey);

  const primarySub = pipeline.subscribers[0];
  const avDriftMs = primarySub?.avSyncDriftMs ?? 1;
  const audioOnlyFallback = primarySub?.audioOnlyFallback ?? false;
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

  const handleFullscreen = () => {
    const el = playerWrapperRef.current;
    if (!el) return;
    if (document.fullscreenElement) {
      void document.exitFullscreen().catch(() => {});
    } else if (typeof el.requestFullscreen === 'function') {
      void el.requestFullscreen().catch(() => {});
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
    onSendChat(channel.agentPubKey, chatInput);
    setChatInput('');
  };

  const uptimeMs = isStreamLive
    ? Math.max(0, social.nowMs - channel.startedAtMs + uptimeTick * 1000)
    : 0;

  const renditionLabel = VIDEO_RENDITIONS[pipeline.activeRendition].label;
  const malloryBanned = bans.some((b) => b.targetAgentKey === MALLORY_AGENT_KEY);

  return (
    <div className="space-y-4">
      {/* Compact Watch Sub-bar: Route Path + Back + Workbench Jump */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3 min-w-0">
          <button
            type="button"
            onClick={onBackToBrowse}
            className="inline-flex items-center gap-1.5 text-xs font-medium text-slate-300 hover:text-white transition-colors whitespace-nowrap cursor-pointer"
          >
            <ArrowLeft className="w-3.5 h-3.5" aria-hidden="true" />
            <span>Back to Browse</span>
          </button>
          <span aria-hidden="true" className="text-slate-600">
            /
          </span>
          <span className="font-mono text-xs text-slate-400 truncate">
            /channel/{channel.agentPubKey.slice(0, 18)}…
          </span>
        </div>

        <div className="flex items-center gap-2 shrink-0">
          <button
            type="button"
            onClick={onOpenWorkbench}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium text-slate-200 bg-[#121721] hover:bg-white/[0.08] border border-white/10 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
          >
            <Wrench className="w-3.5 h-3.5 text-blue-400" aria-hidden="true" />
            <span>Inspect in Workbench</span>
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

      {/* Main Watch Layout: Player + Broadcaster Info | Collapsible P2P Chat */}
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
                          Invite-Only Stream ({channel.capGrantType} CapGrant)
                        </h2>
                        <p className="text-xs text-slate-400 leading-relaxed">
                          {channel.profile.displayName} gated this stream on Holochain 0.7. Present a valid{' '}
                          <code className="font-mono text-slate-200">CapSecret</code> to unlock the MoQ endpoint, SHA-256 TLS pin, and P2P chat.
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
                          type="text"
                          value={secretInput}
                          onChange={(e) => setSecretInput(e.target.value)}
                          placeholder="cap_sec_..."
                          className="w-full px-3 py-2 text-xs font-mono bg-[#0B0E14] border border-white/15 rounded-lg text-white placeholder:text-slate-500 focus:outline-none focus:ring-2 focus:ring-blue-500"
                        />
                      </div>

                      <div className="flex flex-wrap items-center gap-2">
                        <button
                          type="submit"
                          className="inline-flex items-center gap-1.5 px-4 py-2 text-xs font-medium text-white bg-blue-600 hover:bg-blue-500 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
                        >
                          <KeyRound className="w-3.5 h-3.5" aria-hidden="true" />
                          <span>Verify CapSecret</span>
                        </button>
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
                          Test Invalid Token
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
                          Use Valid Invite
                        </button>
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
              ) : !isStreamLive ? (
                /* Offline / Stream Ended State */
                <div className="absolute inset-0 flex flex-col items-center justify-center p-6 text-center bg-[#0B0E14]">
                  <ChannelAvatar profile={channel.profile} size="lg" />
                  <h2 className="font-display text-lg font-semibold text-white mt-4">
                    {channel.profile.displayName} is currently {channel.status}
                  </h2>
                  <p className="text-xs text-slate-400 max-w-md mt-1.5 leading-relaxed">
                    Holochain <code className="font-mono text-slate-300">StreamSession</code> transitioned to{' '}
                    <span className="font-mono text-slate-200">{channel.status}</span> and the ephemeral MoQ track received{' '}
                    <code className="font-mono text-slate-300">PUBLISH_DONE(TrackEnded)</code>.
                  </p>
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
                      reconnecting={
                        primarySub?.terminationStatus === 'Reconnecting'
                      }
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

                  {/* Measured contrast scrim */}
                  <div
                    aria-hidden="true"
                    className="absolute inset-0 bg-gradient-to-t from-black/85 via-transparent to-black/55"
                  />

                  {/* Top-left LIVE + Top-right Live Decoder PiP */}
                  <div className="absolute top-3.5 left-3.5 right-3.5 flex items-start justify-between gap-3">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="inline-flex items-center px-2 py-0.5 rounded bg-red-600 text-white font-mono text-[11px] font-semibold">
                        LIVE
                      </span>
                      <span
                        data-testid="watch-latency-pill"
                        className="inline-flex items-center gap-1.5 px-2.5 py-0.5 rounded bg-black/75 border border-white/15 font-mono text-[11px] text-slate-200 tabular-nums"
                      >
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
                      </span>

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

                    {/* Live Phase 7+ Decoded WebCodecs Temporal Unit Monitor */}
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
                        reconnecting={
                          primarySub?.terminationStatus === 'Reconnecting'
                        }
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

                  {/* Optional Audio-Only Fallback Notice */}
                  {audioOnlyFallback && (
                    <div className="absolute inset-0 flex items-center justify-center pointer-events-none">
                      <div className="px-4 py-2.5 rounded-lg bg-black/85 border border-amber-400/40 text-amber-200 text-xs font-mono">
                        Audio-Only Fallback Active (Opus prio 0 uninterrupted · waiting for AV1 keyframe)
                      </div>
                    </div>
                  )}

                  {/* Optional TLS SHA-256 Pinning Popover */}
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
                        Verified by <code className="font-mono text-slate-300">rustls</code> custom verifier against the fingerprint published on Holochain 0.7.
                      </p>
                    </div>
                  )}

                  {/* Live Opus Audio Activity Strip (bottom-left above controls) */}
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

            {/* Player Control Bar */}
            <div className="px-4 py-2.5 bg-[#0E131D] border-t border-white/10 flex flex-wrap items-center justify-between gap-3">
              <div className="flex items-center gap-3">
                <button
                  type="button"
                  onClick={onTogglePauseStream}
                  disabled={!isUnlocked || !isStreamLive}
                  aria-label={
                    pipeline.status === 'Running' ? 'Pause stream' : 'Play stream'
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
                    aria-label={muted ? 'Unmute Opus audio' : 'Mute Opus audio'}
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

              {/* Right Controls: Quality/ABR Selector, Theatre, Fullscreen */}
              <div className="flex items-center gap-2.5">
                <label htmlFor="watch-quality-select" className="sr-only">
                  Video quality and ABR selector
                </label>
                <select
                  id="watch-quality-select"
                  value={activeQuality}
                  onChange={(e) =>
                    handleQualityChange(e.target.value as QualitySelection)
                  }
                  disabled={!isUnlocked || !isStreamLive}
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
                  onClick={() => setTheatreMode((t) => !t)}
                  aria-pressed={theatreMode}
                  aria-label="Toggle theatre mode"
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
                  aria-label="Toggle fullscreen player"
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
              <ChannelAvatar
                profile={channel.profile}
                size="md"
                liveRing={isStreamLive}
              />
              <div className="min-w-0 space-y-1.5">
                <h1 className="font-display text-lg sm:text-xl font-bold text-white leading-snug text-balance">
                  {channel.title}
                </h1>
                <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-slate-300">
                  <span className="font-semibold text-white">
                    {channel.profile.displayName}
                  </span>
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
                  {channel.profile.bio}
                </p>
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-3 shrink-0">
              <div className="flex items-center gap-4 text-xs font-mono tabular-nums text-slate-300 pr-2">
                <span className="inline-flex items-center gap-1.5">
                  <Users className="w-3.5 h-3.5 text-red-400" aria-hidden="true" />
                  <span>{isStreamLive ? channel.viewerCount : 0}</span>
                </span>
                <span className="inline-flex items-center gap-1.5">
                  <Clock className="w-3.5 h-3.5 text-slate-400" aria-hidden="true" />
                  <span>{isStreamLive ? formatUptime(uptimeMs) : '00:00'}</span>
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

        {/* RIGHT / COLLAPSIBLE LIVE P2P CHAT SIDEBAR */}
        {chatOpen && (
          <aside
            aria-label="Live P2P Chat Sidebar"
            className={`${
              theatreMode ? 'w-full' : 'xl:col-span-4'
            } bg-[#121721] border border-white/10 rounded-xl flex flex-col overflow-hidden`}
          >
            {/* Chat Header */}
            <div className="px-4 py-3 border-b border-white/10 flex items-center justify-between gap-2">
              <div className="min-w-0">
                <h2 className="font-display text-sm font-semibold text-white flex items-center gap-2">
                  <MessageSquare className="w-4 h-4 text-blue-400 shrink-0" aria-hidden="true" />
                  <span>Live P2P Chat</span>
                </h2>
                <p className="text-[11px] font-mono text-slate-400 truncate mt-0.5">
                  recv_remote_signal (Unrestricted) · {social.dhtChatWrites} DHT writes
                </p>
              </div>
              <span className="font-mono text-[11px] text-slate-400 tabular-nums shrink-0">
                {messages.length} msgs
              </span>
            </div>

            {/* Moderation Signal Test Strip */}
            {canModerate && (
              <div className="px-4 py-2.5 bg-[#0E131D] border-b border-white/10 flex flex-wrap items-center justify-between gap-2 text-[11px]">
                <span className="text-slate-400">
                  Mod tools active ({moderators.length} mod, {bans.length} restricted)
                </span>
                <button
                  type="button"
                  onClick={() =>
                    onSimulatePeerSignal(
                      channel.agentPubKey,
                      MALLORY_AGENT_KEY,
                      'mallory_spoofer',
                      malloryBanned
                        ? 'Attempting to bypass channel ban via raw remote signal!'
                        : 'Testing P2P remote signal delivery before ban.'
                    )
                  }
                  className="px-2.5 py-1 rounded bg-white/[0.06] hover:bg-white/[0.12] border border-white/10 text-slate-200 font-medium transition-colors whitespace-nowrap cursor-pointer"
                >
                  Simulate Mallory Signal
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
                    {droppedHere.length} banned/timed-out remote signal
                    {droppedHere.length === 1 ? '' : 's'} dropped
                  </span>
                </div>
                <p className="text-[11px] text-red-200/90 leading-snug">
                  {droppedHere[0].detail}
                </p>
              </div>
            )}

            {/* Chat Message Feed */}
            <div className="p-4 space-y-3 max-h-[420px] min-h-[280px] overflow-y-auto flex-1">
              {!isUnlocked ? (
                <p className="text-xs text-slate-400 leading-relaxed">
                  Verify the channel&apos;s <code className="font-mono text-slate-300">CapSecret</code> to join P2P chat remote signals.
                </p>
              ) : messages.length === 0 ? (
                <p className="text-xs text-slate-400 leading-relaxed">
                  No P2P chat signals yet. Send a message below — it routes directly via{' '}
                  <code className="font-mono text-slate-300">send_remote_signal</code> with zero DHT writes.
                </p>
              ) : (
                messages.map((msg) => {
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
                              title="Delete message"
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
                                      reason: '5-minute timeout from live chat',
                                    })
                                  }
                                  aria-label={`Timeout ${msg.senderHandle}`}
                                  title="Timeout 5m"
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
                                      reason: 'Banned by channel moderator',
                                    })
                                  }
                                  aria-label={`Ban ${msg.senderHandle}`}
                                  title="Ban user"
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

            {/* Chat Input Form */}
            <form
              onSubmit={handleChatSubmit}
              className="p-3 border-t border-white/10 bg-[#0E131D] flex items-center gap-2"
            >
              <label htmlFor="p2p-chat-input" className="sr-only">
                Send P2P chat message as {localProfile.handle}
              </label>
              <input
                id="p2p-chat-input"
                type="text"
                value={chatInput}
                onChange={(e) => setChatInput(e.target.value)}
                disabled={!isUnlocked}
                placeholder={
                  isUnlocked
                    ? `Send remote signal as @${localProfile.handle}...`
                    : 'Unlock stream to chat...'
                }
                className="flex-1 min-w-0 px-3 py-2 text-xs bg-[#121721] border border-white/15 rounded-lg text-white placeholder:text-slate-500 focus:outline-none focus:ring-2 focus:ring-blue-500 disabled:opacity-40"
              />
              <button
                type="submit"
                disabled={!isUnlocked || !chatInput.trim()}
                aria-label="Send P2P chat signal"
                className="inline-flex items-center justify-center p-2 rounded-lg bg-blue-600 hover:bg-blue-500 disabled:opacity-40 text-white transition-colors shrink-0 cursor-pointer"
              >
                <Send className="w-4 h-4" aria-hidden="true" />
              </button>
            </form>
          </aside>
        )}
      </div>
    </div>
  );
};
