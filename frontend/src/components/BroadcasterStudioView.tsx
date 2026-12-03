import React, { useEffect, useState } from 'react';
import {
  AlertTriangle,
  Camera,
  CameraOff,
  Check,
  Clock,
  Copy,
  Cpu,
  ExternalLink,
  Lock,
  MessageSquare,
  Mic,
  MicOff,
  Monitor,
  Radio,
  Send,
  ShieldAlert,
  ShieldCheck,
  SlidersHorizontal,
  Square,
  Trash2,
  UserCog,
  UserPlus,
  UserX,
  Users,
  Volume2,
  Wrench,
  X,
} from 'lucide-react';
import {
  BOB_AGENT_KEY,
  CapGrantType,
  MALLORY_AGENT_KEY,
  StreamAccessPolicy,
} from '../engine/controlPlane';
import {
  PipelineSnapshot,
  PublisherConfig,
  VIDEO_RENDITIONS,
} from '../engine/simulation';
import {
  CaptureSourceMode,
  WebCodecsMediaController,
  WebCodecsRuntimeState,
} from '../engine/webcodecs';
import {
  DEVON_AGENT_KEY,
  KAITO_AGENT_KEY,
  MAYA_AGENT_KEY,
  ModerationActionKind,
  STREAM_CATEGORIES,
  SocialPlaneState,
  StreamCategory,
  formatUptime,
  validateStreamFormInput,
} from '../engine/socialPlane';
import {
  BackendHealthProbe,
  RuntimeBackendMode,
} from '../services/backendContracts';
import { ChannelAvatar } from './ChannelAvatar';
import { PublisherPreviewSurface } from './PublisherPreviewSurface';

interface BroadcasterStudioViewProps {
  social: SocialPlaneState;
  pipeline: PipelineSnapshot;
  mediaController: WebCodecsMediaController | null;
  mediaState: WebCodecsRuntimeState;
  backendMode: RuntimeBackendMode;
  healthProbe: BackendHealthProbe;
  onSelectCaptureSource: (mode: CaptureSourceMode) => void;
  onToggleMicrophone: (enable: boolean) => void;
  onSetMicMuted: (muted: boolean) => void;
  onSetCameraEnabled: (enabled: boolean) => void;
  onDismissMediaMessage: () => void;
  onGoLiveToggle: (goLive: boolean) => void;
  onUpdateStreamConfig: (patch: {
    title?: string;
    description?: string;
    category?: Exclude<StreamCategory, 'All'>;
    tags?: string[];
    accessPolicy?: StreamAccessPolicy;
    capGrantType?: CapGrantType;
    capSecret?: string;
  }) => void;
  onUpdatePipelineConfig: (patch: Partial<PublisherConfig>) => void;
  onSendChat: (channelAgentKey: string, text: string) => void;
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
  onSetSlowMode: (channelAgentKey: string, seconds: number) => void;
  onUpdateChannelRules: (channelAgentKey: string, rules: string[]) => void;
  onOpenWatchOwnChannel: () => void;
  onOpenOwnProfile: () => void;
  onOpenProfileModal: () => void;
  onOpenWorkbench: () => void;
}

const ASSIGNABLE_PEERS = [
  { agentPubKey: BOB_AGENT_KEY, handle: 'bob_verifier' },
  { agentPubKey: KAITO_AGENT_KEY, handle: 'kaito_dsp' },
  { agentPubKey: MAYA_AGENT_KEY, handle: 'maya_dht' },
  { agentPubKey: DEVON_AGENT_KEY, handle: 'devon_poly' },
];

type QualityOption = 'auto' | 'video-720p' | 'video-360p' | 'video-180p';

export const BroadcasterStudioView: React.FC<BroadcasterStudioViewProps> = ({
  social,
  pipeline,
  mediaController,
  mediaState,
  backendMode,
  healthProbe,
  onSelectCaptureSource,
  onToggleMicrophone,
  onSetMicMuted,
  onSetCameraEnabled,
  onDismissMediaMessage,
  onGoLiveToggle,
  onUpdateStreamConfig,
  onUpdatePipelineConfig,
  onSendChat,
  onModerationAction,
  onSetSlowMode,
  onUpdateChannelRules,
  onOpenWatchOwnChannel,
  onOpenOwnProfile,
  onOpenProfileModal,
  onOpenWorkbench,
}) => {
  const localChannel =
    social.channels.find((c) => c.isLocalBroadcaster) ?? social.channels[0];

  const [titleDraft, setTitleDraft] = useState(localChannel.title);
  const [descDraft, setDescDraft] = useState(localChannel.description ?? '');
  const [categoryDraft, setCategoryDraft] = useState<
    Exclude<StreamCategory, 'All'>
  >(localChannel.category);
  const [tagsDraft, setTagsDraft] = useState(localChannel.tags.join(', '));
  const [policyDraft, setPolicyDraft] = useState<StreamAccessPolicy>(
    localChannel.accessPolicy
  );
  const [grantDraft, setGrantDraft] = useState<CapGrantType>(
    localChannel.capGrantType === 'Unrestricted'
      ? 'Transferable'
      : localChannel.capGrantType
  );
  const [formErrors, setFormErrors] = useState<Record<string, string>>({});
  const [savedNotice, setSavedNotice] = useState(false);
  const [copiedSecret, setCopiedSecret] = useState(false);
  const [selectedModPeer, setSelectedModPeer] = useState(KAITO_AGENT_KEY);
  const [modIntegrityResult, setModIntegrityResult] = useState<{
    valid: boolean;
    code: string;
    reason: string;
  } | null>(null);
  const [studioChatInput, setStudioChatInput] = useState('');
  const [rulesDraft, setRulesDraft] = useState(
    (localChannel.profile.channelRules ?? []).join('\n')
  );
  const [rulesSaved, setRulesSaved] = useState(false);
  const [durationTick, setDurationTick] = useState(0);

  useEffect(() => {
    const id = window.setInterval(() => setDurationTick((n) => n + 1), 1000);
    return () => window.clearInterval(id);
  }, []);

  const isLive = localChannel.status === 'Active';
  const moderators = social.moderatorsByChannel[localChannel.agentPubKey] ?? [];
  const bans = social.bansByChannel[localChannel.agentPubKey] ?? [];
  const messages = social.chatByChannel[localChannel.agentPubKey] ?? [];
  const slowModeSeconds =
    social.slowModeSecondsByChannel[localChannel.agentPubKey] ?? 0;
  const modActivity = social.moderatorActivityLog.filter(
    (e) => e.channelAgentKey === localChannel.agentPubKey
  );
  const renditionSpec = VIDEO_RENDITIONS[pipeline.activeRendition];
  const primarySub = pipeline.subscribers[0];

  const broadcastDurationMs = isLive
    ? Math.max(0, social.nowMs - localChannel.startedAtMs + durationTick * 1000)
    : 0;

  const activeQuality: QualityOption = pipeline.config.abrEnabled
    ? 'auto'
    : pipeline.activeRendition;

  const outputLevel =
    isLive && pipeline.config.audioEnabled && !mediaState.micMuted
      ? Math.min(100, Math.round(mediaState.micLevel * 0.92 + 6))
      : 0;

  const handleQualityChange = (val: QualityOption) => {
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

  const handleSaveMetadata = (e: React.FormEvent) => {
    e.preventDefault();
    const validation = validateStreamFormInput({
      title: titleDraft,
      description: descDraft,
      tagsRaw: tagsDraft,
    });
    if (!validation.valid) {
      setFormErrors(validation.errors);
      setSavedNotice(false);
      return;
    }
    setFormErrors({});
    const parsedTags = tagsDraft
      .split(',')
      .map((t) => t.trim())
      .filter(Boolean)
      .slice(0, 6);
    onUpdateStreamConfig({
      title: titleDraft.trim(),
      description: descDraft.trim(),
      category: categoryDraft,
      tags: parsedTags,
      accessPolicy: policyDraft,
      capGrantType: policyDraft === 'Public' ? 'Unrestricted' : grantDraft,
    });
    setSavedNotice(true);
    window.setTimeout(() => setSavedNotice(false), 2000);
  };

  const handleCopySecret = () => {
    void navigator.clipboard?.writeText(localChannel.capSecret).catch(() => {});
    setCopiedSecret(true);
    window.setTimeout(() => setCopiedSecret(false), 1500);
  };

  const handleAssignMod = () => {
    const peer = ASSIGNABLE_PEERS.find((p) => p.agentPubKey === selectedModPeer);
    if (!peer) return;
    const res = onModerationAction({
      channelAgentKey: localChannel.agentPubKey,
      action: 'assign_moderator',
      targetAgentKey: peer.agentPubKey,
      targetHandle: peer.handle,
    });
    setModIntegrityResult(res);
  };

  const handleTestUnauthorizedModCommit = () => {
    const res = onModerationAction({
      channelAgentKey: localChannel.agentPubKey,
      actorAgentKey: MALLORY_AGENT_KEY,
      actorHandle: 'mallory_spoofer',
      action: 'ban_user',
      targetAgentKey: BOB_AGENT_KEY,
      targetHandle: 'bob_verifier',
      reason: 'Unauthorized spoofed ban commit',
    });
    setModIntegrityResult(res);
  };

  const handleStudioChatSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    if (!studioChatInput.trim()) return;
    onSendChat(localChannel.agentPubKey, studioChatInput);
    setStudioChatInput('');
  };

  const handleSaveRules = () => {
    const parsed = rulesDraft
      .split('\n')
      .map((r) => r.trim())
      .filter(Boolean);
    onUpdateChannelRules(localChannel.agentPubKey, parsed);
    setRulesSaved(true);
    window.setTimeout(() => setRulesSaved(false), 1800);
  };

  const isRealBackendOffline =
    backendMode === 'real_backend' && !healthProbe.conductorConnected;

  return (
    <div className="space-y-6">
      {/* Studio Page Header */}
      <section className="flex flex-col lg:flex-row lg:items-end justify-between gap-4 pb-5 border-b border-white/10">
        <div className="space-y-1.5 max-w-2xl">
          <p className="text-xs font-medium text-blue-400">
            Broadcaster Studio · Single WebCodecs + MoQ Pipeline · Holochain Control Plane
          </p>
          <h1 className="font-display text-2xl sm:text-3xl font-bold tracking-tight text-white text-balance">
            Broadcast Studio &amp; Moderation
          </h1>
          <p className="text-sm text-slate-400 leading-relaxed">
            Configure video/audio capture, stream quality, access policy, and durable vs. live-session moderation from one unified workspace.
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2.5 shrink-0">
          <button
            type="button"
            onClick={onOpenOwnProfile}
            className="inline-flex items-center gap-2 px-3 py-2 text-xs font-medium text-slate-200 bg-[#121721] hover:bg-white/[0.08] border border-white/10 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
          >
            <span>Channel Profile</span>
          </button>
          <button
            type="button"
            onClick={onOpenProfileModal}
            className="inline-flex items-center gap-2 px-3 py-2 text-xs font-medium text-slate-200 bg-[#121721] hover:bg-white/[0.08] border border-white/10 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
          >
            <UserCog className="w-3.5 h-3.5 text-slate-300" aria-hidden="true" />
            <span>Edit Profile</span>
          </button>
          <button
            type="button"
            onClick={onOpenWatchOwnChannel}
            className="inline-flex items-center gap-2 px-3 py-2 text-xs font-medium text-slate-200 bg-[#121721] hover:bg-white/[0.08] border border-white/10 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
          >
            <ExternalLink className="w-3.5 h-3.5 text-blue-400" aria-hidden="true" />
            <span>Watch Page</span>
          </button>
          <button
            type="button"
            onClick={() => onGoLiveToggle(!isLive)}
            disabled={isRealBackendOffline}
            data-testid="studio-go-live-btn"
            className={`inline-flex items-center gap-2 px-4 py-2 text-xs font-semibold rounded-lg transition-colors whitespace-nowrap shrink-0 disabled:opacity-40 cursor-pointer ${
              isLive
                ? 'bg-red-600 hover:bg-red-500 text-white'
                : 'bg-emerald-600 hover:bg-emerald-500 text-white'
            }`}
          >
            {isLive ? (
              <>
                <Square className="w-3.5 h-3.5 fill-current" aria-hidden="true" />
                <span>End Broadcast</span>
              </>
            ) : (
              <>
                <Radio className="w-4 h-4" aria-hidden="true" />
                <span>Start Broadcast</span>
              </>
            )}
          </button>
        </div>
      </section>

      {isRealBackendOffline && (
        <div
          role="alert"
          className="px-4 py-3 rounded-xl bg-amber-500/10 border border-amber-500/35 text-xs text-amber-200 flex items-start gap-2.5"
        >
          <AlertTriangle className="w-4 h-4 text-amber-400 shrink-0 mt-0.5" aria-hidden="true" />
          <div>
            <strong className="font-semibold">Real Backend Mode Unavailable:</strong>{' '}
            {healthProbe.detail} Broadcast start/stop requires a live Holochain conductor &amp; Rust MoQ gateway. Local camera/mic preview remains available for device checks.
          </div>
        </div>
      )}

      {/* Live Status Summary Bar: Duration, Viewers, Encoder Health, Connection Health */}
      <dl className="grid grid-cols-2 lg:grid-cols-4 gap-3">
        <div className="bg-[#121721] border border-white/10 rounded-xl p-4">
          <dt className="text-[11px] text-slate-400 flex items-center gap-1.5">
            <Clock className="w-3.5 h-3.5 text-slate-400" aria-hidden="true" />
            <span>Broadcast Duration</span>
          </dt>
          <dd
            data-testid="studio-duration-readout"
            className="font-mono text-lg font-semibold text-white tabular-nums mt-1"
          >
            {isLive ? formatUptime(broadcastDurationMs) : '00:00'}
          </dd>
          <div className="text-[11px] font-mono text-slate-400 mt-0.5">
            Status:{' '}
            <span
              data-testid="studio-stream-status"
              className={isLive ? 'text-emerald-400' : 'text-amber-300'}
            >
              {localChannel.status}
            </span>
          </div>
        </div>

        <div className="bg-[#121721] border border-white/10 rounded-xl p-4">
          <dt className="text-[11px] text-slate-400 flex items-center gap-1.5">
            <Users className="w-3.5 h-3.5 text-slate-400" aria-hidden="true" />
            <span>Live Viewers</span>
          </dt>
          <dd className="font-mono text-lg font-semibold text-white tabular-nums mt-1">
            {isLive ? localChannel.viewerCount : 0}
          </dd>
          <div className="text-[11px] text-slate-400 mt-0.5">
            {backendMode === 'simulation' ? 'Simulated presence' : 'Unavailable'}
          </div>
        </div>

        <div className="bg-[#121721] border border-white/10 rounded-xl p-4">
          <dt className="text-[11px] text-slate-400">Encoder Health</dt>
          <dd className="font-mono text-lg font-semibold text-blue-400 tabular-nums mt-1 truncate">
            {mediaState.supported
              ? mediaState.activeCodec ?? 'Negotiating'
              : 'Fallback'}
          </dd>
          <div className="text-[11px] font-mono text-slate-400 tabular-nums mt-0.5">
            {pipeline.encodedFrames} frames · {pipeline.droppedRawFrames} raw drops
          </div>
        </div>

        <div className="bg-[#121721] border border-white/10 rounded-xl p-4">
          <dt className="text-[11px] text-slate-400">Connection Health</dt>
          <dd className="font-mono text-lg font-semibold text-emerald-400 tabular-nums mt-1">
            {isRealBackendOffline
              ? 'Disconnected'
              : pipeline.status === 'Running'
              ? 'Healthy'
              : pipeline.status}
          </dd>
          <div className="text-[11px] font-mono text-slate-400 tabular-nums mt-0.5">
            A/V {(primarySub?.avSyncDriftMs ?? 0) >= 0 ? `+${primarySub?.avSyncDriftMs ?? 0}` : primarySub?.avSyncDriftMs} ms · DHT media: {pipeline.holochainFrameCalls}
          </div>
        </div>
      </dl>

      {/* Main Two-Column Studio Workspace */}
      <div className="grid grid-cols-1 xl:grid-cols-12 gap-6 items-start">
        {/* LEFT COLUMN (7 cols): Capture Controls, Audio Meters, Quality & Stream Form */}
        <div className="xl:col-span-7 space-y-6">
          {/* Capture Sources, Local Preview & Audio Metering */}
          <section className="bg-[#121721] border border-white/10 rounded-xl p-5 space-y-5">
            <div className="flex flex-wrap items-center justify-between gap-3 pb-4 border-b border-white/10">
              <div className="flex items-center gap-3">
                <ChannelAvatar
                  profile={localChannel.profile}
                  size="sm"
                  liveRing={isLive}
                />
                <div>
                  <h2 className="font-display text-sm font-semibold text-white">
                    Capture Sources, Preview &amp; Audio Meters
                  </h2>
                  <p className="text-xs text-slate-400">
                    Camera, screen/window, microphone capture, and WebCodecs output.
                  </p>
                </div>
              </div>

              <button
                type="button"
                onClick={onOpenWorkbench}
                className="inline-flex items-center gap-1.5 text-xs text-blue-400 hover:text-blue-300 transition-colors whitespace-nowrap cursor-pointer"
              >
                <Wrench className="w-3.5 h-3.5" aria-hidden="true" />
                <span>Advanced Pipeline Workbench →</span>
              </button>
            </div>

            {/* Video & Audio Device Controls */}
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div
                role="group"
                aria-label="Broadcaster video capture source"
                className="inline-flex p-0.5 bg-[#0B0E14] border border-white/15 rounded-lg"
              >
                {(
                  [
                    { id: 'webcam', label: 'Camera' },
                    { id: 'screen', label: 'Screen / Window' },
                    { id: 'synthetic', label: 'Synthetic' },
                  ] as const
                ).map((opt) => (
                  <button
                    key={opt.id}
                    type="button"
                    disabled={mediaState.switchingSource}
                    onClick={() => onSelectCaptureSource(opt.id)}
                    aria-pressed={mediaState.sourceMode === opt.id}
                    className={`inline-flex items-center gap-1.5 px-2.5 py-1.5 text-xs font-medium rounded-md transition-colors whitespace-nowrap disabled:opacity-40 cursor-pointer ${
                      mediaState.sourceMode === opt.id
                        ? 'bg-blue-600 text-white'
                        : 'text-slate-400 hover:text-white'
                    }`}
                  >
                    {opt.id === 'webcam' ? (
                      <Camera className="w-3.5 h-3.5" aria-hidden="true" />
                    ) : opt.id === 'screen' ? (
                      <Monitor className="w-3.5 h-3.5" aria-hidden="true" />
                    ) : (
                      <Cpu className="w-3.5 h-3.5" aria-hidden="true" />
                    )}
                    <span>{opt.label}</span>
                  </button>
                ))}
              </div>

              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  onClick={() => onToggleMicrophone(!mediaState.micEnabled)}
                  aria-pressed={mediaState.micEnabled}
                  className={`inline-flex items-center gap-1.5 px-2.5 py-1.5 text-xs font-medium rounded-lg border transition-colors whitespace-nowrap cursor-pointer ${
                    mediaState.micEnabled
                      ? 'bg-emerald-500/15 text-emerald-300 border-emerald-500/35'
                      : 'bg-[#0B0E14] text-slate-300 border-white/15 hover:text-white'
                  }`}
                >
                  <Mic className="w-3.5 h-3.5" aria-hidden="true" />
                  <span>{mediaState.micEnabled ? 'Mic Connected' : 'Connect Mic'}</span>
                </button>

                <button
                  type="button"
                  onClick={() => onSetMicMuted(!mediaState.micMuted)}
                  aria-pressed={mediaState.micMuted}
                  data-testid="studio-mic-mute-btn"
                  className={`inline-flex items-center gap-1.5 px-2.5 py-1.5 text-xs font-medium rounded-lg border transition-colors whitespace-nowrap cursor-pointer ${
                    mediaState.micMuted
                      ? 'bg-red-500/15 text-red-300 border-red-500/35'
                      : 'bg-[#0B0E14] text-slate-300 border-white/15 hover:text-white'
                  }`}
                >
                  {mediaState.micMuted ? (
                    <MicOff className="w-3.5 h-3.5" aria-hidden="true" />
                  ) : (
                    <Volume2 className="w-3.5 h-3.5 text-emerald-400" aria-hidden="true" />
                  )}
                  <span>{mediaState.micMuted ? 'Mic Muted' : 'Mute Mic'}</span>
                </button>

                <button
                  type="button"
                  onClick={() => onSetCameraEnabled(!mediaState.cameraEnabled)}
                  aria-pressed={!mediaState.cameraEnabled}
                  data-testid="studio-cam-toggle-btn"
                  className={`inline-flex items-center gap-1.5 px-2.5 py-1.5 text-xs font-medium rounded-lg border transition-colors whitespace-nowrap cursor-pointer ${
                    !mediaState.cameraEnabled
                      ? 'bg-amber-500/15 text-amber-200 border-amber-500/35'
                      : 'bg-[#0B0E14] text-slate-300 border-white/15 hover:text-white'
                  }`}
                >
                  {mediaState.cameraEnabled ? (
                    <Camera className="w-3.5 h-3.5" aria-hidden="true" />
                  ) : (
                    <CameraOff className="w-3.5 h-3.5" aria-hidden="true" />
                  )}
                  <span>{mediaState.cameraEnabled ? 'Video On' : 'Video Paused'}</span>
                </button>
              </div>
            </div>

            {(mediaState.sourceError || mediaState.sourceNotice || mediaState.micError) && (
              <div
                role={mediaState.sourceError || mediaState.micError ? 'alert' : 'status'}
                className={`px-3.5 py-2.5 rounded-lg border flex items-start justify-between gap-2 text-xs ${
                  mediaState.sourceError || mediaState.micError
                    ? 'bg-amber-500/10 border-amber-500/30 text-amber-200'
                    : 'bg-blue-500/10 border-blue-500/30 text-blue-200'
                }`}
              >
                <div className="flex items-start gap-2 min-w-0">
                  <AlertTriangle className="w-4 h-4 shrink-0 mt-0.5" aria-hidden="true" />
                  <span>
                    {mediaState.sourceError ??
                      mediaState.micError ??
                      mediaState.sourceNotice}
                  </span>
                </div>
                <button
                  type="button"
                  onClick={onDismissMediaMessage}
                  aria-label="Dismiss capture notification"
                  className="p-0.5 rounded hover:bg-white/10 shrink-0 cursor-pointer"
                >
                  <X className="w-3.5 h-3.5" aria-hidden="true" />
                </button>
              </div>
            )}

            {/* Local Preview + Audio Input/Output Meters + Quality Ladder */}
            <div className="grid grid-cols-1 md:grid-cols-12 gap-5 items-center">
              <div className="md:col-span-5 space-y-2">
                <div className="relative">
                  <PublisherPreviewSurface
                    controller={mediaController}
                    sourceMode={mediaState.sourceMode}
                    fallbackFrameIndex={
                      pipeline.capturedFrames > 0 ? pipeline.capturedFrames - 1 : 0
                    }
                    ended={pipeline.status === 'Finished'}
                    errored={pipeline.status === 'Aborted'}
                    width={240}
                    height={135}
                    darkBorder
                    testId="studio-publisher-preview"
                  />
                  {!mediaState.cameraEnabled && (
                    <div className="absolute inset-0 bg-slate-950/85 flex items-center justify-center rounded-lg text-xs font-mono text-amber-300">
                      Video track muted locally
                    </div>
                  )}
                </div>
                <div className="flex items-center justify-between text-[11px] font-mono text-slate-400 tabular-nums">
                  <span>
                    {mediaState.captureWidth}×{mediaState.captureHeight} · {pipeline.config.fps} fps
                  </span>
                  <span>{renditionSpec.targetBitrateKbps} kbps</span>
                </div>
              </div>

              <div className="md:col-span-7 space-y-3.5">
                {/* Input Audio Level Meter */}
                <div className="space-y-1.5">
                  <div className="flex items-center justify-between text-xs">
                    <span className="text-slate-300 font-medium">
                      Audio Input Meter ({mediaState.micLabel ?? 'Opus Source'})
                    </span>
                    <span className="font-mono text-[11px] text-slate-400 tabular-nums">
                      {mediaState.micLevel}% ·{' '}
                      <span
                        className={
                          mediaState.micLevelProvenance === 'measured'
                            ? 'text-emerald-400'
                            : mediaState.micLevelProvenance === 'simulated'
                            ? 'text-blue-400'
                            : 'text-slate-500'
                        }
                      >
                        {mediaState.micLevelProvenance}
                      </span>
                    </span>
                  </div>
                  <div
                    role="progressbar"
                    aria-label="Microphone audio input level"
                    aria-valuenow={mediaState.micLevel}
                    aria-valuemin={0}
                    aria-valuemax={100}
                    className="h-2.5 w-full rounded-full bg-[#0B0E14] border border-white/10 overflow-hidden"
                  >
                    <div
                      className="h-full bg-gradient-to-r from-emerald-500 via-blue-500 to-amber-400 transition-all duration-150"
                      style={{ width: `${mediaState.micLevel}%` }}
                    />
                  </div>
                </div>

                {/* Output Audio Level Meter */}
                <div className="space-y-1.5">
                  <div className="flex items-center justify-between text-xs">
                    <span className="text-slate-300 font-medium">
                      Opus Track Output (QUIC Priority 0)
                    </span>
                    <span className="font-mono text-[11px] text-slate-400 tabular-nums">
                      {outputLevel}% · {pipeline.publishedAudioFrames} frames
                    </span>
                  </div>
                  <div
                    role="progressbar"
                    aria-label="Opus audio output level"
                    aria-valuenow={outputLevel}
                    aria-valuemin={0}
                    aria-valuemax={100}
                    className="h-2.5 w-full rounded-full bg-[#0B0E14] border border-white/10 overflow-hidden"
                  >
                    <div
                      className="h-full bg-emerald-500 transition-all duration-150"
                      style={{ width: `${outputLevel}%` }}
                    />
                  </div>
                </div>

                {/* Stream Quality Settings */}
                <div className="pt-2 border-t border-white/10 flex flex-wrap items-center justify-between gap-2">
                  <label
                    htmlFor="studio-quality-select"
                    className="inline-flex items-center gap-1.5 text-xs font-medium text-slate-300"
                  >
                    <SlidersHorizontal className="w-3.5 h-3.5 text-slate-400" aria-hidden="true" />
                    <span>Stream Quality Target</span>
                  </label>
                  <select
                    id="studio-quality-select"
                    value={activeQuality}
                    onChange={(e) =>
                      handleQualityChange(e.target.value as QualityOption)
                    }
                    className="px-2.5 py-1.5 text-xs font-mono bg-[#0B0E14] border border-white/15 rounded-lg text-slate-200 focus:outline-none focus:ring-2 focus:ring-blue-500 cursor-pointer"
                  >
                    <option value="auto">
                      Auto ABR ({pipeline.activeRendition.replace('video-', '')})
                    </option>
                    <option value="video-720p">720p · 1800 kbps (High)</option>
                    <option value="video-360p">360p · 650 kbps (Medium)</option>
                    <option value="video-180p">180p · 220 kbps (Low-BW)</option>
                  </select>
                </div>
              </div>
            </div>
          </section>

          {/* Stream Metadata, Description & CapGrant Policy Form */}
          <section className="bg-[#121721] border border-white/10 rounded-xl p-5">
            <h2 className="font-display text-base font-semibold text-white mb-4">
              Broadcast Metadata &amp; Access Policy
            </h2>

            <form onSubmit={handleSaveMetadata} noValidate className="space-y-4">
              <div>
                <label
                  htmlFor="studio-stream-title"
                  className="block text-xs font-medium text-slate-300 mb-1.5"
                >
                  Stream Title
                </label>
                <input
                  id="studio-stream-title"
                  type="text"
                  value={titleDraft}
                  onChange={(e) => setTitleDraft(e.target.value)}
                  aria-invalid={Boolean(formErrors.title)}
                  className="w-full px-3 py-2 text-sm bg-[#0B0E14] border border-white/15 rounded-lg text-white focus:outline-none focus:ring-2 focus:ring-blue-500"
                />
                {formErrors.title && (
                  <p className="text-xs text-red-400 mt-1" role="alert">
                    {formErrors.title}
                  </p>
                )}
              </div>

              <div>
                <label
                  htmlFor="studio-stream-description"
                  className="block text-xs font-medium text-slate-300 mb-1.5"
                >
                  Stream Description
                </label>
                <textarea
                  id="studio-stream-description"
                  rows={2}
                  value={descDraft}
                  onChange={(e) => setDescDraft(e.target.value)}
                  placeholder="Describe what viewers can expect in this broadcast..."
                  className="w-full px-3 py-2 text-xs bg-[#0B0E14] border border-white/15 rounded-lg text-white placeholder:text-slate-500 focus:outline-none focus:ring-2 focus:ring-blue-500 resize-none"
                />
                {formErrors.description && (
                  <p className="text-xs text-red-400 mt-1" role="alert">
                    {formErrors.description}
                  </p>
                )}
              </div>

              <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                <div>
                  <label
                    htmlFor="studio-stream-category"
                    className="block text-xs font-medium text-slate-300 mb-1.5"
                  >
                    Category
                  </label>
                  <select
                    id="studio-stream-category"
                    value={categoryDraft}
                    onChange={(e) =>
                      setCategoryDraft(
                        e.target.value as Exclude<StreamCategory, 'All'>
                      )
                    }
                    className="w-full px-3 py-2 text-sm bg-[#0B0E14] border border-white/15 rounded-lg text-white focus:outline-none focus:ring-2 focus:ring-blue-500"
                  >
                    {STREAM_CATEGORIES.filter((c) => c !== 'All').map((cat) => (
                      <option key={cat} value={cat}>
                        {cat}
                      </option>
                    ))}
                  </select>
                </div>

                <div>
                  <label
                    htmlFor="studio-stream-tags"
                    className="block text-xs font-medium text-slate-300 mb-1.5"
                  >
                    Tags (comma-separated, max 6)
                  </label>
                  <input
                    id="studio-stream-tags"
                    type="text"
                    value={tagsDraft}
                    onChange={(e) => setTagsDraft(e.target.value)}
                    aria-invalid={Boolean(formErrors.tags)}
                    className="w-full px-3 py-2 text-sm bg-[#0B0E14] border border-white/15 rounded-lg text-white focus:outline-none focus:ring-2 focus:ring-blue-500"
                  />
                  {formErrors.tags && (
                    <p className="text-xs text-red-400 mt-1" role="alert">
                      {formErrors.tags}
                    </p>
                  )}
                </div>
              </div>

              {/* Access Policy Toggle */}
              <div className="pt-2 border-t border-white/10 space-y-3">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <div>
                    <div className="text-xs font-medium text-slate-200">
                      Stream Access Policy (Holochain CapGrant Admission)
                    </div>
                    <p className="text-[11px] text-slate-400 mt-0.5">
                      Public broadcasts are open to all peers; Invite-Only requires backend-enforced capability admission.
                    </p>
                  </div>

                  <div
                    role="group"
                    aria-label="Stream access policy"
                    className="inline-flex p-0.5 bg-[#0B0E14] border border-white/15 rounded-lg"
                  >
                    {(['Public', 'Invite-Only'] as StreamAccessPolicy[]).map(
                      (pol) => (
                        <button
                          key={pol}
                          type="button"
                          onClick={() => setPolicyDraft(pol)}
                          aria-pressed={policyDraft === pol}
                          className={`px-3 py-1.5 text-xs font-medium rounded-md transition-colors whitespace-nowrap cursor-pointer ${
                            policyDraft === pol
                              ? 'bg-blue-600 text-white'
                              : 'text-slate-400 hover:text-white'
                          }`}
                        >
                          {pol}
                        </button>
                      )
                    )}
                  </div>
                </div>

                {policyDraft === 'Invite-Only' && (
                  <div className="p-3.5 rounded-lg bg-[#0B0E14] border border-amber-500/30 space-y-2.5">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <span className="inline-flex items-center gap-1.5 text-xs font-medium text-amber-300">
                        <Lock className="w-3.5 h-3.5" aria-hidden="true" />
                        <span>
                          Invite-Only CapGrant ({backendMode === 'simulation' ? 'Simulated Test Token' : 'Server-Issued Only'})
                        </span>
                      </span>
                      <div className="flex items-center gap-1.5">
                        {(['Transferable', 'Assigned'] as CapGrantType[]).map(
                          (mode) => (
                            <button
                              key={mode}
                              type="button"
                              onClick={() => setGrantDraft(mode)}
                              aria-pressed={grantDraft === mode}
                              className={`px-2 py-0.5 text-[11px] font-mono rounded border transition-colors cursor-pointer ${
                                grantDraft === mode
                                  ? 'bg-amber-500/20 text-amber-200 border-amber-400/40'
                                  : 'text-slate-400 border-white/10 hover:text-white'
                              }`}
                            >
                              {mode}
                            </button>
                          )
                        )}
                      </div>
                    </div>
                    {backendMode === 'simulation' ? (
                      <div className="flex items-center justify-between gap-2 bg-[#121721] border border-white/10 rounded px-3 py-2">
                        <code className="font-mono text-xs text-slate-200 truncate">
                          {localChannel.capSecret}
                        </code>
                        <button
                          type="button"
                          onClick={handleCopySecret}
                          className="inline-flex items-center gap-1 text-xs text-blue-400 hover:text-blue-300 whitespace-nowrap shrink-0 cursor-pointer"
                        >
                          {copiedSecret ? (
                            <Check className="w-3.5 h-3.5 text-emerald-400" aria-hidden="true" />
                          ) : (
                            <Copy className="w-3.5 h-3.5" aria-hidden="true" />
                          )}
                          <span>{copiedSecret ? 'Copied' : 'Copy'}</span>
                        </button>
                      </div>
                    ) : (
                      <p className="text-[11px] text-slate-400">
                        In Real Backend mode, capability secrets are minted and verified solely by the Holochain conductor/gateway — never embedded in frontend code.
                      </p>
                    )}
                  </div>
                )}
              </div>

              <div className="flex items-center justify-between pt-2">
                <span className="text-xs text-emerald-400" aria-live="polite">
                  {savedNotice ? 'Broadcast metadata updated.' : ''}
                </span>
                <button
                  type="submit"
                  className="px-4 py-2 text-xs font-medium text-white bg-blue-600 hover:bg-blue-500 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
                >
                  Save Stream Settings
                </button>
              </div>
            </form>
          </section>

          {/* Embedded Studio Live Chat + Temporary Live-Session Moderation */}
          <section className="bg-[#121721] border border-white/10 rounded-xl p-5 space-y-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div>
                <h2 className="font-display text-base font-semibold text-white flex items-center gap-2">
                  <MessageSquare className="w-4 h-4 text-blue-400" aria-hidden="true" />
                  <span>Studio Live Chat &amp; Session Controls</span>
                </h2>
                <p className="text-xs text-slate-400 mt-0.5">
                  Temporary live-session moderation (slow mode, message deletion, timeouts) stays off the DHT. Backend supplies authenticated enforcement.
                </p>
              </div>
              <div className="flex items-center gap-2">
                <label htmlFor="studio-slow-mode" className="text-xs text-slate-300">
                  Slow Mode:
                </label>
                <select
                  id="studio-slow-mode"
                  value={slowModeSeconds}
                  onChange={(e) =>
                    onSetSlowMode(localChannel.agentPubKey, Number(e.target.value))
                  }
                  className="px-2.5 py-1 text-xs font-mono bg-[#0B0E14] border border-white/15 rounded-lg text-slate-200 focus:outline-none focus:ring-2 focus:ring-blue-500 cursor-pointer"
                >
                  <option value={0}>Off</option>
                  <option value={5}>5s</option>
                  <option value={15}>15s</option>
                  <option value={30}>30s</option>
                  <option value={60}>60s</option>
                </select>
              </div>
            </div>

            <div className="space-y-2 max-h-56 overflow-y-auto bg-[#0B0E14] border border-white/10 rounded-lg p-3">
              {messages.length === 0 ? (
                <p className="text-xs text-slate-500">No messages in this live session yet.</p>
              ) : (
                messages.slice(-12).map((msg) => (
                  <div
                    key={msg.id}
                    className="flex items-start justify-between gap-2 text-xs pb-2 border-b border-white/5 last:border-b-0 last:pb-0"
                  >
                    <div className="min-w-0">
                      <span className="font-semibold text-slate-200">
                        @{msg.senderHandle}
                      </span>{' '}
                      {msg.deleted ? (
                        <span className="italic text-slate-500">
                          [deleted by @{msg.deletedByHandle ?? 'mod'}]
                        </span>
                      ) : (
                        <span className="text-slate-300 break-words">{msg.text}</span>
                      )}
                    </div>
                    {!msg.deleted && (
                      <button
                        type="button"
                        onClick={() =>
                          onModerationAction({
                            channelAgentKey: localChannel.agentPubKey,
                            action: 'delete_message',
                            messageId: msg.id,
                          })
                        }
                        aria-label={`Delete message from ${msg.senderHandle}`}
                        className="p-1 text-slate-400 hover:text-red-300 shrink-0 cursor-pointer"
                      >
                        <Trash2 className="w-3.5 h-3.5" aria-hidden="true" />
                      </button>
                    )}
                  </div>
                ))
              )}
            </div>

            <form onSubmit={handleStudioChatSubmit} className="flex items-center gap-2">
              <label htmlFor="studio-chat-input" className="sr-only">
                Send broadcaster chat message
              </label>
              <input
                id="studio-chat-input"
                type="text"
                value={studioChatInput}
                onChange={(e) => setStudioChatInput(e.target.value)}
                placeholder="Send message as broadcaster..."
                className="flex-1 min-w-0 px-3 py-2 text-xs bg-[#0B0E14] border border-white/15 rounded-lg text-white placeholder:text-slate-500 focus:outline-none focus:ring-2 focus:ring-blue-500"
              />
              <button
                type="submit"
                disabled={!studioChatInput.trim()}
                aria-label="Send studio chat message"
                className="px-3 py-2 rounded-lg bg-blue-600 hover:bg-blue-500 disabled:opacity-40 text-white text-xs font-medium inline-flex items-center gap-1.5 cursor-pointer"
              >
                <Send className="w-3.5 h-3.5" aria-hidden="true" />
                <span>Send</span>
              </button>
            </form>
          </section>
        </div>

        {/* RIGHT COLUMN (5 cols): Durable Policy Moderation, Channel Rules & Activity Log */}
        <div className="xl:col-span-5 space-y-6">
          {/* Durable Moderation Policy Panel */}
          <section className="bg-[#121721] border border-white/10 rounded-xl p-5 space-y-5">
            <div className="flex items-center justify-between gap-2">
              <div>
                <h2 className="font-display text-base font-semibold text-white">
                  Durable Moderation Policy
                </h2>
                <p className="text-xs text-slate-400 mt-0.5">
                  Holochain Social DNA · Persistent moderators, channel bans, and channel rules.
                </p>
              </div>
              <ShieldCheck className="w-5 h-5 text-emerald-400 shrink-0" aria-hidden="true" />
            </div>

            {/* Assign Moderator */}
            <div className="flex items-center gap-2">
              <label htmlFor="assign-mod-peer" className="sr-only">
                Select peer to assign as moderator
              </label>
              <select
                id="assign-mod-peer"
                value={selectedModPeer}
                onChange={(e) => setSelectedModPeer(e.target.value)}
                className="flex-1 min-w-0 px-3 py-2 text-xs font-mono bg-[#0B0E14] border border-white/15 rounded-lg text-slate-200 focus:outline-none focus:ring-2 focus:ring-blue-500"
              >
                {ASSIGNABLE_PEERS.map((p) => (
                  <option key={p.agentPubKey} value={p.agentPubKey}>
                    @{p.handle} ({p.agentPubKey.slice(0, 12)}…)
                  </option>
                ))}
              </select>
              <button
                type="button"
                onClick={handleAssignMod}
                className="inline-flex items-center gap-1.5 px-3 py-2 text-xs font-medium text-white bg-blue-600 hover:bg-blue-500 rounded-lg transition-colors whitespace-nowrap shrink-0 cursor-pointer"
              >
                <UserPlus className="w-3.5 h-3.5" aria-hidden="true" />
                <span>Assign Mod</span>
              </button>
            </div>

            {/* Assigned Moderators List */}
            <div className="space-y-2">
              <div className="text-xs font-medium text-slate-300">
                Assigned Moderators ({moderators.length})
              </div>
              {moderators.length === 0 ? (
                <p className="text-xs text-slate-500">No moderators assigned yet.</p>
              ) : (
                <ul className="divide-y divide-white/10 border border-white/10 rounded-lg bg-[#0B0E14]">
                  {moderators.map((mod) => (
                    <li
                      key={mod.agentPubKey}
                      className="px-3 py-2.5 flex items-center justify-between gap-2 text-xs"
                    >
                      <div className="min-w-0">
                        <div className="font-medium text-emerald-300 truncate">
                          @{mod.handle}
                        </div>
                        <div className="font-mono text-[11px] text-slate-500 truncate">
                          {mod.agentPubKey.slice(0, 20)}…
                        </div>
                      </div>
                      <button
                        type="button"
                        onClick={() =>
                          setModIntegrityResult(
                            onModerationAction({
                              channelAgentKey: localChannel.agentPubKey,
                              action: 'revoke_moderator',
                              targetAgentKey: mod.agentPubKey,
                              targetHandle: mod.handle,
                            })
                          )
                        }
                        className="inline-flex items-center gap-1 px-2.5 py-1 text-[11px] font-medium text-red-300 hover:text-red-200 bg-red-500/10 hover:bg-red-500/20 border border-red-500/25 rounded-md transition-colors whitespace-nowrap shrink-0 cursor-pointer"
                      >
                        <UserX className="w-3 h-3" aria-hidden="true" />
                        <span>Revoke</span>
                      </button>
                    </li>
                  ))}
                </ul>
              )}
            </div>

            {/* Active Bans & Temporary Timeouts */}
            <div className="space-y-2 pt-2 border-t border-white/10">
              <div className="text-xs font-medium text-slate-300">
                Active Bans (Durable) &amp; Timeouts (Session) ({bans.length})
              </div>
              {bans.length === 0 ? (
                <p className="text-xs text-slate-500">
                  No banned or timed-out peers.
                </p>
              ) : (
                <ul className="divide-y divide-white/10 border border-white/10 rounded-lg bg-[#0B0E14]">
                  {bans.map((rec) => (
                    <li
                      key={rec.id}
                      className="px-3 py-2.5 flex items-center justify-between gap-2 text-xs"
                    >
                      <div className="min-w-0">
                        <div className="font-medium text-red-300">
                          @{rec.targetHandle}{' '}
                          <span className="font-mono text-[10px] text-slate-400">
                            ({rec.kind === 'ban' ? 'Durable Ban' : 'Session Timeout'})
                          </span>
                        </div>
                        <div className="text-[11px] text-slate-400 truncate">
                          {rec.reason}
                        </div>
                      </div>
                      <button
                        type="button"
                        onClick={() =>
                          setModIntegrityResult(
                            onModerationAction({
                              channelAgentKey: localChannel.agentPubKey,
                              action: 'unban_user',
                              targetAgentKey: rec.targetAgentKey,
                              targetHandle: rec.targetHandle,
                            })
                          )
                        }
                        className="px-2.5 py-1 text-[11px] font-medium text-slate-200 bg-white/[0.06] hover:bg-white/[0.12] border border-white/10 rounded-md whitespace-nowrap shrink-0 cursor-pointer"
                      >
                        Unban / Lift
                      </button>
                    </li>
                  ))}
                </ul>
              )}
            </div>

            {/* Durable Channel Rules Quick Editor */}
            <div className="space-y-2 pt-2 border-t border-white/10">
              <label
                htmlFor="studio-channel-rules"
                className="block text-xs font-medium text-slate-300"
              >
                Durable Channel Rules (one per line)
              </label>
              <textarea
                id="studio-channel-rules"
                rows={3}
                value={rulesDraft}
                onChange={(e) => setRulesDraft(e.target.value)}
                className="w-full px-3 py-2 text-xs bg-[#0B0E14] border border-white/15 rounded-lg text-white focus:outline-none focus:ring-2 focus:ring-blue-500 resize-none"
              />
              <div className="flex items-center justify-between">
                <span className="text-[11px] text-emerald-400" aria-live="polite">
                  {rulesSaved ? 'Channel rules saved.' : ''}
                </span>
                <button
                  type="button"
                  onClick={handleSaveRules}
                  className="px-3 py-1.5 text-xs font-medium text-slate-200 bg-white/[0.06] hover:bg-white/[0.12] border border-white/10 rounded-lg cursor-pointer"
                >
                  Update Rules
                </button>
              </div>
            </div>

            {/* Integrity Check Test */}
            <div className="pt-2 border-t border-white/10 space-y-2.5">
              <button
                type="button"
                onClick={handleTestUnauthorizedModCommit}
                className="w-full inline-flex items-center justify-center gap-2 px-3 py-2 text-xs font-medium text-amber-200 bg-amber-500/10 hover:bg-amber-500/20 border border-amber-500/25 rounded-lg transition-colors cursor-pointer"
              >
                <ShieldAlert className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
                <span>Test Unauthorized Mod Commit (Simulated Integrity Check)</span>
              </button>

              {modIntegrityResult && (
                <div
                  role="status"
                  className={`p-3 rounded-lg border text-xs space-y-1 ${
                    modIntegrityResult.valid
                      ? 'bg-emerald-500/10 border-emerald-500/30 text-emerald-200'
                      : 'bg-red-500/10 border-red-500/30 text-red-200'
                  }`}
                >
                  <div className="font-mono font-semibold">
                    {modIntegrityResult.code}
                  </div>
                  <p className="opacity-90 leading-relaxed">
                    {modIntegrityResult.reason}
                  </p>
                </div>
              )}
            </div>
          </section>

          {/* Moderator Activity View (Durable Policy vs Temporary Live Session) */}
          <section className="bg-[#121721] border border-white/10 rounded-xl p-5 space-y-3">
            <div className="flex items-center justify-between">
              <h2 className="font-display text-sm font-semibold text-white">
                Moderator Activity Log
              </h2>
              <span className="font-mono text-[11px] text-slate-400">
                Durable vs. Session
              </span>
            </div>

            <div className="space-y-2 max-h-56 overflow-y-auto pr-1">
              {modActivity.length === 0 ? (
                <p className="text-xs text-slate-500">No moderation events recorded yet.</p>
              ) : (
                modActivity.slice(0, 10).map((ev) => (
                  <div
                    key={ev.id}
                    className="text-xs pb-2 border-b border-white/5 last:border-b-0 last:pb-0 space-y-0.5"
                  >
                    <div className="flex items-center justify-between gap-2 font-mono text-[11px]">
                      <span className="text-slate-200 font-semibold">
                        @{ev.actorHandle} · {ev.action}
                      </span>
                      <span
                        className={
                          ev.scope === 'durable_policy'
                            ? 'text-blue-400 shrink-0'
                            : 'text-emerald-400 shrink-0'
                        }
                      >
                        {ev.scope === 'durable_policy'
                          ? 'Durable Policy'
                          : 'Live Session'}
                      </span>
                    </div>
                    <p className="text-slate-400 leading-snug">{ev.detail}</p>
                  </div>
                ))
              )}
            </div>
          </section>
        </div>
      </div>
    </div>
  );
};
