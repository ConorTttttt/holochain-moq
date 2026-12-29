import React, { useEffect, useState } from 'react';
import {
  Activity,
  Ban,
  Camera,
  CameraOff,
  Check,
  ChevronDown,
  ChevronUp,
  Clock,
  ExternalLink,
  Lock,
  Mic,
  MicOff,
  Monitor,
  Radio,
  ShieldAlert,
  ShieldCheck,
  SlidersHorizontal,
  Square,
  User,
  UserCog,
  UserPlus,
  Wrench,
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
import {
  AccessBadge,
  LiveBadge,
  ProvenanceBadge,
} from './ui/StatusBadge';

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

export const BroadcasterStudioView: React.FC<BroadcasterStudioViewProps> = ({
  social,
  pipeline,
  mediaController,
  mediaState,
  onSelectCaptureSource,
  onToggleMicrophone,
  onSetMicMuted,
  onSetCameraEnabled,
  onDismissMediaMessage,
  onGoLiveToggle,
  onUpdateStreamConfig,
  onUpdatePipelineConfig,
  onModerationAction,
  onOpenWatchOwnChannel,
  onOpenOwnProfile,
  onOpenProfileModal,
  onOpenWorkbench,
}) => {
  const localChannel =
    social.channels.find((c) => c.isLocalBroadcaster) ?? social.channels[0];
  const isLive = localChannel.status === 'Active';

  const [titleDraft, setTitleDraft] = useState(localChannel.title);
  const [descriptionDraft, setDescriptionDraft] = useState(localChannel.description ?? '');
  const [categoryDraft, setCategoryDraft] = useState<Exclude<StreamCategory, 'All'>>(
    localChannel.category
  );
  const [tagsDraft, setTagsDraft] = useState(localChannel.tags.join(', '));
  const [accessDraft, setAccessDraft] = useState<StreamAccessPolicy>(
    localChannel.accessPolicy
  );
  const [capSecretDraft, setCapSecretDraft] = useState(localChannel.capSecret ?? '');
  const [formErrors, setFormErrors] = useState<Record<string, string>>({});
  const [savedConfig, setSavedConfig] = useState(false);
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const [modFeedback, setModFeedback] = useState<string | null>(null);
  const [, setNowTick] = useState(() => Date.now());

  useEffect(() => {
    if (!isLive) return;
    const id = window.setInterval(() => setNowTick(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [isLive]);

  const moderators = social.moderatorsByChannel[localChannel.agentPubKey] ?? [];
  const bans = social.bansByChannel[localChannel.agentPubKey] ?? [];

  const handleSaveStreamConfig = (e: React.FormEvent) => {
    e.preventDefault();
    const parsedTags = tagsDraft
      .split(',')
      .map((t) => t.trim().replace(/^#/, ''))
      .filter(Boolean);

    const validation = validateStreamFormInput({
      title: titleDraft,
      description: descriptionDraft,
      tagsRaw: tagsDraft,
    });

    if (!validation.valid) {
      setFormErrors(validation.errors);
      return;
    }

    setFormErrors({});
    onUpdateStreamConfig({
      title: titleDraft.trim(),
      description: descriptionDraft.trim(),
      category: categoryDraft,
      tags: parsedTags,
      accessPolicy: accessDraft,
      capGrantType: accessDraft === 'Invite-Only' ? 'Transferable' : 'Unrestricted',
      capSecret: capSecretDraft.trim() || undefined,
    });
    setSavedConfig(true);
    window.setTimeout(() => setSavedConfig(false), 1800);
  };

  const handleDurableMod = (
    action: 'assign_moderator' | 'revoke_moderator' | 'ban_user' | 'unban_user',
    targetAgentKey: string,
    targetHandle: string
  ) => {
    const res = onModerationAction({
      channelAgentKey: localChannel.agentPubKey,
      action,
      targetAgentKey,
      targetHandle,
    });
    setModFeedback(res.reason);
  };

  const micPercent = Math.min(100, Math.round(mediaState.micLevel * 100));

  return (
    <div className="space-y-6">
      {/* Studio Header Bar */}
      <header className="flex flex-col lg:flex-row lg:items-center justify-between gap-4 pb-5 border-b border-white/[0.08]">
        <div className="flex items-center gap-3.5 min-w-0">
          <ChannelAvatar
            displayName={localChannel.profile.displayName}
            avatarUrl={localChannel.profile.avatarUrl}
            size="lg"
          />
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h1 className="font-display text-2xl font-bold tracking-tight text-white">
                Broadcaster Studio
              </h1>
              {isLive ? (
                <LiveBadge label="ON AIR" size="md" />
              ) : (
                <span className="px-2.5 py-0.5 text-xs font-medium rounded-full bg-white/[0.06] text-slate-300 border border-white/10">
                  Standby
                </span>
              )}
              <AccessBadge isPrivate={localChannel.accessPolicy !== 'Public'} />
            </div>
            <p className="text-xs text-slate-400 mt-1 flex flex-wrap items-center gap-3 tabular-nums">
              <span>{localChannel.profile.displayName} ({localChannel.profile.handle})</span>
              <span className="inline-flex items-center gap-1">
                <Clock className="w-3.5 h-3.5" aria-hidden="true" />
                <span>
                  Duration: {isLive ? formatUptime(localChannel.startedAtMs) : '00:00'}
                </span>
              </span>
            </p>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2.5">
          <button
            type="button"
            onClick={onOpenWatchOwnChannel}
            className="min-h-[44px] px-4 rounded-xl text-xs font-medium text-slate-200 bg-white/[0.06] hover:bg-white/[0.12] border border-white/10 inline-flex items-center gap-1.5 transition-colors cursor-pointer"
          >
            <ExternalLink className="w-3.5 h-3.5" aria-hidden="true" />
            <span>View Watch Page</span>
          </button>
          <button
            type="button"
            onClick={onOpenProfileModal}
            className="min-h-[44px] px-4 rounded-xl text-xs font-medium text-slate-200 bg-white/[0.06] hover:bg-white/[0.12] border border-white/10 inline-flex items-center gap-1.5 transition-colors cursor-pointer"
          >
            <User className="w-3.5 h-3.5" aria-hidden="true" />
            <span>Edit Profile</span>
          </button>
          <button
            type="button"
            onClick={() => onGoLiveToggle(!isLive)}
            data-testid="studio-go-live-btn"
            className={`min-h-[44px] px-5 rounded-xl text-sm font-semibold inline-flex items-center gap-2 transition-colors cursor-pointer ${
              isLive
                ? 'bg-red-600 hover:bg-red-500 text-white'
                : 'bg-[#E11D48] hover:bg-[#BE123C] text-white'
            }`}
          >
            {isLive ? (
              <>
                <Square className="w-4 h-4 fill-current" aria-hidden="true" />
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
      </header>

      {/* Main Studio Workspace: Preview + Controls */}
      <div className="grid grid-cols-1 xl:grid-cols-12 gap-6">
        {/* Left 8 Cols: Large Broadcast Preview, Source Selector, Health & Audio */}
        <div className="xl:col-span-8 space-y-5">
          {/* 16:9 Broadcast Preview */}
          <section
            aria-label="Broadcast preview"
            className="rounded-2xl bg-black border border-white/[0.1] overflow-hidden shadow-lg"
          >
            <div className="relative aspect-video bg-black flex items-center justify-center overflow-hidden">
              <PublisherPreviewSurface
                controller={mediaController}
                sourceMode={mediaState.sourceMode}
                fallbackFrameIndex={pipeline.encodedFrames}
                ended={!isLive}
                width={960}
                height={540}
                darkBorder
              />
              <div className="absolute top-3 left-3 flex items-center gap-2">
                {isLive ? <LiveBadge label="ON AIR" size="md" /> : null}
                <span className="px-2.5 py-1 text-[11px] font-mono rounded-full bg-black/75 text-slate-200 border border-white/10">
                  {mediaState.codecLabel} · {mediaState.captureWidth}×{mediaState.captureHeight}
                </span>
              </div>
            </div>

            {/* Source Selection Toolbar */}
            <div className="p-3.5 bg-[#0E1016] border-t border-white/[0.08] flex flex-wrap items-center justify-between gap-3">
              <div
                role="group"
                aria-label="Video capture source"
                className="flex flex-wrap items-center gap-2"
              >
                {(
                  [
                    { id: 'synthetic', label: 'Synthetic Test', icon: Radio },
                    { id: 'webcam', label: 'Camera', icon: Camera },
                    { id: 'screen', label: 'Screen Share', icon: Monitor },
                  ] as const
                ).map(({ id, label, icon: Icon }) => {
                  const active = mediaState.sourceMode === id;
                  return (
                    <button
                      key={id}
                      type="button"
                      disabled={mediaState.switchingSource}
                      aria-pressed={active}
                      onClick={() => onSelectCaptureSource(id)}
                      className={`min-h-[44px] px-3.5 rounded-xl text-xs font-medium inline-flex items-center gap-2 transition-colors cursor-pointer disabled:opacity-50 ${
                        active
                          ? 'bg-blue-600 text-white'
                          : 'bg-white/[0.06] text-slate-200 hover:bg-white/[0.12]'
                      }`}
                    >
                      <Icon className="w-4 h-4" aria-hidden="true" />
                      <span>{label}</span>
                    </button>
                  );
                })}

                {mediaState.sourceMode === 'webcam' && (
                  <button
                    type="button"
                    onClick={() => onSetCameraEnabled(!mediaState.cameraEnabled)}
                    aria-pressed={!mediaState.cameraEnabled}
                    className="min-h-[44px] px-3 rounded-xl text-xs font-medium bg-white/[0.06] hover:bg-white/[0.12] text-slate-200 inline-flex items-center gap-1.5 cursor-pointer"
                  >
                    {mediaState.cameraEnabled ? (
                      <>
                        <CameraOff className="w-4 h-4" aria-hidden="true" />
                        <span>Hide Camera</span>
                      </>
                    ) : (
                      <>
                        <Camera className="w-4 h-4" aria-hidden="true" />
                        <span>Show Camera</span>
                      </>
                    )}
                  </button>
                )}
              </div>

              {mediaState.activeTrackLabel && (
                <span className="text-xs text-slate-400 truncate max-w-[240px]">
                  Active: {mediaState.activeTrackLabel}
                </span>
              )}
            </div>

            {(mediaState.sourceError || mediaState.sourceNotice) && (
              <div
                role="status"
                className={`px-4 py-2.5 text-xs flex items-center justify-between gap-3 border-t border-white/[0.08] ${
                  mediaState.sourceError
                    ? 'bg-red-500/12 text-red-200'
                    : 'bg-blue-500/12 text-blue-200'
                }`}
              >
                <span>{mediaState.sourceError ?? mediaState.sourceNotice}</span>
                <button
                  type="button"
                  onClick={onDismissMediaMessage}
                  className="text-xs underline cursor-pointer shrink-0"
                >
                  Dismiss
                </button>
              </div>
            )}
          </section>

          {/* Stream Health Strip */}
          <section
            aria-label="Stream health metrics"
            className="rounded-2xl bg-[#13161F] border border-white/[0.08] p-5 space-y-3"
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <h2 className="font-display text-sm font-semibold text-white flex items-center gap-2">
                <Activity className="w-4 h-4 text-emerald-400" aria-hidden="true" />
                <span>Stream Health</span>
              </h2>
              <ProvenanceBadge provenance="simulated" />
            </div>
            <div className="grid grid-cols-2 sm:grid-cols-4 gap-3 text-xs">
              <div className="p-3 rounded-xl bg-[#0A0B0F] border border-white/[0.06]">
                <span className="text-slate-400 block">Target Rendition</span>
                <span className="font-mono text-white font-semibold mt-0.5 block">
                  {VIDEO_RENDITIONS[pipeline.activeRendition]?.label ?? pipeline.activeRendition}
                </span>
              </div>
              <div className="p-3 rounded-xl bg-[#0A0B0F] border border-white/[0.06]">
                <span className="text-slate-400 block">Frame Rate</span>
                <span className="font-mono text-white font-semibold mt-0.5 block tabular-nums">
                  {pipeline.config.fps} fps
                </span>
              </div>
              <div className="p-3 rounded-xl bg-[#0A0B0F] border border-white/[0.06]">
                <span className="text-slate-400 block">Published Objects</span>
                <span className="font-mono text-white font-semibold mt-0.5 block tabular-nums">
                  {pipeline.encodedFrames.toLocaleString()}
                </span>
              </div>
              <div className="p-3 rounded-xl bg-[#0A0B0F] border border-white/[0.06]">
                <span className="text-slate-400 block">Keyframes</span>
                <span className="font-mono text-white font-semibold mt-0.5 block tabular-nums">
                  {(pipeline.periodicKeyframes + pipeline.forcedKeyframes).toLocaleString()}
                </span>
              </div>
            </div>
          </section>

          {/* Audio & Microphone Monitoring (Explicitly browser-local vs network delivery) */}
          <section
            aria-label="Browser-local microphone monitoring"
            className="rounded-2xl bg-[#13161F] border border-white/[0.08] p-5 space-y-4"
          >
            <div className="flex flex-wrap items-start justify-between gap-3">
              <div>
                <h2 className="font-display text-sm font-semibold text-white flex items-center gap-2">
                  <Mic className="w-4 h-4 text-blue-400" aria-hidden="true" />
                  <span>Microphone Input Monitor</span>
                </h2>
                <p className="text-xs text-slate-300 mt-1 leading-relaxed">
                  <strong>Browser-local monitoring only:</strong> measures local Web Audio API input level for studio setup. Network Opus audio delivery is not yet wired into the React browser bridge.
                </p>
              </div>
              <ProvenanceBadge
                provenance={
                  mediaState.micLevelProvenance === 'measured' ? 'measured' : 'unavailable'
                }
              />
            </div>

            <div className="flex flex-wrap items-center gap-3">
              <button
                type="button"
                onClick={() => onToggleMicrophone(!mediaState.micEnabled)}
                aria-pressed={mediaState.micEnabled}
                className={`min-h-[44px] px-4 rounded-xl text-xs font-semibold inline-flex items-center gap-2 transition-colors cursor-pointer ${
                  mediaState.micEnabled
                    ? 'bg-emerald-600 hover:bg-emerald-500 text-white'
                    : 'bg-white/[0.07] hover:bg-white/[0.12] text-slate-100 border border-white/12'
                }`}
              >
                {mediaState.micEnabled ? (
                  <>
                    <Mic className="w-4 h-4" aria-hidden="true" />
                    <span>Disable Local Mic Monitor</span>
                  </>
                ) : (
                  <>
                    <MicOff className="w-4 h-4" aria-hidden="true" />
                    <span>Enable Local Mic Monitor</span>
                  </>
                )}
              </button>

              {mediaState.micEnabled && (
                <button
                  type="button"
                  onClick={() => onSetMicMuted(!mediaState.micMuted)}
                  aria-pressed={mediaState.micMuted}
                  className="min-h-[44px] px-4 rounded-xl text-xs font-medium bg-white/[0.06] hover:bg-white/[0.12] text-slate-200 border border-white/10 cursor-pointer"
                >
                  {mediaState.micMuted ? 'Unmute Monitor' : 'Mute Monitor'}
                </button>
              )}

              <div className="flex-1 min-w-[160px] space-y-1">
                <div className="flex items-center justify-between text-[11px] text-slate-400 tabular-nums">
                  <span>{mediaState.micLabel ?? 'No local microphone active'}</span>
                  <span>{mediaState.micEnabled ? `${micPercent}%` : 'Off'}</span>
                </div>
                <div
                  role="meter"
                  aria-label="Local microphone input level"
                  aria-valuemin={0}
                  aria-valuemax={100}
                  aria-valuenow={mediaState.micEnabled ? micPercent : 0}
                  className="h-2 rounded-full bg-[#0A0B0F] overflow-hidden border border-white/[0.08]"
                >
                  <div
                    className="h-full bg-emerald-400 transition-all duration-100"
                    style={{ width: `${mediaState.micEnabled ? micPercent : 0}%` }}
                  />
                </div>
              </div>
            </div>

            {mediaState.micError && (
              <p role="alert" className="text-xs text-red-300">
                {mediaState.micError}
              </p>
            )}
          </section>
        </div>

        {/* Right 4 Cols: Broadcast Metadata, Access, Durable Moderation & Advanced */}
        <div className="xl:col-span-4 space-y-5">
          {/* Stream Metadata & Access Form */}
          <form
            onSubmit={handleSaveStreamConfig}
            noValidate
            className="rounded-2xl bg-[#13161F] border border-white/[0.08] p-5 space-y-4"
          >
            <h2 className="font-display text-base font-semibold text-white">
              Broadcast Details
            </h2>

            <div className="space-y-1.5">
              <label htmlFor="studio-title" className="block text-xs font-medium text-slate-200">
                Stream Title
              </label>
              <input
                id="studio-title"
                type="text"
                value={titleDraft}
                onChange={(e) => setTitleDraft(e.target.value)}
                aria-invalid={Boolean(formErrors.title)}
                className="w-full min-h-[44px] px-3.5 text-sm rounded-xl bg-[#0A0B0F] border border-white/[0.14] text-white"
              />
              {formErrors.title && (
                <p className="text-xs text-red-300">{formErrors.title}</p>
              )}
            </div>

            <div className="space-y-1.5">
              <label htmlFor="studio-category" className="block text-xs font-medium text-slate-200">
                Category
              </label>
              <select
                id="studio-category"
                value={categoryDraft}
                onChange={(e) =>
                  setCategoryDraft(e.target.value as Exclude<StreamCategory, 'All'>)
                }
                className="w-full min-h-[44px] px-3 text-sm rounded-xl bg-[#0A0B0F] border border-white/[0.14] text-white"
              >
                {STREAM_CATEGORIES.filter((c) => c !== 'All').map((cat) => (
                  <option key={cat} value={cat}>
                    {cat}
                  </option>
                ))}
              </select>
            </div>

            <div className="space-y-1.5">
              <label htmlFor="studio-desc" className="block text-xs font-medium text-slate-200">
                Description
              </label>
              <textarea
                id="studio-desc"
                rows={2}
                value={descriptionDraft}
                onChange={(e) => setDescriptionDraft(e.target.value)}
                className="w-full p-3 text-sm rounded-xl bg-[#0A0B0F] border border-white/[0.14] text-white"
              />
            </div>

            <div className="space-y-1.5">
              <label htmlFor="studio-tags" className="block text-xs font-medium text-slate-200">
                Tags (comma-separated)
              </label>
              <input
                id="studio-tags"
                type="text"
                value={tagsDraft}
                onChange={(e) => setTagsDraft(e.target.value)}
                className="w-full min-h-[44px] px-3.5 text-sm rounded-xl bg-[#0A0B0F] border border-white/[0.14] text-white"
              />
            </div>

            <div className="space-y-2 pt-2 border-t border-white/[0.08]">
              <span className="block text-xs font-medium text-slate-200">
                Stream Access Policy
              </span>
              <div className="grid grid-cols-2 gap-2">
                <button
                  type="button"
                  onClick={() => setAccessDraft('Public')}
                  aria-pressed={accessDraft === 'Public'}
                  className={`min-h-[44px] px-3 rounded-xl text-xs font-medium border transition-colors cursor-pointer ${
                    accessDraft === 'Public'
                      ? 'bg-blue-600/20 border-blue-500 text-white'
                      : 'bg-[#0A0B0F] border-white/[0.1] text-slate-300'
                  }`}
                >
                  Public
                </button>
                <button
                  type="button"
                  onClick={() => setAccessDraft('Invite-Only')}
                  aria-pressed={accessDraft === 'Invite-Only'}
                  className={`min-h-[44px] px-3 rounded-xl text-xs font-medium border inline-flex items-center justify-center gap-1.5 transition-colors cursor-pointer ${
                    accessDraft === 'Invite-Only'
                      ? 'bg-amber-500/20 border-amber-500 text-amber-100'
                      : 'bg-[#0A0B0F] border-white/[0.1] text-slate-300'
                  }`}
                >
                  <Lock className="w-3.5 h-3.5" aria-hidden="true" />
                  <span>Invite-only</span>
                </button>
              </div>

              {accessDraft === 'Invite-Only' && (
                <div className="space-y-1.5 pt-1">
                  <label
                    htmlFor="studio-cap-secret"
                    className="block text-xs text-slate-300"
                  >
                    Admission Secret
                  </label>
                  <input
                    id="studio-cap-secret"
                    type="text"
                    value={capSecretDraft}
                    onChange={(e) => setCapSecretDraft(e.target.value)}
                    placeholder="Enter admission capability secret"
                    className="w-full min-h-[40px] px-3 text-xs font-mono rounded-xl bg-[#0A0B0F] border border-white/[0.14] text-white"
                  />
                  {formErrors.capSecret && (
                    <p className="text-xs text-red-300">{formErrors.capSecret}</p>
                  )}
                </div>
              )}
            </div>

            <button
              type="submit"
              className="w-full min-h-[44px] rounded-xl text-sm font-semibold bg-blue-600 hover:bg-blue-500 text-white inline-flex items-center justify-center gap-2 transition-colors cursor-pointer"
            >
              {savedConfig ? (
                <>
                  <Check className="w-4 h-4" aria-hidden="true" />
                  <span>Broadcast Details Saved</span>
                </>
              ) : (
                <span>Save Broadcast Details</span>
              )}
            </button>
          </form>

          {/* Durable Channel Moderation (Strictly durable policy — no unsupported timeouts) */}
          <section
            aria-label="Durable channel moderation"
            className="rounded-2xl bg-[#13161F] border border-white/[0.08] p-5 space-y-4"
          >
            <div className="space-y-1">
              <h2 className="font-display text-base font-semibold text-white flex items-center gap-2">
                <ShieldCheck className="w-4 h-4 text-emerald-400" aria-hidden="true" />
                <span>Durable Moderation Policy</span>
              </h2>
              <p className="text-xs text-slate-400 leading-relaxed">
                Broadcaster-owned moderator assignments and bans stored in <code className="font-mono text-slate-300">moq_social</code>. Temporary timeouts and live chat moderation are deferred to Phase 7.
              </p>
            </div>

            <div className="space-y-2">
              <p className="text-xs font-medium text-slate-200 flex items-center gap-1.5">
                <UserCog className="w-3.5 h-3.5 text-blue-400" aria-hidden="true" />
                <span>Moderators ({moderators.length})</span>
              </p>
              <div className="flex flex-wrap gap-2">
                {[
                  { key: BOB_AGENT_KEY, handle: '@bob_dev' },
                  { key: MAYA_AGENT_KEY, handle: '@maya_synth' },
                ].map((peer) => {
                  const isMod = moderators.some((m) => m.agentPubKey === peer.key);
                  return (
                    <button
                      key={peer.key}
                      type="button"
                      onClick={() =>
                        handleDurableMod(
                          isMod ? 'revoke_moderator' : 'assign_moderator',
                          peer.key,
                          peer.handle
                        )
                      }
                      className={`min-h-[36px] px-3 rounded-lg text-xs font-medium inline-flex items-center gap-1.5 border cursor-pointer ${
                        isMod
                          ? 'bg-blue-500/15 text-blue-200 border-blue-500/35'
                          : 'bg-[#0A0B0F] text-slate-300 border-white/10 hover:border-white/25'
                      }`}
                    >
                      <UserPlus className="w-3.5 h-3.5" aria-hidden="true" />
                      <span>{isMod ? `Revoke ${peer.handle}` : `Assign ${peer.handle}`}</span>
                    </button>
                  );
                })}
              </div>
            </div>

            <div className="space-y-2 pt-2 border-t border-white/[0.08]">
              <p className="text-xs font-medium text-slate-200 flex items-center gap-1.5">
                <Ban className="w-3.5 h-3.5 text-red-400" aria-hidden="true" />
                <span>Durable Bans ({bans.length})</span>
              </p>
              <div className="flex flex-wrap gap-2">
                {[
                  { key: MALLORY_AGENT_KEY, handle: '@mallory_peer' },
                  { key: DEVON_AGENT_KEY, handle: '@devon_3d' },
                ].map((peer) => {
                  const isBanned = bans.some((b) => b.targetAgentKey === peer.key);
                  return (
                    <button
                      key={peer.key}
                      type="button"
                      onClick={() =>
                        handleDurableMod(
                          isBanned ? 'unban_user' : 'ban_user',
                          peer.key,
                          peer.handle
                        )
                      }
                      className={`min-h-[36px] px-3 rounded-lg text-xs font-medium inline-flex items-center gap-1.5 border cursor-pointer ${
                        isBanned
                          ? 'bg-red-500/15 text-red-200 border-red-500/35'
                          : 'bg-[#0A0B0F] text-slate-300 border-white/10 hover:border-white/25'
                      }`}
                    >
                      <ShieldAlert className="w-3.5 h-3.5" aria-hidden="true" />
                      <span>{isBanned ? `Unban ${peer.handle}` : `Ban ${peer.handle}`}</span>
                    </button>
                  );
                })}
              </div>
            </div>

            {modFeedback && (
              <p role="status" className="text-xs text-slate-300 bg-[#0A0B0F] p-2.5 rounded-lg border border-white/[0.08]">
                {modFeedback}
              </p>
            )}
          </section>

          {/* Collapsible Advanced Settings */}
          <section className="rounded-2xl bg-[#13161F] border border-white/[0.08] overflow-hidden">
            <button
              type="button"
              onClick={() => setAdvancedOpen((p) => !p)}
              aria-expanded={advancedOpen}
              className="w-full min-h-[48px] px-5 py-3 flex items-center justify-between text-sm font-semibold text-white hover:bg-white/[0.04] transition-colors cursor-pointer"
            >
              <span className="inline-flex items-center gap-2">
                <SlidersHorizontal className="w-4 h-4 text-slate-400" aria-hidden="true" />
                <span>Advanced Encoder &amp; Transport</span>
              </span>
              {advancedOpen ? (
                <ChevronUp className="w-4 h-4 text-slate-400" aria-hidden="true" />
              ) : (
                <ChevronDown className="w-4 h-4 text-slate-400" aria-hidden="true" />
              )}
            </button>

            {advancedOpen && (
              <div className="px-5 pb-5 pt-2 border-t border-white/[0.08] space-y-4 text-xs">
                <label className="block space-y-1.5">
                  <span className="text-slate-300">Target Bitrate / Rendition</span>
                  <select
                    value={pipeline.config.bandwidthKbps}
                    onChange={(e) =>
                      onUpdatePipelineConfig({ bandwidthKbps: Number(e.target.value) })
                    }
                    className="w-full min-h-[40px] px-3 rounded-xl bg-[#0A0B0F] border border-white/[0.14] text-white"
                  >
                    {Object.values(VIDEO_RENDITIONS).map((r) => (
                      <option key={r.id} value={r.targetBitrateKbps}>
                        {r.label}
                      </option>
                    ))}
                  </select>
                </label>

                <div className="flex flex-wrap gap-2 pt-1">
                  <button
                    type="button"
                    onClick={onOpenOwnProfile}
                    className="min-h-[38px] px-3 rounded-lg bg-white/[0.06] hover:bg-white/[0.12] text-slate-200 cursor-pointer"
                  >
                    Open Channel Profile
                  </button>
                  <button
                    type="button"
                    onClick={onOpenWorkbench}
                    className="min-h-[38px] px-3 rounded-lg bg-white/[0.06] hover:bg-white/[0.12] text-slate-200 inline-flex items-center gap-1.5 cursor-pointer"
                  >
                    <Wrench className="w-3.5 h-3.5 text-blue-400" aria-hidden="true" />
                    <span>Developer Workbench</span>
                  </button>
                </div>
              </div>
            )}
          </section>
        </div>
      </div>
    </div>
  );
};
