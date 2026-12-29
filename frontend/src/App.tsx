/**
 * @license
 * SPDX-License-Identifier: Apache-2.0
 */

import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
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
  ChannelSocialLink,
  LocalChatFilterPrefs,
  ModerationActionKind,
  SocialPlaneState,
  StreamCategory,
  applyModerationAction,
  attemptWatchChannelUnlock,
  createInitialSocialPlaneState,
  expireStaleStreamHeartbeats,
  recordRecentlyViewedChannel,
  refreshDirectoryHeartbeats,
  sendRemoteChatSignal,
  setBroadcasterLiveStatus,
  setChannelSlowMode,
  toggleFollowChannel,
  updateBroadcasterStreamConfig,
  updateChannelRules,
  updateLocalChannelProfile,
  updateLocalChatFilterPrefs,
} from './engine/socialPlane';
import { MEDIA_WIRE_VERSION, MediaObjectHeader } from './engine/wire';
import {
  CaptureSourceMode,
  WebCodecsMediaController,
  WebCodecsRuntimeState,
  isWebCodecsAvailable,
} from './engine/webcodecs';
import {
  BackendHealthProbe,
  RuntimeBackendMode,
} from './services/backendContracts';
import { SimulationBackendAdapter } from './services/simulationAdapter';
import { RealBackendClient } from './api/realBackendClient';
import { AppStateView } from './api/types';
import { activeIdentity, RealIdentityState } from './services/activeIdentity';
import { ActiveTab, AppMode, AppView, TopBar } from './components/TopBar';
import { LivePipelineView } from './components/LivePipelineView';
import { DiscoveryTlsView } from './components/DiscoveryTlsView';
import { WireContractsView } from './components/WireContractsView';
import { PhasesDnaView } from './components/PhasesDnaView';
import { BrowseDirectoryView } from './components/BrowseDirectoryView';
import { WatchChannelView } from './components/WatchChannelView';
import { BroadcasterStudioView } from './components/BroadcasterStudioView';
import { ChannelProfileView } from './components/ChannelProfileView';
import { DiagnosticsDashboardView } from './components/DiagnosticsDashboardView';
import { FutureLabsView } from './components/FutureLabsView';
import { ChannelProfileModal } from './components/ChannelProfileModal';
import { RealBackendPanel } from './components/RealBackendPanel';
import { SettingsView } from './components/SettingsView';
import { AppShell } from './components/ui/AppShell';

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
    const channelMatch = window.location.pathname.match(/^\/channel\/([^/]+)/);
    if (channelMatch && channelMatch[1]) {
      return {
        mode: 'app',
        appView: 'watch',
        channelKey: decodeURIComponent(channelMatch[1]),
      };
    }
    const profileMatch = window.location.pathname.match(/^\/profile\/([^/]+)/);
    if (profileMatch && profileMatch[1]) {
      return {
        mode: 'app',
        appView: 'profile',
        channelKey: decodeURIComponent(profileMatch[1]),
      };
    }
    if (window.location.pathname === '/following') {
      return { mode: 'app', appView: 'following', channelKey: ALICE_AGENT_KEY };
    }
    if (window.location.pathname === '/browse') {
      return { mode: 'app', appView: 'directory', channelKey: ALICE_AGENT_KEY };
    }
    if (window.location.pathname === '/categories') {
      return { mode: 'app', appView: 'categories', channelKey: ALICE_AGENT_KEY };
    }
    if (window.location.pathname === '/search') {
      return { mode: 'app', appView: 'search', channelKey: ALICE_AGENT_KEY };
    }
    if (window.location.pathname === '/settings') {
      return { mode: 'app', appView: 'settings', channelKey: ALICE_AGENT_KEY };
    }
    if (window.location.pathname === '/studio') {
      return { mode: 'app', appView: 'studio', channelKey: ALICE_AGENT_KEY };
    }
    if (window.location.pathname === '/diagnostics') {
      return { mode: 'app', appView: 'diagnostics', channelKey: ALICE_AGENT_KEY };
    }
    if (window.location.pathname === '/labs') {
      return { mode: 'app', appView: 'labs', channelKey: ALICE_AGENT_KEY };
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
  const [appView, setAppView] = useState<AppView>(initialRoute.appView);
  const [selectedChannelKey, setSelectedChannelKey] = useState<string>(
    initialRoute.channelKey
  );
  const [profileModalOpen, setProfileModalOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState('');
  const [theatreModeDefault, setTheatreModeDefault] = useState(false);

  const [backendMode, setBackendMode] = useState<RuntimeBackendMode>(() => {
    if (typeof window !== 'undefined') {
      const params = new URLSearchParams(window.location.search);
      if (params.get('backend') === 'real') return 'real_backend';
      if (params.get('backend') === 'simulation') return 'simulation';
    }
    return 'simulation';
  });
  const [backendUrl, setBackendUrl] = useState<string>(() => {
    try {
      const meta = import.meta as unknown as {
        env?: Record<string, string | undefined>;
      };
      return (meta.env?.VITE_BACKEND_URL ?? '').trim();
    } catch {
      return '';
    }
  });
  const realClient = useMemo(() => new RealBackendClient(backendUrl), [backendUrl]);
  const [realIdentity, setRealIdentity] = useState<(RealIdentityState & { client: RealBackendClient }) | null>(null);
  const receiveRealIdentity = useCallback((identity: RealIdentityState) => {
    setRealIdentity({ ...identity, client: realClient });
    setRealAppState(identity.appState);
  }, [realClient]);
  const changeBackendMode = useCallback((next: RuntimeBackendMode) => {
    setProfileModalOpen(false);
    setRealIdentity(null);
    setRealAppState(null);
    setBackendMode(next);
    if (typeof window !== 'undefined') {
      const url = new URL(window.location.href);
      url.searchParams.set('backend', next === 'real_backend' ? 'real' : 'simulation');
      window.history.replaceState(null, '', `${url.pathname}${url.search}${url.hash}`);
    }
  }, []);
  const [realAppState, setRealAppState] = useState<AppStateView | null>(null);
  const [probingHealth, setProbingHealth] = useState(false);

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
    cameraEnabled: true,
    micEnabled: false,
    micMuted: false,
    micLabel: null,
    micLevel: 0,
    micLevelProvenance: 'simulated',
    micError: null,
  }));
  const [social, setSocial] = useState<SocialPlaneState>(() =>
    createInitialSocialPlaneState()
  );
  const socialRef = useRef<SocialPlaneState>(social);
  socialRef.current = social;
  const [wireSeedHeader, setWireSeedHeader] =
    useState<MediaObjectHeader | null>(null);

  const [healthProbeResult, setHealthProbe] = useState<BackendHealthProbe>(() => ({
    mode: 'simulation',
    conductorConnected: true,
    directoryDnaAvailable: true,
    socialDnaAvailable: true,
    moqGatewayReachable: true,
    localAgentPubKey: ALICE_AGENT_KEY,
    provenance: 'simulated',
    detail:
      'Simulation Mode active: Holochain conductor, DNA responses, and MoQ network transport are simulated locally in browser memory.',
    checkedAtMs: Date.now(),
  }));

  const healthProbe: BackendHealthProbe = healthProbeResult.mode === backendMode ? healthProbeResult : {
    mode: backendMode, conductorConnected: false, directoryDnaAvailable: false,
    socialDnaAvailable: false, moqGatewayReachable: false, localAgentPubKey: null,
    provenance: 'unavailable', detail: 'Checking backend connection…', checkedAtMs: Date.now(),
  };
  const probeGeneration = useRef(0);

  const runHealthProbe = useCallback(
    async (targetMode: RuntimeBackendMode, targetUrl: string) => {
      const generation = ++probeGeneration.current;
      setProbingHealth(true);
      try {
        const result = targetMode === 'real_backend'
          ? await new RealBackendClient(targetUrl).probeHealth()
          : await new SimulationBackendAdapter(() => socialRef.current).probeHealth();
        if (generation === probeGeneration.current) setHealthProbe(result);
      } finally {
        if (generation === probeGeneration.current) setProbingHealth(false);
      }
    },
    []
  );

  useEffect(() => {
    void runHealthProbe(backendMode, backendUrl);
    const interval = backendMode === 'real_backend'
      ? window.setInterval(() => void runHealthProbe(backendMode, backendUrl), 5000)
      : null;
    return () => {
      if (interval !== null) window.clearInterval(interval);
      probeGeneration.current++;
    };
  }, [backendMode, backendUrl, runHealthProbe]);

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

  // Keep browser URL cleanly aligned with App Mode routes
  useEffect(() => {
    if (typeof window === 'undefined') return;
    let targetPath = '/';
    if (mode === 'workbench') {
      targetPath = '/workbench';
    } else if (appView === 'watch') {
      targetPath = backendMode === 'real_backend' ? '/channel/current' : `/channel/${encodeURIComponent(selectedChannelKey)}`;
    } else if (appView === 'profile') {
      targetPath = `/profile/${encodeURIComponent(backendMode === 'real_backend' ? (realIdentity?.appState?.agent ?? 'self') : selectedChannelKey)}`;
    } else if (appView === 'following') {
      targetPath = '/following';
    } else if (appView === 'directory') {
      targetPath = '/browse';
    } else if (appView === 'categories') {
      targetPath = '/categories';
    } else if (appView === 'search') {
      targetPath = '/search';
    } else if (appView === 'settings') {
      targetPath = '/settings';
    } else if (appView === 'studio') {
      targetPath = '/studio';
    } else if (appView === 'diagnostics') {
      targetPath = '/diagnostics';
    } else if (appView === 'labs') {
      targetPath = '/labs';
    }
    if (window.location.pathname !== targetPath) {
      try {
        window.history.replaceState(null, '', `${targetPath}${window.location.search}`);
      } catch {
        // Ignore history restrictions inside sandboxed iframes
      }
    }
  }, [mode, appView, selectedChannelKey, backendMode, realIdentity?.appState?.agent]);

  const handleToggleMode = useCallback(() => {
    setMode((prev) => (prev === 'app' ? 'workbench' : 'app'));
  }, []);

  const handleOpenChannel = useCallback((agentPubKey: string) => {
    setSelectedChannelKey(agentPubKey);
    setSocial((prev) => recordRecentlyViewedChannel(prev, agentPubKey));
    setMode('app');
    setAppView('watch');
  }, []);

  const handleOpenChannelProfile = useCallback((agentPubKey: string) => {
    setSelectedChannelKey(agentPubKey);
    setMode('app');
    setAppView('profile');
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

  const handleToggleMicrophone = useCallback((enable: boolean) => {
    void controllerRef.current?.toggleMicrophone(enable);
  }, []);

  const handleSetMicMuted = useCallback((muted: boolean) => {
    controllerRef.current?.setMicMuted(muted);
  }, []);

  const handleSetCameraEnabled = useCallback((enabled: boolean) => {
    controllerRef.current?.setCameraEnabled(enabled);
  }, []);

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
          controllerRef.current?.stopMediaTracks({
            keepSourceMode: false,
            notice: 'Stream ended; all camera, screen, and microphone tracks were stopped.',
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

  // Social & Moderation Plane handlers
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
    const current = socialRef.current;
    const localProfile =
      current.channels.find((c) => c.isLocalBroadcaster)?.profile ??
      current.channels[0].profile;
    const res = sendRemoteChatSignal(current, {
      channelAgentKey,
      senderAgentKey: current.localAgentKey,
      senderHandle: localProfile.handle,
      text,
    });
    socialRef.current = res.state;
    setSocial(res.state);
    return { delivered: res.delivered, dropReason: res.dropReason };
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

  const handleSetChannelSlowMode = useCallback(
    (channelAgentKey: string, seconds: number) => {
      setSocial((prev) => {
        const localProfile =
          prev.channels.find((c) => c.isLocalBroadcaster)?.profile ??
          prev.channels[0].profile;
        return setChannelSlowMode(prev, {
          channelAgentKey,
          actorAgentKey: prev.localAgentKey,
          actorHandle: localProfile.handle,
          seconds,
        }).state;
      });
    },
    []
  );

  const handleUpdateChannelRules = useCallback(
    (channelAgentKey: string, rules: string[]) => {
      setSocial((prev) => {
        const localProfile =
          prev.channels.find((c) => c.isLocalBroadcaster)?.profile ??
          prev.channels[0].profile;
        return updateChannelRules(prev, {
          channelAgentKey,
          actorAgentKey: prev.localAgentKey,
          actorHandle: localProfile.handle,
          rules,
        }).state;
      });
    },
    []
  );

  const handleUpdateLocalChatFilters = useCallback(
    (patch: Partial<LocalChatFilterPrefs>) => {
      setSocial((prev) => updateLocalChatFilterPrefs(prev, patch));
    },
    []
  );

  const handleUpdateBroadcasterConfig = useCallback(
    (patch: {
      title?: string;
      description?: string;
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
      bannerTagline?: string;
      channelRules?: string[];
      socialLinks?: ChannelSocialLink[];
    }) => {
      setSocial((prev) => updateLocalChannelProfile(prev, patch));
    },
    []
  );

  const localChannel =
    social.channels.find((c) => c.isLocalBroadcaster) ?? social.channels[0];
  const activeChannel =
    social.channels.find((c) => c.agentPubKey === selectedChannelKey) ??
    localChannel;

  const identity = activeIdentity(backendMode, {
    name: localChannel.profile.displayName,
    avatar: localChannel.profile.avatarUrl,
    agent: localChannel.agentPubKey,
    live: localChannel.status === 'Active',
  }, realIdentity?.client === realClient ? realIdentity : { appState: null, profile: null });

  const isAppMode = mode === 'app';

  const discoverySection =
    appView === 'following'
      ? 'following'
      : appView === 'directory'
        ? 'browse'
        : appView === 'categories'
          ? 'categories'
          : appView === 'search'
            ? 'search'
            : 'home';

  const isDiscoveryView =
    appView === 'browse' ||
    appView === 'following' ||
    appView === 'directory' ||
    appView === 'categories' ||
    appView === 'search';

  const appMainContent =
    appView === 'settings' ? (
      <SettingsView
        backendMode={backendMode}
        backendUrl={backendUrl}
        healthProbe={healthProbe}
        theatreModeDefault={theatreModeDefault}
        onChangeBackendMode={changeBackendMode}
        onChangeBackendUrl={setBackendUrl}
        onChangeTheatreModeDefault={setTheatreModeDefault}
        onOpenProfileModal={() => backendMode === 'real_backend' ? setAppView('profile') : setProfileModalOpen(true)}
        onOpenDiagnostics={() => setAppView('diagnostics')}
        onOpenLabs={() => setAppView('labs')}
        onOpenWorkbench={() => {
          setMode('workbench');
          setActiveTab('pipeline');
        }}
      />
    ) : backendMode === 'real_backend' &&
      appView !== 'diagnostics' &&
      appView !== 'labs' ? (
      null
    ) : (
      <>
        {isDiscoveryView && (
          <BrowseDirectoryView
            section={discoverySection}
            initialSearchQuery={searchQuery}
            onSearchQueryChange={setSearchQuery}
            social={social}
            pipeline={snapshot}
            backendMode={backendMode}
            healthProbe={healthProbe}
            onOpenChannel={handleOpenChannel}
            onOpenChannelProfile={handleOpenChannelProfile}
            onOpenStudio={() => setAppView('studio')}
            onOpenDiagnostics={() => setAppView('diagnostics')}
            onExpireStaleHeartbeats={handleExpireStaleHeartbeats}
            onRefreshHeartbeats={handleRefreshHeartbeats}
            onSwitchToSimulation={() => setBackendMode('simulation')}
          />
        )}

        {appView === 'profile' && (
          <ChannelProfileView
            channel={activeChannel}
            social={social}
            backendMode={backendMode}
            onBackToHome={() => setAppView('browse')}
            onWatchChannel={handleOpenChannel}
            onToggleFollow={handleToggleFollow}
            onEditOwnProfile={() => setProfileModalOpen(true)}
            onOpenStudio={() => setAppView('studio')}
          />
        )}

        {appView === 'watch' && (
          <WatchChannelView
            channel={activeChannel}
            social={social}
            pipeline={snapshot}
            mediaController={mediaController}
            mediaState={mediaState}
            backendMode={backendMode}
            healthProbe={healthProbe}
            theatreModeDefault={theatreModeDefault}
            onBackToBrowse={() => setAppView('browse')}
            onOpenChannelProfile={handleOpenChannelProfile}
            onOpenWorkbench={() => {
              setMode('workbench');
              setActiveTab('pipeline');
            }}
            onToggleFollow={handleToggleFollow}
            onAttemptUnlock={handleAttemptUnlock}
            onSendChat={handleSendChat}
            onSimulatePeerSignal={handleSimulatePeerSignal}
            onModerationAction={handleModerationAction}
            onUpdateLocalChatFilters={handleUpdateLocalChatFilters}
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
            backendMode={backendMode}
            healthProbe={healthProbe}
            onSelectCaptureSource={handleSelectCaptureSource}
            onToggleMicrophone={handleToggleMicrophone}
            onSetMicMuted={handleSetMicMuted}
            onSetCameraEnabled={handleSetCameraEnabled}
            onDismissMediaMessage={handleDismissMediaMessage}
            onGoLiveToggle={handleStudioGoLiveToggle}
            onUpdateStreamConfig={handleUpdateBroadcasterConfig}
            onUpdatePipelineConfig={handleUpdateConfig}
            onSendChat={(chKey, txt) => {
              handleSendChat(chKey, txt);
            }}
            onModerationAction={handleModerationAction}
            onSetSlowMode={handleSetChannelSlowMode}
            onUpdateChannelRules={handleUpdateChannelRules}
            onOpenWatchOwnChannel={() =>
              handleOpenChannel(localChannel.agentPubKey)
            }
            onOpenOwnProfile={() =>
              handleOpenChannelProfile(localChannel.agentPubKey)
            }
            onOpenProfileModal={() => backendMode === 'real_backend' ? setAppView('profile') : setProfileModalOpen(true)}
            onOpenWorkbench={() => {
              setMode('workbench');
              setActiveTab('pipeline');
            }}
          />
        )}

        {appView === 'diagnostics' && (
          <DiagnosticsDashboardView
            backendMode={backendMode}
            backendUrl={backendUrl}
            healthProbe={healthProbe}
            probingHealth={probingHealth}
            pipeline={snapshot}
            social={social}
            mediaState={mediaState}
            realAppState={realAppState}
            onChangeBackendMode={changeBackendMode}
            onChangeBackendUrl={setBackendUrl}
            onRefreshHealthProbe={() =>
              void runHealthProbe(backendMode, backendUrl)
            }
          />
        )}

        {appView === 'labs' && <FutureLabsView />}
      </>
    );

  const appUi = (
      <div id="top">
        <AppShell
          mode={mode}
          onToggleMode={handleToggleMode}
          backendMode={backendMode === 'real_backend' ? 'real' : 'simulation'}
          onToggleBackendMode={() =>
            changeBackendMode(backendMode === 'simulation' ? 'real_backend' : 'simulation')
          }
          appView={appView}
          onSelectAppView={handleSelectAppView}
          searchQuery={searchQuery}
          onSearchQueryChange={setSearchQuery}
          onSubmitSearch={(q) => {
            setSearchQuery(q);
            setAppView('search');
          }}
          localProfileName={identity.name}
          localAvatarUrl={identity.avatar}
          onOpenOwnProfile={() =>
            backendMode === 'real_backend' ? setAppView('profile') : handleOpenChannelProfile(identity.agent)
          }
          isLiveBroadcasting={identity.live}
          activeTab={activeTab}
          onSelectTab={setActiveTab}
        >
          {appMainContent}
          {backendMode === 'real_backend' && (
            <div hidden={appView === 'settings' || appView === 'diagnostics' || appView === 'labs'}>
              <RealBackendPanel
                key={realClient.videoWebSocketUrl()}
                client={realClient}
                appView={appView}
                searchQuery={searchQuery}
                onSearchQueryChange={setSearchQuery}
                theatreModeDefault={theatreModeDefault}
                onSelectAppView={setAppView}
                onIdentityChange={receiveRealIdentity}
                onSwitchToSimulation={() => changeBackendMode('simulation')}
              />
            </div>
          )}
        </AppShell>

        {isAppMode && profileModalOpen && backendMode === 'simulation' && (
          <ChannelProfileModal
            profile={localChannel.profile}
            onSave={handleSaveProfile}
            onClose={() => setProfileModalOpen(false)}
          />
        )}
      </div>
    );

  return (
    <>
    <div hidden={!isAppMode}>{appUi}</div>
    {!isAppMode && (<div
      id="top"
      className="min-h-screen flex flex-col transition-colors bg-slate-50 text-slate-900"
    >
      <TopBar
        mode={mode}
        onToggleMode={handleToggleMode}
        backendMode={backendMode === 'real_backend' ? 'real' : 'simulation'}
        onToggleBackendMode={() =>
          changeBackendMode(backendMode === 'simulation' ? 'real_backend' : 'simulation')
        }
        appView={appView}
        onSelectAppView={handleSelectAppView}
        onOpenProfile={() => backendMode === 'real_backend' ? (setMode('app'), setAppView('profile')) : setProfileModalOpen(true)}
        activeTab={activeTab}
        onSelectTab={setActiveTab}
      />

      <main
        id="main-content"
        className="flex-1 w-full max-w-[1400px] mx-auto px-4 sm:px-6 py-5 sm:py-6"
      >
        <>
            <p role="status" className="mb-4 rounded-lg bg-amber-100 p-3 text-sm text-amber-950">
              Developer Workbench — simulation and local technical tests. Identities, social relationships and pipeline telemetry here are simulated.
            </p>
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
            holochain-moq · Directory Control Plane &amp; Durable Social Plane (Holochain 0.7) + Realtime Plane (MoQ over QUIC draft-14)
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

      {profileModalOpen && backendMode === 'simulation' && (
        <ChannelProfileModal
          profile={localChannel.profile}
          onSave={handleSaveProfile}
          onClose={() => setProfileModalOpen(false)}
        />
      )}
    </div>)}
    </>
  );
}
