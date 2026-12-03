import React, { useState } from 'react';
import {
  AlertTriangle,
  Camera,
  Check,
  Copy,
  Cpu,
  ExternalLink,
  Lock,
  Monitor,
  Radio,
  ShieldAlert,
  ShieldCheck,
  Square,
  UserCog,
  UserPlus,
  UserX,
  Wrench,
  X,
} from 'lucide-react';
import {
  BOB_AGENT_KEY,
  CapGrantType,
  MALLORY_AGENT_KEY,
  StreamAccessPolicy,
} from '../engine/controlPlane';
import { PipelineSnapshot, VIDEO_RENDITIONS } from '../engine/simulation';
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
} from '../engine/socialPlane';
import { ChannelAvatar } from './ChannelAvatar';
import { PublisherPreviewSurface } from './PublisherPreviewSurface';

interface BroadcasterStudioViewProps {
  social: SocialPlaneState;
  pipeline: PipelineSnapshot;
  mediaController: WebCodecsMediaController | null;
  mediaState: WebCodecsRuntimeState;
  onSelectCaptureSource: (mode: CaptureSourceMode) => void;
  onDismissMediaMessage: () => void;
  onGoLiveToggle: (goLive: boolean) => void;
  onUpdateStreamConfig: (patch: {
    title?: string;
    category?: Exclude<StreamCategory, 'All'>;
    tags?: string[];
    accessPolicy?: StreamAccessPolicy;
    capGrantType?: CapGrantType;
    capSecret?: string;
  }) => void;
  onModerationAction: (params: {
    channelAgentKey: string;
    action: ModerationActionKind;
    targetAgentKey?: string;
    targetHandle?: string;
    actorAgentKey?: string;
    actorHandle?: string;
    reason?: string;
  }) => { valid: boolean; code: string; reason: string };
  onOpenWatchOwnChannel: () => void;
  onOpenProfileModal: () => void;
  onOpenWorkbench: () => void;
}

const ASSIGNABLE_PEERS = [
  { agentPubKey: BOB_AGENT_KEY, handle: 'bob_verifier' },
  { agentPubKey: KAITO_AGENT_KEY, handle: 'kaito_dsp' },
  { agentPubKey: MAYA_AGENT_KEY, handle: 'maya_dht' },
  { agentPubKey: DEVON_AGENT_KEY, handle: 'devon_poly' },
];

export const BroadcasterStudioView: React.FC<BroadcasterStudioViewProps> = ({
  social,
  pipeline,
  mediaController,
  mediaState,
  onSelectCaptureSource,
  onDismissMediaMessage,
  onGoLiveToggle,
  onUpdateStreamConfig,
  onModerationAction,
  onOpenWatchOwnChannel,
  onOpenProfileModal,
  onOpenWorkbench,
}) => {
  const localChannel =
    social.channels.find((c) => c.isLocalBroadcaster) ?? social.channels[0];

  const [titleDraft, setTitleDraft] = useState(localChannel.title);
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
  const [savedNotice, setSavedNotice] = useState(false);
  const [copiedSecret, setCopiedSecret] = useState(false);
  const [selectedModPeer, setSelectedModPeer] = useState(KAITO_AGENT_KEY);
  const [modIntegrityResult, setModIntegrityResult] = useState<{
    valid: boolean;
    code: string;
    reason: string;
  } | null>(null);

  const isLive = localChannel.status === 'Active';
  const moderators = social.moderatorsByChannel[localChannel.agentPubKey] ?? [];
  const bans = social.bansByChannel[localChannel.agentPubKey] ?? [];
  const renditionSpec = VIDEO_RENDITIONS[pipeline.activeRendition];
  const primarySub = pipeline.subscribers[0];

  const handleSaveMetadata = (e: React.FormEvent) => {
    e.preventDefault();
    const parsedTags = tagsDraft
      .split(',')
      .map((t) => t.trim())
      .filter(Boolean)
      .slice(0, 5);
    onUpdateStreamConfig({
      title: titleDraft.trim() || localChannel.title,
      category: categoryDraft,
      tags: parsedTags.length > 0 ? parsedTags : localChannel.tags,
      accessPolicy: policyDraft,
      capGrantType: policyDraft === 'Public' ? 'Unrestricted' : grantDraft,
    });
    setSavedNotice(true);
    window.setTimeout(() => setSavedNotice(false), 1800);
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

  return (
    <div className="space-y-6">
      {/* Studio Page Header */}
      <section className="flex flex-col lg:flex-row lg:items-end justify-between gap-4 pb-5 border-b border-white/10">
        <div className="space-y-1.5 max-w-2xl">
          <p className="text-xs font-medium text-blue-400">
            Broadcaster Studio · Atomic Holochain StreamSession + MoqLivePublication
          </p>
          <h1 className="font-display text-2xl sm:text-3xl font-bold tracking-tight text-white text-balance">
            Broadcast Control & Moderation
          </h1>
          <p className="text-sm text-slate-400 leading-relaxed">
            Configure stream metadata, CapGrant access rules, and moderators on Holochain 0.7 while monitoring live AV1/Opus encoder health on the QUIC media plane.
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2.5 shrink-0">
          <button
            type="button"
            onClick={onOpenProfileModal}
            className="inline-flex items-center gap-2 px-3.5 py-2 text-xs font-medium text-slate-200 bg-[#121721] hover:bg-white/[0.08] border border-white/10 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
          >
            <UserCog className="w-3.5 h-3.5 text-slate-300" aria-hidden="true" />
            <span>Edit Channel Profile</span>
          </button>
          <button
            type="button"
            onClick={onOpenWatchOwnChannel}
            className="inline-flex items-center gap-2 px-3.5 py-2 text-xs font-medium text-slate-200 bg-[#121721] hover:bg-white/[0.08] border border-white/10 rounded-lg transition-colors whitespace-nowrap cursor-pointer"
          >
            <ExternalLink className="w-3.5 h-3.5 text-blue-400" aria-hidden="true" />
            <span>Open Watch Page</span>
          </button>
          <button
            type="button"
            onClick={() => onGoLiveToggle(!isLive)}
            data-testid="studio-go-live-btn"
            className={`inline-flex items-center gap-2 px-4 py-2 text-xs font-semibold rounded-lg transition-colors whitespace-nowrap shrink-0 cursor-pointer ${
              isLive
                ? 'bg-red-600 hover:bg-red-500 text-white'
                : 'bg-emerald-600 hover:bg-emerald-500 text-white'
            }`}
          >
            {isLive ? (
              <>
                <Square className="w-3.5 h-3.5 fill-current" aria-hidden="true" />
                <span>End Stream</span>
              </>
            ) : (
              <>
                <Radio className="w-4 h-4" aria-hidden="true" />
                <span>Go Live</span>
              </>
            )}
          </button>
        </div>
      </section>

      {/* Main Two-Column Studio Workspace */}
      <div className="grid grid-cols-1 xl:grid-cols-12 gap-6 items-start">
        {/* LEFT COLUMN (7 cols): Live Health, Preview & Stream Metadata Editor */}
        <div className="xl:col-span-7 space-y-6">
          {/* Atomic Status + Live Encoder Preview */}
          <section className="bg-[#121721] border border-white/10 rounded-xl p-5 space-y-5">
            <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3 pb-4 border-b border-white/10">
              <div className="flex items-center gap-3">
                <ChannelAvatar
                  profile={localChannel.profile}
                  size="sm"
                  liveRing={isLive}
                />
                <div>
                  <div className="text-sm font-semibold text-white">
                    {localChannel.profile.displayName}{' '}
                    <span className="text-xs font-normal text-slate-400">
                      @{localChannel.profile.handle}
                    </span>
                  </div>
                  <div className="text-xs font-mono text-slate-400">
                    StreamSession:{' '}
                    <span
                      data-testid="studio-stream-status"
                      className={
                        isLive
                          ? 'text-emerald-400 font-semibold'
                          : 'text-amber-300 font-semibold'
                      }
                    >
                      {localChannel.status}
                    </span>{' '}
                    · MoQ: {pipeline.status}
                  </div>
                </div>
              </div>

              <button
                type="button"
                onClick={onOpenWorkbench}
                className="inline-flex items-center gap-1.5 text-xs text-blue-400 hover:text-blue-300 transition-colors whitespace-nowrap cursor-pointer"
              >
                <Wrench className="w-3.5 h-3.5" aria-hidden="true" />
                <span>Tune ABR / Relay in Workbench →</span>
              </button>
            </div>

            {/* Capture Source Switcher in Studio */}
            <div className="flex flex-wrap items-center justify-between gap-3 pb-4 border-b border-white/10">
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-xs font-medium text-slate-300">
                  Video Source:
                </span>
                <div
                  role="group"
                  aria-label="Broadcaster studio video source"
                  className="inline-flex p-0.5 bg-[#0B0E14] border border-white/15 rounded-lg"
                >
                  {(
                    [
                      { id: 'webcam', label: 'Webcam' },
                      { id: 'screen', label: 'Screen Share' },
                      { id: 'synthetic', label: 'Synthetic' },
                    ] as const
                  ).map((opt) => (
                    <button
                      key={opt.id}
                      type="button"
                      disabled={!isLive || mediaState.switchingSource}
                      onClick={() => onSelectCaptureSource(opt.id)}
                      aria-pressed={mediaState.sourceMode === opt.id}
                      className={`inline-flex items-center gap-1.5 px-2.5 py-1 text-xs font-medium rounded-md transition-colors whitespace-nowrap disabled:opacity-40 cursor-pointer ${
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
              </div>
              <span className="font-mono text-xs text-slate-400 tabular-nums">
                WebCodecs:{' '}
                <strong className="text-blue-400">
                  {mediaState.activeCodec ?? 'fallback'}
                </strong>
              </span>
            </div>

            {(mediaState.sourceError || mediaState.sourceNotice) && (
              <div
                role={mediaState.sourceError ? 'alert' : 'status'}
                className={`px-3.5 py-2.5 rounded-lg border flex items-start justify-between gap-2 text-xs ${
                  mediaState.sourceError
                    ? 'bg-amber-500/10 border-amber-500/30 text-amber-200'
                    : 'bg-blue-500/10 border-blue-500/30 text-blue-200'
                }`}
              >
                <div className="flex items-start gap-2 min-w-0">
                  <AlertTriangle className="w-4 h-4 shrink-0 mt-0.5" aria-hidden="true" />
                  <span>{mediaState.sourceError ?? mediaState.sourceNotice}</span>
                </div>
                <button
                  type="button"
                  onClick={onDismissMediaMessage}
                  aria-label="Dismiss message"
                  className="p-0.5 rounded hover:bg-white/10 shrink-0 cursor-pointer"
                >
                  <X className="w-3.5 h-3.5" aria-hidden="true" />
                </button>
              </div>
            )}

            {/* Live Encoder & Pipeline Health Grid */}
            <div className="grid grid-cols-1 md:grid-cols-12 gap-5 items-center">
              <div className="md:col-span-5 flex items-center gap-3">
                <PublisherPreviewSurface
                  controller={mediaController}
                  sourceMode={mediaState.sourceMode}
                  fallbackFrameIndex={
                    pipeline.capturedFrames > 0 ? pipeline.capturedFrames - 1 : 0
                  }
                  ended={pipeline.status === 'Finished'}
                  errored={pipeline.status === 'Aborted'}
                  width={136}
                  height={84}
                  darkBorder
                  testId="studio-publisher-preview"
                />
                <div className="space-y-1 text-xs font-mono tabular-nums min-w-0">
                  <div className="text-white font-semibold truncate">
                    {pipeline.activeRendition}
                  </div>
                  <div className="text-slate-400">
                    {renditionSpec.targetBitrateKbps} kbps (Q
                    {renditionSpec.quantizer})
                  </div>
                  <div className="text-emerald-400">
                    Opus prio 0 · {pipeline.publishedAudioFrames}f
                  </div>
                </div>
              </div>

              <dl className="md:col-span-7 grid grid-cols-2 sm:grid-cols-4 gap-3">
                <div className="bg-[#0B0E14] border border-white/10 rounded-lg p-3">
                  <dt className="text-[11px] text-slate-400">Encoded AV1</dt>
                  <dd className="font-mono text-sm font-semibold text-white tabular-nums mt-0.5">
                    {pipeline.encodedFrames}
                  </dd>
                </div>
                <div className="bg-[#0B0E14] border border-white/10 rounded-lg p-3">
                  <dt className="text-[11px] text-slate-400">Forced Keys</dt>
                  <dd className="font-mono text-sm font-semibold text-blue-400 tabular-nums mt-0.5">
                    {pipeline.forcedKeyframes}
                  </dd>
                </div>
                <div className="bg-[#0B0E14] border border-white/10 rounded-lg p-3">
                  <dt className="text-[11px] text-slate-400">A/V Sync Drift</dt>
                  <dd className="font-mono text-sm font-semibold text-emerald-400 tabular-nums mt-0.5">
                    {(primarySub?.avSyncDriftMs ?? 0) >= 0
                      ? `+${primarySub?.avSyncDriftMs ?? 0}`
                      : primarySub?.avSyncDriftMs}{' '}
                    ms
                  </dd>
                </div>
                <div className="bg-[#0B0E14] border border-white/10 rounded-lg p-3">
                  <dt className="text-[11px] text-slate-400">DHT Media Calls</dt>
                  <dd className="font-mono text-sm font-semibold text-emerald-400 tabular-nums mt-0.5">
                    {pipeline.holochainFrameCalls}
                  </dd>
                </div>
              </dl>
            </div>
          </section>

          {/* Stream Metadata & CapGrant Policy Form */}
          <section className="bg-[#121721] border border-white/10 rounded-xl p-5">
            <h2 className="font-display text-base font-semibold text-white mb-4">
              Stream Metadata & CapGrant Policy
            </h2>

            <form onSubmit={handleSaveMetadata} className="space-y-4">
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
                  className="w-full px-3 py-2 text-sm bg-[#0B0E14] border border-white/15 rounded-lg text-white focus:outline-none focus:ring-2 focus:ring-blue-500"
                />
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
                    Tags (comma-separated)
                  </label>
                  <input
                    id="studio-stream-tags"
                    type="text"
                    value={tagsDraft}
                    onChange={(e) => setTagsDraft(e.target.value)}
                    className="w-full px-3 py-2 text-sm bg-[#0B0E14] border border-white/15 rounded-lg text-white focus:outline-none focus:ring-2 focus:ring-blue-500"
                  />
                </div>
              </div>

              {/* Access Policy Toggle */}
              <div className="pt-2 border-t border-white/10 space-y-3">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <div>
                    <div className="text-xs font-medium text-slate-200">
                      Stream Access Policy (Holochain 0.7 CapGrant)
                    </div>
                    <p className="text-[11px] text-slate-400 mt-0.5">
                      Switch to Invite-Only to require a valid CapSecret on the Watch Page.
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
                        <span>Invite-Only CapGrant Secret</span>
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
                  </div>
                )}
              </div>

              <div className="flex items-center justify-between pt-2">
                <span className="text-xs text-emerald-400" aria-live="polite">
                  {savedNotice ? 'StreamSession metadata updated on Holochain DHT.' : ''}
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
        </div>

        {/* RIGHT COLUMN (5 cols): Moderator Management & Control Audit */}
        <div className="xl:col-span-5 space-y-6">
          {/* Moderator & Ban Panel */}
          <section className="bg-[#121721] border border-white/10 rounded-xl p-5 space-y-5">
            <div className="flex items-center justify-between gap-2">
              <div>
                <h2 className="font-display text-base font-semibold text-white">
                  Channel Moderators & Bans
                </h2>
                <p className="text-xs text-slate-400 mt-0.5">
                  Deterministic Holochain integrity validation enforces role ownership.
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

            {/* Active Bans & Timeouts */}
            <div className="space-y-2 pt-2 border-t border-white/10">
              <div className="text-xs font-medium text-slate-300">
                Active Bans & Timeouts ({bans.length})
              </div>
              {bans.length === 0 ? (
                <p className="text-xs text-slate-500">
                  No banned or timed-out peers. Ban or timeout a chatter from Watch Page chat to test signal drops.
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
                            ({rec.kind})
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
                        Lift
                      </button>
                    </li>
                  ))}
                </ul>
              )}
            </div>

            {/* Deterministic Integrity Zome Verification Button */}
            <div className="pt-2 border-t border-white/10 space-y-2.5">
              <button
                type="button"
                onClick={handleTestUnauthorizedModCommit}
                className="w-full inline-flex items-center justify-center gap-2 px-3 py-2 text-xs font-medium text-amber-200 bg-amber-500/10 hover:bg-amber-500/20 border border-amber-500/25 rounded-lg transition-colors cursor-pointer"
              >
                <ShieldAlert className="w-3.5 h-3.5 shrink-0" aria-hidden="true" />
                <span>Test Unauthorized Mod Commit (Integrity Zome)</span>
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

          {/* Control & Signal Audit Log */}
          <section className="bg-[#121721] border border-white/10 rounded-xl p-5 space-y-3">
            <div className="flex items-center justify-between">
              <h2 className="font-display text-sm font-semibold text-white">
                Holochain Control & Signal Trace
              </h2>
              <span className="font-mono text-[11px] text-slate-400 tabular-nums">
                {social.dhtChatWrites} DHT chat writes
              </span>
            </div>

            <div className="space-y-2 max-h-60 overflow-y-auto pr-1">
              {social.auditLog.slice(0, 8).map((ev) => (
                <div
                  key={ev.id}
                  className="text-xs pb-2 border-b border-white/5 last:border-b-0 last:pb-0 space-y-0.5"
                >
                  <div className="flex items-center justify-between gap-2 font-mono text-[11px]">
                    <span
                      className={
                        ev.plane === 'Integrity Zome' ||
                        ev.action.includes('Unauthorized') ||
                        ev.action.includes('Drop')
                          ? 'text-red-300 font-semibold'
                          : ev.plane === 'Remote Signal (Off-DHT)'
                          ? 'text-emerald-300 font-semibold'
                          : 'text-blue-300 font-semibold'
                      }
                    >
                      {ev.action}
                    </span>
                    <span className="text-slate-500 shrink-0">{ev.plane}</span>
                  </div>
                  <p className="text-slate-400 leading-snug">{ev.detail}</p>
                </div>
              ))}
            </div>
          </section>
        </div>
      </div>
    </div>
  );
};
