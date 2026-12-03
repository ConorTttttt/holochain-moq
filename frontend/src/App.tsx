/**
 * @license
 * SPDX-License-Identifier: Apache-2.0
 */

import { useCallback, useEffect, useRef, useState } from 'react';
import {
  LivePipelineEngine,
  MediaObject,
  PipelineSnapshot,
  PublisherConfig,
} from './engine/simulation';
import {
  ALICE_AGENT_KEY,
  CapGrantType,
  StreamAccessPolicy,
} from './engine/controlPlane';
import {
  ModerationActionKind,
  SocialPlaneState,
  StreamCategory,
  applyModerationAction,
  attemptWatchChannelUnlock,
  createInitialSocialPlaneState,
  expireStaleStreamHeartbeats,
  refreshDirectoryHeartbeats,
  sendRemoteChatSignal,
  setBroadcasterLiveStatus,
  toggleFollowChannel,
  updateBroadcasterStreamConfig,
  updateLocalChannelProfile,
} from './engine/socialPlane';
import { MEDIA_WIRE_VERSION, MediaObjectHeader } from './engine/wire';
import {
  CaptureSourceMode,
  WebCodecsMediaController,
  WebCodecsRuntimeState,
  isWebCodecsAvailable,
} from './engine/webcodecs';
import { ActiveTab, AppMode, AppView, TopBar } from './components/TopBar';
import { LivePipelineView } from './components/LivePipelineView';
import { DiscoveryTlsView } from './components/DiscoveryTlsView';
import { WireContractsView } from './components/WireContractsView';
import { PhasesDnaView } from './components/PhasesDnaView';
import { BrowseDirectoryView } from './components/BrowseDirectoryView';
import { WatchChannelView } from './components/WatchChannelView';
import { BroadcasterStudioView } from './components/BroadcasterStudioView';
import { ChannelProfileModal } from './components/ChannelProfileModal';
import { RealBackendPanel } from './components/RealBackendPanel';
import { RealBackendClient } from './api/realBackendClient';
import { BackendMode } from './api/types';

function createInitialEngine(): LivePipelineEngine {
  const engine = new LivePipelineEngine({
    fps: 12,
    keyframeInterval: 12,
    rawQueueCapacity: 4,
    queuePolicy: 'DropOldest',
    encoderOverload: false,
    hubMinIntervalMs: 500,
    sessionMinIntervalMs: 100,
    audioEnabled: true,
    topology: 'direct_quic',
    e2eEncrypted: true,
    bandwidthKbps: 2000,
    abrEnabled: true,
    autoReconnect: true,
  });
  // Only pre-warm with synthetic discrete ticks when WebCodecs is absent
  if (!isWebCodecsAvailable()) {
    for (let i = 0; i < 10; i++) {
      engine.step();
    }
  }
  return engine;
}

function getInitialRouteState(): {
  mode: AppMode;
  appView: AppView;
  channelKey: string;
} {
  if (typeof window !== 'undefined') {
    const match = window.location.pathname.match(/^\/channel\/([^/]+)/);
    if (match && match[1]) {
      return {
        mode: 'app',
        appView: 'watch',
        channelKey: decodeURIComponent(match[1]),
      };
    }
    if (window.location.pathname === '/studio') {
      return { mode: 'app', appView: 'studio', channelKey: ALICE_AGENT_KEY };
    }
    if (window.location.pathname === '/workbench') {
      return {
        mode: 'workbench',
        appView: 'browse',
        channelKey: ALICE_AGENT_KEY,
      };
    }
  }
  return { mode: 'app', appView: 'browse', channelKey: ALICE_AGENT_KEY };
}

export default function App() {
  const engineRef = useRef<LivePipelineEngine | null>(null);
  if (!engineRef.current) {
    engineRef.current = createInitialEngine();
  }

  const controllerRef = useRef<WebCodecsMediaController | null>(null);
  const [mediaController, setMediaController] =
    useState<WebCodecsMediaController | null>(null);

  const initialRoute = getInitialRouteState();
  const [mode, setMode] = useState<AppMode>(initialRoute.mode);
  const [backendMode, setBackendMode] = useState<BackendMode>(() => {
    if (typeof window !== 'undefined') {
      const params = new URLSearchParams(window.location.search);
      if (params.get('backend') === 'real') return 'real';
      if (params.get('backend') === 'simulation') return 'simulation';
    }
    return 'simulation';
  });
  const realClientRef = useRef<RealBackendClient | null>(null);
  if (!realClientRef.current) {
    realClientRef.current = new RealBackendClient();
  }
  const [appView, setAppView] = useState<AppView>(initialRoute.appView);
  const [selectedChannelKey, setSelectedChannelKey] = useState<string>(
    initialRoute.channelKey
  );
  const [profileModalOpen, setProfileModalOpen] = useState(false);

  const [activeTab, setActiveTab] = useState<ActiveTab>('pipeline');
  const [snapshot, setSnapshot] = useState<PipelineSnapshot>(() =>
    engineRef.current!.snapshot()
  );
  const [mediaState, setMediaState] = useState<WebCodecsRuntimeState>(() => ({
    supported: isWebCodecsAvailable(),
    sourceMode: 'synthetic',
    activeCodec: null,
    codecLabel: isWebCodecsAvailable()
      ? 'Negotiating...'
      : 'Fallback (No WebCodecs)',
    captureWidth: 320,
    captureHeight: 180,
    encodedRealChunks: 0,
    lastChunkBytes: 0,
    lastChunkType: null,
    hasActiveMediaTracks: false,
    activeTrackLabel: null,
    sourceError: null,
    sourceNotice: null,
    switchingSource: false,
  }));
  const [social, setSocial] = useState<SocialPlaneState>(() =>
    createInitialSocialPlaneState()
  );
  const socialRef = useRef<SocialPlaneState>(social);
  socialRef.current = social;
  const [wireSeedHeader, setWireSeedHeader] =
    useState<MediaObjectHeader | null>(null);

  const syncSnapshot = useCallback(() => {
    if (engineRef.current) {
      setSnapshot(engineRef.current.snapshot());
    }
    if (controllerRef.current) {
      setMediaState(controllerRef.current.getState());
    }
  }, []);

  // Initialize real WebCodecs capture + encode/decode controller once on mount
  useEffect(() => {
    const eng = engineRef.current;
    if (!eng) return;

    const ctrl = new WebCodecsMediaController(eng, () => {
      setSnapshot(eng.snapshot());
      setMediaState(ctrl.getState());
    });
    controllerRef.current = ctrl;
    setMediaController(ctrl);
    void ctrl.start();

    return () => {
      ctrl.dispose();
      controllerRef.current = null;
      setMediaController(null);
    };
  }, []);

  // Keep browser URL cleanly aligned with /channel/:agentPubKey, /studio, /workbench, or /
  useEffect(() => {
    if (typeof window === 'undefined') return;
    let targetPath = '/';
    if (mode === 'workbench') {
      targetPath = '/workbench';
    } else if (appView === 'watch') {
      targetPath = `/channel/${encodeURIComponent(selectedChannelKey)}`;
    } else if (appView === 'studio') {
      targetPath = '/studio';
    }
    if (window.location.pathname !== targetPath) {
      try {
        window.history.replaceState(null, '', targetPath);
      } catch {
        // Ignore history restrictions inside sandboxed iframes
      }
    }
  }, [mode, appView, selectedChannelKey]);

  const handleToggleMode = useCallback(() => {
    setMode((prev) => (prev === 'app' ? 'workbench' : 'app'));
  }, []);

  const handleOpenChannel = useCallback((agentPubKey: string) => {
    setSelectedChannelKey(agentPubKey);
    setMode('app');
    setAppView('watch');
  }, []);

  const handleSelectAppView = useCallback((view: AppView) => {
    setMode('app');
    setAppView(view);
  }, []);

  const handleSelectCaptureSource = useCallback(
    (sourceMode: CaptureSourceMode) => {
      void controllerRef.current?.setCaptureSource(sourceMode);
    },
    []
  );

  const handleDismissMediaMessage = useCallback(() => {
    controllerRef.current?.clearMessages();
  }, []);

  const handleTogglePause = useCallback(() => {
    const eng = engineRef.current;
    if (!eng) return;
    if (eng.status === 'Finished' || eng.status === 'Aborted') {
      eng.reset();
      if (!isWebCodecsAvailable()) {
        for (let i = 0; i < 6; i++) eng.step();
      }
      setSocial((prev) => setBroadcasterLiveStatus(prev, true));
    } else {
      eng.setPaused(eng.status === 'Running');
    }
    syncSnapshot();
  }, [syncSnapshot]);

  const handleStep = useCallback(() => {
    const eng = engineRef.current;
    if (!eng) return;
    eng.setPaused(true);
    if (controllerRef.current) {
      controllerRef.current.stepSingleFrame();
    } else {
      eng.step();
    }
    syncSnapshot();
  }, [syncSnapshot]);

  const handleReset = useCallback(() => {
    const eng = engineRef.current;
    if (!eng) return;
    eng.reset();
    if (!isWebCodecsAvailable()) {
      for (let i = 0; i < 10; i++) eng.step();
    }
    setSocial((prev) => setBroadcasterLiveStatus(prev, true));
    syncSnapshot();
  }, [syncSnapshot]);

  const handleGracefulFinish = useCallback(() => {
    controllerRef.current?.stopMediaTracks({
      keepSourceMode: false,
      notice: 'Stream ended gracefully; all active capture tracks were stopped.',
    });
    engineRef.current?.gracefulFinish();
    setSocial((prev) => setBroadcasterLiveStatus(prev, false));
    syncSnapshot();
  }, [syncSnapshot]);

  const handleAbortPublication = useCallback(() => {
    controllerRef.current?.stopMediaTracks({
      keepSourceMode: false,
      notice: 'Publication aborted; all active capture tracks were stopped.',
    });
    engineRef.current?.abortPublication();
    setSocial((prev) => setBroadcasterLiveStatus(prev, false));
    syncSnapshot();
  }, [syncSnapshot]);

  const handleStudioGoLiveToggle = useCallback(
    (goLive: boolean) => {
      const eng = engineRef.current;
      if (eng) {
        if (goLive) {
          eng.reset();
          if (!isWebCodecsAvailable()) {
            for (let i = 0; i < 8; i++) eng.step();
          }
        } else {
          // Stop all active MediaStreamTracks cleanly on End Stream
          controllerRef.current?.stopMediaTracks({
            keepSourceMode: false,
            notice: 'Stream ended; all camera/screen capture tracks were stopped.',
          });
          eng.gracefulFinish();
        }
        syncSnapshot();
      }
      setSocial((prev) => setBroadcasterLiveStatus(prev, goLive));
    },
    [syncSnapshot]
  );

  const handleJoinLateSubscriber = useCallback(() => {
    engineRef.current?.joinLateSubscriber();
    syncSnapshot();
  }, [syncSnapshot]);

  const handleInjectLoss = useCallback(
    (subscriberId: string, count: number) => {
      engineRef.current?.injectLoss(subscriberId, count);
      syncSnapshot();
    },
    [syncSnapshot]
  );

  const handleSimulateLinkDrop = useCallback(
    (subscriberId: string) => {
      engineRef.current?.simulateLinkDrop(subscriberId);
      syncSnapshot();
    },
    [syncSnapshot]
  );

  const handleToggleSlowMode = useCallback(
    (subscriberId: string) => {
      engineRef.current?.toggleSlowMode(subscriberId);
      syncSnapshot();
    },
    [syncSnapshot]
  );

  const handleDropSubscriber = useCallback(
    (subscriberId: string) => {
      engineRef.current?.dropSubscriber(subscriberId);
      syncSnapshot();
    },
    [syncSnapshot]
  );

  const handleUpdateConfig = useCallback(
    (patch: Partial<PublisherConfig>) => {
      engineRef.current?.updateConfig(patch);
      controllerRef.current?.notifyConfigUpdated();
      syncSnapshot();
    },
    [syncSnapshot]
  );

  const handleSimulateOversizedControl = useCallback(() => {
    engineRef.current?.simulateOversizedControlAttack(65536);
    syncSnapshot();
  }, [syncSnapshot]);

  const handleSimulateKeyframeFlood = useCallback(() => {
    engineRef.current?.simulateKeyframeFloodAttack(8);
    syncSnapshot();
  }, [syncSnapshot]);

  const handleSimulateStreamPileup = useCallback(() => {
    engineRef.current?.simulateStreamPileupAttack(16);
    syncSnapshot();
  }, [syncSnapshot]);

  const handleInspectObjectInWireView = useCallback((obj: MediaObject) => {
    setWireSeedHeader({
      version: MEDIA_WIRE_VERSION,
      randomAccess: obj.randomAccess,
      isAudio: false,
      e2eEncrypted: Boolean(
        engineRef.current?.config.topology === 'moq_relay' &&
          engineRef.current?.config.e2eEncrypted
      ),
      group: obj.group,
      sequence: obj.sequence,
      timestampMs: obj.timestampMs,
    });
    setMode('workbench');
    setActiveTab('wire');
  }, []);

  // Phase 8 Social Plane handlers
  const handleToggleFollow = useCallback((agentPubKey: string) => {
    setSocial((prev) => toggleFollowChannel(prev, agentPubKey));
  }, []);

  const handleExpireStaleHeartbeats = useCallback(() => {
    setSocial((prev) => expireStaleStreamHeartbeats(prev, 10_000));
  }, []);

  const handleRefreshHeartbeats = useCallback(() => {
    setSocial((prev) => refreshDirectoryHeartbeats(prev));
  }, []);

  const handleAttemptUnlock = useCallback(
    (agentPubKey: string, secret: string) => {
      const res = attemptWatchChannelUnlock(
        socialRef.current,
        agentPubKey,
        secret
      );
      socialRef.current = res.state;
      setSocial(res.state);
      return res.outcome;
    },
    []
  );

  const handleSendChat = useCallback((channelAgentKey: string, text: string) => {
    setSocial((prev) => {
      const localProfile =
        prev.channels.find((c) => c.isLocalBroadcaster)?.profile ??
        prev.channels[0].profile;
      return sendRemoteChatSignal(prev, {
        channelAgentKey,
        senderAgentKey: prev.localAgentKey,
        senderHandle: localProfile.handle,
        text,
      }).state;
    });
  }, []);

  const handleSimulatePeerSignal = useCallback(
    (
      channelAgentKey: string,
      senderAgentKey: string,
      senderHandle: string,
      text: string
    ) => {
      setSocial((prev) =>
        sendRemoteChatSignal(prev, {
          channelAgentKey,
          senderAgentKey,
          senderHandle,
          text,
        }).state
      );
    },
    []
  );

  const handleModerationAction = useCallback(
    (params: {
      channelAgentKey: string;
      action: ModerationActionKind;
      targetAgentKey?: string;
      targetHandle?: string;
      messageId?: string;
      actorAgentKey?: string;
      actorHandle?: string;
      reason?: string;
    }) => {
      const current = socialRef.current;
      const localProfile =
        current.channels.find((c) => c.isLocalBroadcaster)?.profile ??
        current.channels[0].profile;
      const res = applyModerationAction(current, {
        channelAgentKey: params.channelAgentKey,
        actorAgentKey: params.actorAgentKey ?? current.localAgentKey,
        actorHandle: params.actorHandle ?? localProfile.handle,
        action: params.action,
        targetAgentKey: params.targetAgentKey,
        targetHandle: params.targetHandle,
        messageId: params.messageId,
        reason: params.reason,
      });
      socialRef.current = res.state;
      setSocial(res.state);
      return res.validation;
    },
    []
  );

  const handleUpdateBroadcasterConfig = useCallback(
    (patch: {
      title?: string;
      category?: Exclude<StreamCategory, 'All'>;
      tags?: string[];
      accessPolicy?: StreamAccessPolicy;
      capGrantType?: CapGrantType;
      capSecret?: string;
    }) => {
      setSocial((prev) => updateBroadcasterStreamConfig(prev, patch));
    },
    []
  );

  const handleSaveProfile = useCallback(
    (patch: {
      displayName: string;
      handle: string;
      bio: string;
      avatarUrl: string | null;
    }) => {
      setSocial((prev) => updateLocalChannelProfile(prev, patch));
    },
    []
  );

  const localChannel =
    social.channels.find((c) => c.isLocalBroadcaster) ?? social.channels[0];
  const watchedChannel =
    social.channels.find((c) => c.agentPubKey === selectedChannelKey) ??
    localChannel;

  const isAppMode = mode === 'app';

  return (
    <div
      id="top"
      className={`min-h-screen flex flex-col transition-colors ${
        isAppMode
          ? 'bg-[#0B0E14] text-slate-100'
          : 'bg-slate-50 text-slate-900'
      }`}
    >
      <TopBar
        mode={mode}
        onToggleMode={handleToggleMode}
        backendMode={backendMode}
        onToggleBackendMode={() =>
          setBackendMode((prev) => (prev === 'simulation' ? 'real' : 'simulation'))
        }
        appView={appView}
        onSelectAppView={handleSelectAppView}
        onOpenProfile={() => setProfileModalOpen(true)}
        activeTab={activeTab}
        onSelectTab={setActiveTab}
      />

      <main className="flex-1 w-full max-w-[1400px] mx-auto px-4 sm:px-6 py-5 sm:py-6">
        {isAppMode ? (
          backendMode === 'real' ? (
            <RealBackendPanel
              client={realClientRef.current}
              appView={appView}
              onSelectAppView={setAppView}
              onSwitchToSimulation={() => setBackendMode('simulation')}
            />
          ) : (
          <>
            {appView === 'browse' && (
              <BrowseDirectoryView
                social={social}
                pipeline={snapshot}
                onOpenChannel={handleOpenChannel}
                onOpenStudio={() => setAppView('studio')}
                onExpireStaleHeartbeats={handleExpireStaleHeartbeats}
                onRefreshHeartbeats={handleRefreshHeartbeats}
              />
            )}

            {appView === 'watch' && (
              <WatchChannelView
                channel={watchedChannel}
                social={social}
                pipeline={snapshot}
                mediaController={mediaController}
                mediaState={mediaState}
                onBackToBrowse={() => setAppView('browse')}
                onOpenWorkbench={() => {
                  setMode('workbench');
                  setActiveTab('pipeline');
                }}
                onToggleFollow={handleToggleFollow}
                onAttemptUnlock={handleAttemptUnlock}
                onSendChat={handleSendChat}
                onSimulatePeerSignal={handleSimulatePeerSignal}
                onModerationAction={handleModerationAction}
                onTogglePauseStream={handleTogglePause}
                onUpdatePipelineConfig={handleUpdateConfig}
              />
            )}

            {appView === 'studio' && (
              <BroadcasterStudioView
                social={social}
                pipeline={snapshot}
                mediaController={mediaController}
                mediaState={mediaState}
                onSelectCaptureSource={handleSelectCaptureSource}
                onDismissMediaMessage={handleDismissMediaMessage}
                onGoLiveToggle={handleStudioGoLiveToggle}
                onUpdateStreamConfig={handleUpdateBroadcasterConfig}
                onModerationAction={handleModerationAction}
                onOpenWatchOwnChannel={() =>
                  handleOpenChannel(localChannel.agentPubKey)
                }
                onOpenProfileModal={() => setProfileModalOpen(true)}
                onOpenWorkbench={() => {
                  setMode('workbench');
                  setActiveTab('pipeline');
                }}
              />
            )}
          </>
          )
        ) : (
          <>
            {activeTab === 'pipeline' && (
              <LivePipelineView
                snapshot={snapshot}
                mediaController={mediaController}
                mediaState={mediaState}
                onSelectCaptureSource={handleSelectCaptureSource}
                onDismissMediaMessage={handleDismissMediaMessage}
                onTogglePause={handleTogglePause}
                onStep={handleStep}
                onReset={handleReset}
                onGracefulFinish={handleGracefulFinish}
                onAbortPublication={handleAbortPublication}
                onJoinLateSubscriber={handleJoinLateSubscriber}
                onInjectLoss={handleInjectLoss}
                onSimulateLinkDrop={handleSimulateLinkDrop}
                onToggleSlowMode={handleToggleSlowMode}
                onDropSubscriber={handleDropSubscriber}
                onUpdateConfig={handleUpdateConfig}
                onSimulateOversizedControl={handleSimulateOversizedControl}
                onSimulateKeyframeFlood={handleSimulateKeyframeFlood}
                onSimulateStreamPileup={handleSimulateStreamPileup}
                onInspectObjectInWireView={handleInspectObjectInWireView}
              />
            )}

            {activeTab === 'discovery' && <DiscoveryTlsView />}

            {activeTab === 'wire' && (
              <WireContractsView
                key={
                  wireSeedHeader
                    ? `${wireSeedHeader.group}-${wireSeedHeader.sequence}-${wireSeedHeader.randomAccess}`
                    : 'default'
                }
                initialHeader={wireSeedHeader}
              />
            )}

            {activeTab === 'phases' && (
              <PhasesDnaView snapshot={snapshot} social={social} />
            )}
          </>
        )}
      </main>

      <footer
        className={`border-t mt-12 ${
          isAppMode
            ? 'border-white/10 bg-[#080A0F] text-slate-400'
            : 'border-slate-200 bg-white text-slate-500'
        }`}
      >
        <div className="max-w-[1400px] mx-auto px-4 sm:px-6 py-5 flex flex-col sm:flex-row items-start sm:items-center justify-between gap-3 text-xs">
          <span>
            holochain-moq · Decentralized control &amp; social plane (Holochain 0.7) + ephemeral realtime media plane (MoQ over QUIC draft-14)
          </span>
          <div className="flex items-center gap-5 shrink-0">
            <a
              href="https://github.com/ConorTttttt/holochain-moq"
              target="_blank"
              rel="noreferrer"
              className={`transition-colors whitespace-nowrap ${
                isAppMode ? 'hover:text-white' : 'hover:text-slate-900'
              }`}
            >
              holochain-moq repo
            </a>
            <a
              href="https://github.com/Soushi888/holochain-agent-skills/tree/main/skills/holochain"
              target="_blank"
              rel="noreferrer"
              className={`transition-colors whitespace-nowrap ${
                isAppMode ? 'hover:text-white' : 'hover:text-slate-900'
              }`}
            >
              holochain-agent-skills
            </a>
          </div>
        </div>
      </footer>

      {profileModalOpen && (
        <ChannelProfileModal
          profile={localChannel.profile}
          onSave={handleSaveProfile}
          onClose={() => setProfileModalOpen(false)}
        />
      )}
    </div>
  );
}
