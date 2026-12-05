import React, { useMemo, useState } from 'react';
import {
  ArrowLeft,
  Clock,
  Heart,
  KeyRound,
  Lock,
  MessageSquareOff,
  ShieldAlert,
  ShieldCheck,
  User,
  Wrench,
} from 'lucide-react';
import {
  INVALID_CAP_SECRET,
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
  formatUptime,
} from '../engine/socialPlane';
import {
  BackendHealthProbe,
  RuntimeBackendMode,
} from '../services/backendContracts';
import { ChannelAvatar } from './ChannelAvatar';
import { SubscriberVideoCanvas } from './SubscriberVideoCanvas';
import {
  AccessBadge,
  ConnectionBadgeState,
  LiveBadge,
  ProvenanceBadge,
} from './ui/StatusBadge';
import { VideoPlayerStage } from './ui/VideoPlayerStage';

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
  theatreModeDefault?: boolean;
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
    actorAgentKey?: string;
    actorHandle?: string;
    reason?: string;
  }) => { valid: boolean; code: string; reason: string };
  onUpdateLocalChatFilters: (patch: Partial<LocalChatFilterPrefs>) => void;
  onTogglePauseStream: () => void;
  onUpdatePipelineConfig: (patch: Partial<PublisherConfig>) => void;
}

export const WatchChannelView: React.FC<WatchChannelViewProps> = ({
  channel,
  social,
  pipeline,
  mediaController,
  mediaState,
  theatreModeDefault = false,
  onBackToBrowse,
  onOpenChannelProfile,
  onOpenWorkbench,
  onToggleFollow,
  onAttemptUnlock,
  onTogglePauseStream,
  onUpdatePipelineConfig,
}) => {
  const [theatreMode, setTheatreMode] = useState(theatreModeDefault);
  const [faultState, setFaultState] = useState<ViewerPlaybackFaultState>('nominal');
  const [secretInput, setSecretInput] = useState('');
  const [unlockFeedback, setUnlockFeedback] = useState<{
    authorized: boolean;
    detail: string;
  } | null>(null);

  const isFollowing = social.followedChannelKeys.includes(channel.agentPubKey);
  const isPrivate = channel.accessPolicy !== 'Public';
  const isUnlocked =
    !isPrivate || social.unlockedChannelKeys.includes(channel.agentPubKey);
  const isLive = channel.status === 'Active' && faultState === 'nominal';
  const isPaused = pipeline.status === 'Paused';

  const primarySubscriber = pipeline.subscribers[0] ?? null;

  const connectionState: ConnectionBadgeState = useMemo(() => {
    if (faultState === 'admission_rejected' || (!isUnlocked && isPrivate)) {
      return 'unauthorized';
    }
    if (faultState === 'ended_broadcast' || channel.status === 'Ended') {
      return 'ended';
    }
    if (faultState === 'expired_session') return 'expired';
    if (faultState === 'unavailable_publisher' || faultState === 'unsupported_codec') {
      return 'offline';
    }
    if (primarySubscriber?.terminationStatus === 'Reconnecting') return 'reconnecting';
    if (isLive) return 'connected';
    return 'offline';
  }, [faultState, isUnlocked, isPrivate, channel.status, primarySubscriber?.terminationStatus, isLive]);

  const terminalOverlay = useMemo(() => {
    if (faultState === 'ended_broadcast' || channel.status === 'Ended') {
      return {
        kind: 'ended' as const,
        heading: 'Broadcast Ended',
        message: `${channel.profile.displayName} has ended this live broadcast.`,
        actionLabel: 'Browse Live Channels',
        onAction: onBackToBrowse,
      };
    }
    if (faultState === 'expired_session') {
      return {
        kind: 'expired' as const,
        heading: 'Stream Session Expired',
        message: 'This directory session heartbeat expired before a fresh announcement arrived.',
        actionLabel: 'Back to Directory',
        onAction: onBackToBrowse,
      };
    }
    if (faultState === 'admission_rejected') {
      return {
        kind: 'unauthorized' as const,
        heading: 'Admission Rejected',
        message: 'The publisher rejected the admission proof for this invite-only stream.',
        actionLabel: 'Return to Directory',
        onAction: onBackToBrowse,
      };
    }
    if (faultState === 'unavailable_publisher' || faultState === 'unsupported_codec') {
      return {
        kind: 'unavailable' as const,
        heading:
          faultState === 'unsupported_codec'
            ? 'Unsupported Browser Codec'
            : 'Publisher Unavailable',
        message:
          faultState === 'unsupported_codec'
            ? 'This browser does not support hardware or software WebCodecs AV1 decoding.'
            : 'Unable to reach the publisher QUIC transport endpoint right now.',
        actionLabel: 'Retry Stream',
        onAction: () => setFaultState('nominal'),
      };
    }
    return null;
  }, [faultState, channel.status, channel.profile.displayName, onBackToBrowse]);

  const handleUnlockSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    const res = onAttemptUnlock(channel.agentPubKey, secretInput.trim());
    setUnlockFeedback({ authorized: res.authorized, detail: res.detail });
  };

  const diagnosticsContent = (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <h3 className="font-display text-sm font-semibold text-white">
            Stream Transport &amp; Playback Telemetry
          </h3>
          <ProvenanceBadge provenance="simulated" />
        </div>
        <button
          type="button"
          onClick={onOpenWorkbench}
          className="min-h-[36px] px-3 rounded-lg bg-white/[0.06] hover:bg-white/[0.12] text-xs font-medium text-slate-200 inline-flex items-center gap-1.5 cursor-pointer"
        >
          <Wrench className="w-3.5 h-3.5 text-blue-400" aria-hidden="true" />
          <span>Open Protocol Workbench</span>
        </button>
      </div>

      <div className="grid grid-cols-2 sm:grid-cols-4 gap-3 text-xs">
        <div className="p-3 rounded-xl bg-[#0A0B0F] border border-white/[0.08]">
          <span className="text-slate-400 block">Codec</span>
          <span className="font-mono text-white font-medium mt-0.5 block">
            {mediaState.codecLabel}
          </span>
        </div>
        <div className="p-3 rounded-xl bg-[#0A0B0F] border border-white/[0.08]">
          <span className="text-slate-400 block">Resolution</span>
          <span className="font-mono text-white font-medium mt-0.5 block tabular-nums">
            {mediaState.captureWidth}×{mediaState.captureHeight}
          </span>
        </div>
        <div className="p-3 rounded-xl bg-[#0A0B0F] border border-white/[0.08]">
          <span className="text-slate-400 block">Active Rendition</span>
          <span className="font-mono text-white font-medium mt-0.5 block">
            {VIDEO_RENDITIONS[pipeline.activeRendition]?.label ?? pipeline.activeRendition}
          </span>
        </div>
        <div className="p-3 rounded-xl bg-[#0A0B0F] border border-white/[0.08]">
          <span className="text-slate-400 block">Transport Mode</span>
          <span className="font-mono text-white font-medium mt-0.5 block">
            {pipeline.config.topology === 'moq_relay' ? 'MoQ Relay (E2E)' : 'Direct QUIC'}
          </span>
        </div>
      </div>

      {/* Simulated fault-state previewer for QA without cluttering main viewer UI */}
      <div className="pt-2 border-t border-white/[0.08] flex flex-wrap items-center gap-2 text-xs">
        <span className="text-slate-400">Preview playback state:</span>
        {(
          [
            ['nominal', 'Live'],
            ['ended_broadcast', 'Ended'],
            ['expired_session', 'Expired'],
            ['admission_rejected', 'Admission Rejected'],
            ['unavailable_publisher', 'Unavailable'],
          ] as const
        ).map(([key, label]) => (
          <button
            key={key}
            type="button"
            onClick={() => setFaultState(key)}
            className={`px-2.5 py-1 rounded-md text-[11px] font-medium cursor-pointer ${
              faultState === key
                ? 'bg-blue-600 text-white'
                : 'bg-white/[0.05] text-slate-300 hover:text-white'
            }`}
          >
            {label}
          </button>
        ))}

        <label className="ml-auto flex items-center gap-2 text-slate-300">
          <span>Target quality:</span>
          <select
            value={pipeline.config.bandwidthKbps}
            onChange={(e) =>
              onUpdatePipelineConfig({ bandwidthKbps: Number(e.target.value) })
            }
            className="px-2 py-1 rounded-md bg-[#0A0B0F] border border-white/[0.14] text-white text-xs"
          >
            {Object.values(VIDEO_RENDITIONS).map((r) => (
              <option key={r.id} value={r.targetBitrateKbps}>
                {r.label}
              </option>
            ))}
          </select>
        </label>
      </div>
    </div>
  );

  return (
    <div className="space-y-6">
      {/* Compact Back Navigation */}
      <div className="flex items-center justify-between gap-3">
        <button
          type="button"
          onClick={onBackToBrowse}
          className="min-h-[40px] px-3 -ml-3 rounded-xl inline-flex items-center gap-2 text-sm font-medium text-slate-300 hover:text-white hover:bg-white/[0.06] transition-colors cursor-pointer"
        >
          <ArrowLeft className="w-4 h-4" aria-hidden="true" />
          <span>Back to Browse</span>
        </button>
        <div className="flex items-center gap-2">
          <AccessBadge isPrivate={isPrivate} />
          {isLive && <LiveBadge />}
        </div>
      </div>

      {/* Main Watch Grid: Player-first, theatre expands full width */}
      <div
        className={`grid gap-6 ${
          theatreMode ? 'grid-cols-1' : 'grid-cols-1 xl:grid-cols-12'
        }`}
      >
        <div className={theatreMode ? 'space-y-5' : 'xl:col-span-8 space-y-5'}>
          {/* Invite-only Admission Gate OR Distraction-Free Video Player */}
          {!isUnlocked ? (
            <section
              aria-label="Invite-only broadcast admission"
              className="rounded-2xl bg-[#13161F] border border-amber-500/30 p-6 sm:p-8 space-y-5"
            >
              <div className="flex items-start gap-3">
                <div className="w-11 h-11 rounded-xl bg-amber-500/15 text-amber-300 flex items-center justify-center shrink-0">
                  <Lock className="w-5 h-5" aria-hidden="true" />
                </div>
                <div className="space-y-1">
                  <h1 className="font-display text-xl font-bold text-white">
                    Invite-Only Broadcast
                  </h1>
                  <p className="text-sm text-slate-300 leading-relaxed">
                    {channel.profile.displayName} requires an admission capability secret to join this stream.
                  </p>
                </div>
              </div>

              <form onSubmit={handleUnlockSubmit} className="space-y-3 max-w-md">
                <label
                  htmlFor="watch-cap-secret"
                  className="block text-xs font-medium text-slate-200"
                >
                  Admission Secret
                </label>
                <div className="flex flex-col sm:flex-row gap-2">
                  <input
                    id="watch-cap-secret"
                    type="password"
                    value={secretInput}
                    onChange={(e) => setSecretInput(e.target.value)}
                    placeholder="Enter capability secret..."
                    className="flex-1 min-h-[44px] px-3.5 text-sm font-mono rounded-xl bg-[#0A0B0F] border border-white/[0.14] text-white"
                  />
                  <button
                    type="submit"
                    className="min-h-[44px] px-5 rounded-xl bg-[#E11D48] hover:bg-[#BE123C] text-white text-sm font-semibold inline-flex items-center justify-center gap-2 cursor-pointer"
                  >
                    <KeyRound className="w-4 h-4" aria-hidden="true" />
                    <span>Unlock</span>
                  </button>
                </div>
                <div className="flex flex-wrap gap-2 pt-1 text-xs">
                  <button
                    type="button"
                    onClick={() => setSecretInput(VALID_CAP_SECRET)}
                    className="px-2.5 py-1 rounded-lg bg-emerald-500/12 text-emerald-200 border border-emerald-500/30 cursor-pointer"
                  >
                    Fill valid demo secret
                  </button>
                  <button
                    type="button"
                    onClick={() => setSecretInput(INVALID_CAP_SECRET)}
                    className="px-2.5 py-1 rounded-lg bg-red-500/12 text-red-200 border border-red-500/30 cursor-pointer"
                  >
                    Test invalid secret
                  </button>
                </div>
                {unlockFeedback && (
                  <p
                    role="alert"
                    className={`text-xs flex items-center gap-1.5 ${
                      unlockFeedback.authorized ? 'text-emerald-300' : 'text-red-300'
                    }`}
                  >
                    {unlockFeedback.authorized ? (
                      <ShieldCheck className="w-4 h-4 shrink-0" aria-hidden="true" />
                    ) : (
                      <ShieldAlert className="w-4 h-4 shrink-0" aria-hidden="true" />
                    )}
                    <span>{unlockFeedback.detail}</span>
                  </p>
                )}
              </form>
            </section>
          ) : (
            <VideoPlayerStage
              title={channel.title}
              isLive={isLive}
              isPrivate={isPrivate}
              connectionState={connectionState}
              statusDetail={
                isPaused
                  ? 'Playback paused'
                  : `${VIDEO_RENDITIONS[pipeline.activeRendition]?.label ?? pipeline.activeRendition} · ${mediaState.codecLabel}`
              }
              codecLabel={mediaState.activeCodec ?? 'AV1'}
              resolutionLabel={`${mediaState.captureWidth}×${mediaState.captureHeight}`}
              isPaused={isPaused}
              onTogglePause={onTogglePauseStream}
              theatreMode={theatreMode}
              onToggleTheatreMode={() => setTheatreMode((t) => !t)}
              terminalOverlay={terminalOverlay}
              diagnosticsContent={diagnosticsContent}
            >
              {primarySubscriber ? (
                <SubscriberVideoCanvas
                  controller={mediaController}
                  subscriberId={primarySubscriber.id}
                  fallbackFrameIndex={primarySubscriber.lastDecodedObject?.captureSeq ?? null}
                  frozen={primarySubscriber.decoderState === 'Waiting'}
                  reconnecting={primarySubscriber.terminationStatus === 'Reconnecting'}
                  ended={!isLive}
                  label={channel.title}
                  width={960}
                  height={540}
                  className="w-full h-full object-contain"
                />
              ) : (
                <div className="w-full h-full flex items-center justify-center text-sm text-slate-400">
                  Waiting for decoded video frames...
                </div>
              )}
            </VideoPlayerStage>
          )}

          {/* Channel Info & Follow Controls */}
          <section
            aria-label="Channel information"
            className="rounded-2xl bg-[#13161F] border border-white/[0.08] p-5 sm:p-6 space-y-4"
          >
            <div className="flex flex-col sm:flex-row sm:items-start justify-between gap-4">
              <div className="space-y-2 min-w-0">
                <h1 className="font-display text-xl sm:text-2xl font-bold text-white leading-snug">
                  {channel.title}
                </h1>
                <div className="flex flex-wrap items-center gap-3 text-xs text-slate-300">
                  <span className="px-2.5 py-0.5 rounded-full bg-white/[0.06] border border-white/10 font-medium">
                    {channel.category}
                  </span>
                  <span className="inline-flex items-center gap-1 tabular-nums">
                    <Clock className="w-3.5 h-3.5 text-slate-400" aria-hidden="true" />
                    <span>{isLive ? formatUptime(channel.startedAtMs) : 'Offline'}</span>
                  </span>
                  <span>{channel.followerCount.toLocaleString()} followers</span>
                </div>
              </div>

              <div className="flex items-center gap-2 shrink-0">
                <button
                  type="button"
                  onClick={() => onToggleFollow(channel.agentPubKey)}
                  aria-pressed={isFollowing}
                  data-testid="watch-follow-btn"
                  className={`min-h-[44px] px-5 py-2.5 rounded-xl text-sm font-semibold inline-flex items-center gap-2 transition-colors cursor-pointer ${
                    isFollowing
                      ? 'bg-white/[0.08] hover:bg-white/[0.14] text-white border border-white/15'
                      : 'bg-[#E11D48] hover:bg-[#BE123C] text-white'
                  }`}
                >
                  <Heart
                    className={`w-4 h-4 ${isFollowing ? 'fill-[#E11D48] text-[#E11D48]' : ''}`}
                    aria-hidden="true"
                  />
                  <span>{isFollowing ? 'Following' : 'Follow'}</span>
                </button>
                <button
                  type="button"
                  onClick={() => onOpenChannelProfile(channel.agentPubKey)}
                  className="min-h-[44px] px-4 py-2.5 rounded-xl bg-white/[0.06] hover:bg-white/[0.12] text-slate-100 border border-white/10 text-sm font-medium inline-flex items-center gap-2 transition-colors cursor-pointer"
                >
                  <User className="w-4 h-4" aria-hidden="true" />
                  <span>Channel</span>
                </button>
              </div>
            </div>

            <div className="pt-4 border-t border-white/[0.08] flex items-start gap-3.5">
              <button
                type="button"
                onClick={() => onOpenChannelProfile(channel.agentPubKey)}
                aria-label={`View ${channel.profile.displayName} profile`}
                className="shrink-0 rounded-full cursor-pointer"
              >
                <ChannelAvatar
                  displayName={channel.profile.displayName}
                  avatarUrl={channel.profile.avatarUrl}
                  size="lg"
                />
              </button>
              <div className="min-w-0 space-y-1">
                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    onClick={() => onOpenChannelProfile(channel.agentPubKey)}
                    className="font-display text-base font-semibold text-white hover:text-rose-200 transition-colors cursor-pointer"
                  >
                    {channel.profile.displayName}
                  </button>
                  <span className="text-xs text-slate-400">{channel.profile.handle}</span>
                </div>
                <p className="text-sm text-slate-300 leading-relaxed">
                  {channel.description || channel.profile.bio}
                </p>
              </div>
            </div>
          </section>
        </div>

        {/* Side Rail: Honest Deferred Live Chat & Viewer Presence Notice */}
        <aside
          aria-label="Community and live chat status"
          className={theatreMode ? '' : 'xl:col-span-4'}
        >
          <div className="rounded-2xl bg-[#13161F] border border-white/[0.08] p-5 sm:p-6 space-y-4">
            <div className="flex items-center justify-between gap-2 pb-3 border-b border-white/[0.08]">
              <h2 className="font-display text-base font-semibold text-white">
                Live Chat &amp; Presence
              </h2>
              <span className="px-2 py-0.5 text-[11px] font-medium rounded-full bg-white/[0.06] text-slate-300 border border-white/10">
                Deferred (Phase 7)
              </span>
            </div>

            <div className="py-6 px-4 rounded-xl bg-[#0A0B0F] border border-white/[0.06] text-center space-y-3">
              <div className="w-10 h-10 rounded-xl bg-white/[0.06] text-slate-300 flex items-center justify-center mx-auto">
                <MessageSquareOff className="w-5 h-5" aria-hidden="true" />
              </div>
              <div className="space-y-1">
                <h3 className="text-sm font-semibold text-white">
                  Realtime Chat Not Yet Wired
                </h3>
                <p className="text-xs text-slate-300 leading-relaxed">
                  Authenticated realtime chat, live viewer presence, and temporary timeouts are intentionally deferred to the Phase 7 MoQ realtime service so ephemeral messages never touch the Holochain DHT.
                </p>
              </div>
            </div>

            {channel.profile.channelRules && channel.profile.channelRules.length > 0 && (
              <div className="space-y-2 pt-1">
                <h3 className="text-xs font-semibold uppercase tracking-wider text-slate-400">
                  Channel Guidelines
                </h3>
                <ul className="space-y-1.5 text-xs text-slate-300 list-disc pl-4">
                  {channel.profile.channelRules.map((rule, idx) => (
                    <li key={idx}>{rule}</li>
                  ))}
                </ul>
              </div>
            )}
          </div>
        </aside>
      </div>
    </div>
  );
};
