import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import React from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import {
  AccessBadge,
  BackendModeBadge,
  ConnectionStateBadge,
  LiveBadge,
  ProvenanceBadge,
} from './ui/StatusBadge';
import { EmptyState } from './ui/EmptyState';
import { StreamGridSkeleton } from './ui/SkeletonCard';
import { StreamCard } from './ui/StreamCard';
import { VideoPlayerStage } from './ui/VideoPlayerStage';
import { SHARE_SOUNDS, ShareSoundControl } from './ui/ShareSoundControl';
import { WatchAudioControls } from './ui/WatchAudioControls';
import { AppShell } from './ui/AppShell';
import { SettingsView } from './SettingsView';

const noop = () => {};

test('Presentation Primitives — StatusBadge variants render accessible labels', () => {
  const liveHtml = renderToStaticMarkup(React.createElement(LiveBadge, { label: 'ON AIR' }));
  assert.match(liveHtml, /ON AIR/);
  assert.match(liveHtml, /aria-hidden="true"/);

  const privateHtml = renderToStaticMarkup(React.createElement(AccessBadge, { isPrivate: true }));
  assert.match(privateHtml, /Invite-only/);

  const publicHtml = renderToStaticMarkup(React.createElement(AccessBadge, { isPrivate: false }));
  assert.match(publicHtml, /Public/);

  const realHtml = renderToStaticMarkup(
    React.createElement(BackendModeBadge, { isRealBackend: true })
  );
  assert.match(realHtml, /Real Backend/);

  for (const prov of ['measured', 'estimated', 'simulated', 'unavailable'] as const) {
    const html = renderToStaticMarkup(
      React.createElement(ProvenanceBadge, { provenance: prov })
    );
    assert.match(html.toLowerCase(), new RegExp(prov));
  }

  const rejHtml = renderToStaticMarkup(
    React.createElement(ConnectionStateBadge, { state: 'unauthorized' })
  );
  assert.match(rejHtml, /Admission Rejected/);
});

test('Presentation Primitives — StreamCard renders media-first layout with accessible actions', () => {
  const html = renderToStaticMarkup(
    React.createElement(StreamCard, {
      title: 'AV1 Low-Latency Relay Demo',
      channelName: 'Alice Studio',
      channelHandle: '@alice_moq',
      isLive: true,
      isPrivate: true,
      category: 'Rust & Systems',
      sourceLabel: 'AV1 · MoQ',
      metaText: '128 followers',
      tags: ['moq', 'av1'],
      onWatch: noop,
      onOpenProfile: noop,
    })
  );

  assert.match(html, /AV1 Low-Latency Relay Demo/);
  assert.match(html, /Alice Studio/);
  assert.match(html, /LIVE/);
  assert.match(html, /Invite-only/);
  assert.match(html, /aria-label="Watch AV1 Low-Latency Relay Demo by Alice Studio"/);
  assert.match(html, /aria-label="Open Alice Studio channel profile"/);
});

test('Presentation Primitives — VideoPlayerStage exposes accessible controls, honest audio state, and terminal overlays', () => {
  const html = renderToStaticMarkup(
    React.createElement(
      VideoPlayerStage,
      {
        title: 'Test Broadcast',
        isLive: false,
        isPrivate: true,
        connectionState: 'unauthorized',
        theatreMode: false,
        onToggleTheatreMode: noop,
        onTogglePause: noop,
        terminalOverlay: {
          kind: 'unauthorized',
          heading: 'Admission Rejected',
          message: 'Not on the allowlist.',
          actionLabel: 'Back to Directory',
          onAction: noop,
        },
        diagnosticsContent: React.createElement('div', null, 'Telemetry'),
        children: React.createElement('canvas'),
      }
    )
  );

  assert.match(html, /role="toolbar"/);
  assert.match(html, /Audio playback is not yet wired into the browser interface/);
  assert.match(html, /disabled=""/);
  assert.match(html, /Enter theatre mode/);
  assert.match(html, /Enter fullscreen/);
  assert.match(html, /data-testid="player-overlay-unauthorized"/);
  assert.match(html, /Admission Rejected/);
});

test('Presentation Primitives — EmptyState and StreamGridSkeleton expose accessible roles', () => {
  const emptyHtml = renderToStaticMarkup(
    React.createElement(EmptyState, {
      icon: React.createElement('span', null, 'icon'),
      title: 'No active broadcasts',
      description: 'Directory is currently empty.',
      primaryAction: { label: 'Go Live', onClick: noop },
    })
  );
  assert.match(emptyHtml, /No active broadcasts/);
  assert.match(emptyHtml, /Go Live/);

  const skelHtml = renderToStaticMarkup(
    React.createElement(StreamGridSkeleton, { count: 3, label: 'Loading streams...' })
  );
  assert.match(skelHtml, /role="status"/);
  assert.match(skelHtml, /aria-busy="true"/);
  assert.match(skelHtml, /Loading streams\.\.\./);
});

test('Application Shell — AppShell includes all primary navigation routes and separates Advanced tools', () => {
  const html = renderToStaticMarkup(
    React.createElement(
      AppShell,
      {
        mode: 'app',
        onToggleMode: noop,
        backendMode: 'real',
        onToggleBackendMode: noop,
        appView: 'browse',
        onSelectAppView: noop,
        searchQuery: '',
        onSearchQueryChange: noop,
        onSubmitSearch: noop,
        localProfileName: 'Alice',
        localAvatarUrl: null,
        onOpenOwnProfile: noop,
        activeTab: 'pipeline',
        onSelectTab: noop,
        children: React.createElement('div', null, 'Main Content'),
      }
    )
  );

  for (const navLabel of [
    'Home',
    'Following',
    'Browse',
    'Categories',
    'Search',
    'Broadcaster Studio',
    'Channel Profile',
    'Settings',
    'Network Diagnostics',
    'Protocol Labs',
    'Developer Workbench',
  ]) {
    assert.ok(html.includes(navLabel), `Expected AppShell to include nav item: ${navLabel}`);
  }
  assert.match(html, /Skip to main content/);
  assert.match(html, /data-testid="backend-mode-btn"/);
  assert.match(html, /data-testid="mode-switcher-btn"/);
});

test('SettingsView — renders clear Simulation vs Real Backend selection and playback settings', () => {
  const html = renderToStaticMarkup(
    React.createElement(SettingsView, {
      backendMode: 'real_backend',
      backendUrl: '',
      healthProbe: {
        mode: 'real_backend',
        conductorConnected: true,
        directoryDnaAvailable: true,
        socialDnaAvailable: true,
        moqGatewayReachable: true,
        localAgentPubKey: 'uhCAk_test',
        provenance: 'measured',
        detail: 'Connected',
        checkedAtMs: Date.now(),
      },
      theatreModeDefault: true,
      onChangeBackendMode: noop,
      onChangeBackendUrl: noop,
      onChangeTheatreModeDefault: noop,
      onOpenProfileModal: noop,
      onOpenDiagnostics: noop,
      onOpenLabs: noop,
      onOpenWorkbench: noop,
    })
  );

  assert.match(html, /Runtime Connection Mode/);
  assert.match(html, /Simulation Mode/);
  assert.match(html, /Real Backend Mode/);
  assert.match(html, /Default to Theatre Mode/);
});

test('Architecture Boundary — RealBackendPanel and shared UI primitives never import simulation engine', () => {
  const filesToCheck = [
    path.resolve(import.meta.dirname, 'RealBackendPanel.tsx'),
    path.resolve(import.meta.dirname, 'ChannelAvatar.tsx'),
    path.resolve(import.meta.dirname, 'ui/StreamCard.tsx'),
    path.resolve(import.meta.dirname, 'ui/VideoPlayerStage.tsx'),
    path.resolve(import.meta.dirname, 'ui/EmptyState.tsx'),
    path.resolve(import.meta.dirname, 'ui/SkeletonCard.tsx'),
    path.resolve(import.meta.dirname, 'ui/AppShell.tsx'),
  ];

  for (const filePath of filesToCheck) {
    const src = fs.readFileSync(filePath, 'utf8');
    assert.equal(
      /from\s+['"][^'"]*engine\//.test(src),
      false,
      `${path.basename(filePath)} must not import from frontend/src/engine/`
    );
  }
});

test('Accessibility Contrast — Design system charcoal surface tokens meet WCAG 2.2 AA (>= 4.5:1)', () => {
  function hexToLuminance(hex: string): number {
    const clean = hex.replace('#', '');
    const r = parseInt(clean.slice(0, 2), 16) / 255;
    const g = parseInt(clean.slice(2, 4), 16) / 255;
    const b = parseInt(clean.slice(4, 6), 16) / 255;
    const toLinear = (c: number) =>
      c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
    return 0.2126 * toLinear(r) + 0.7152 * toLinear(g) + 0.0722 * toLinear(b);
  }

  function contrastRatio(fg: string, bg: string): number {
    const l1 = hexToLuminance(fg);
    const l2 = hexToLuminance(bg);
    const lighter = Math.max(l1, l2);
    const darker = Math.min(l1, l2);
    return (lighter + 0.05) / (darker + 0.05);
  }

  const cardBg = '#13161F';
  assert.ok(contrastRatio('#F8FAFC', cardBg) >= 4.5, 'Primary text on card must be >= 4.5:1');
  assert.ok(contrastRatio('#CBD5E1', cardBg) >= 4.5, 'Secondary text on card must be >= 4.5:1');
  assert.ok(contrastRatio('#94A3B8', cardBg) >= 4.5, 'Muted text on card must be >= 4.5:1');
  assert.ok(contrastRatio('#FFFFFF', '#E11D48') >= 4.5, 'White text on Live CTA (#E11D48) must be >= 4.5:1');
  assert.ok(contrastRatio('#60A5FA', cardBg) >= 3.0, 'Focus ring (#60A5FA) on card must be >= 3.0:1');
});

test('Sprint 2.5 Audio Hook — VideoPlayerStage defaults to honest video-only indicator and supports audioControlsSlot', () => {
  const defaultHtml = renderToStaticMarkup(
    React.createElement(VideoPlayerStage, {
      title: 'Live AV1 Stream',
      isLive: true,
      connectionState: 'connected',
      theatreMode: false,
      onToggleTheatreMode: noop,
      children: React.createElement('canvas'),
    })
  );
  assert.match(defaultHtml, /Video only/);
  assert.match(defaultHtml, /disabled=""/);

  const customSlotHtml = renderToStaticMarkup(
    React.createElement(VideoPlayerStage, {
      title: 'Live AV1+Opus Stream',
      isLive: true,
      connectionState: 'connected',
      theatreMode: false,
      onToggleTheatreMode: noop,
      audioControlsSlot: React.createElement(
        'button',
        { type: 'button', 'data-testid': 'audio-toggle' },
        'Mute Audio'
      ),
      children: React.createElement('canvas'),
    })
  );
  assert.match(customSlotHtml, /data-testid="audio-toggle"/);
  assert.match(customSlotHtml, /Mute Audio/);
  assert.doesNotMatch(customSlotHtml, /Video only · Audio not wired/);
});

test('Sprint 2.5 Convergence — RealBackendPanel preserves Sprint 2 capabilities, credential recovery, and telemetry wiring', () => {
  const src = fs.readFileSync(
    path.resolve(import.meta.dirname, 'RealBackendPanel.tsx'),
    'utf8'
  );
  assert.match(src, /readWatchCredential/);
  assert.match(src, /storeWatchCredential/);
  assert.match(src, /getCapabilities/);
  assert.match(src, /postWatchTelemetry/);
  assert.match(src, /effective_config/);
  assert.match(src, /allow_exploratory/);
});

function shareSoundMarkup(
  state: 'starting' | 'live' | 'ended',
  inputs: Array<{ source: 'microphone' | 'computer'; muted?: boolean; error?: string }>
) {
  const views = inputs.map(({ source, muted = false, error }) => ({
    source,
    muted,
    volume: 100,
    ended: state === 'ended' || error !== undefined,
    error: error ?? null,
  }));
  const sound = { state, muted: views.every((v) => v.muted), error: null, inputs: views };
  return renderToStaticMarkup(React.createElement(ShareSoundControl, { sound, onChange: noop }));
}

test('ShareSoundControl controls computer sound and microphone separately', () => {
  const both = shareSoundMarkup('live', [
    { source: 'microphone', muted: true },
    { source: 'computer' },
  ]);
  assert.match(both, /Microphone muted.*Unmute microphone.*Computer sound live.*Mute computer sound/);
  assert.match(both, /aria-label="Computer sound volume"/);
  const one = shareSoundMarkup('live', [
    { source: 'microphone', error: 'unplugged' },
    { source: 'computer' },
  ]);
  assert.match(one, /Microphone stopped, the rest continues.*unplugged.*Computer sound live/);
});

test('the sharer is told what computer sound includes, and to use headphones with both', () => {
  const hint = (id: string) => SHARE_SOUNDS.find((sound) => sound.id === id)?.hint ?? '';
  assert.match(hint('computer'), /everything this computer plays.*notifications/);
  assert.match(hint('both'), /everything this computer plays.*notifications.*headphones/);
});

test('ShareSoundControl says whether the microphone can be heard', () => {
  const render = (state: 'starting' | 'live' | 'ended', muted: boolean, error?: string) =>
    shareSoundMarkup(state, [{ source: 'microphone', muted, error }]);
  assert.match(render('live', false), /Microphone live.*Mute microphone/);
  assert.match(render('live', true), /Microphone muted.*Unmute microphone/);
  const ended = render('ended', false, 'the device was unplugged');
  assert.match(ended, /Microphone stopped, the video continues/);
  assert.match(ended, /the device was unplugged/);
  assert.doesNotMatch(ended, /<button/);
});

test('WatchAudioControls offers sound only for a share that has it', () => {
  const render = (available: boolean, isMuted: boolean) =>
    renderToStaticMarkup(
      React.createElement(WatchAudioControls, {
        state: isMuted ? 'muted' : 'playing',
        telemetry: null,
        isMuted,
        available,
        canUnmute: available || !isMuted,
        volume: 1,
        changeVolume: noop,
        unmute: async () => {},
        mute: noop,
        retry: async () => {},
        evaluateVideoFrame: () => ({ action: 'present' as const, skewMs: null }),
      })
    );
  assert.match(render(false, true), /<button[^>]*disabled.*No sound in this share/);
  assert.doesNotMatch(render(true, true), /<button[^>]*disabled/);
  assert.match(render(true, true), /Unmute audio/);
  assert.match(render(false, false), /Mute audio/);
});
