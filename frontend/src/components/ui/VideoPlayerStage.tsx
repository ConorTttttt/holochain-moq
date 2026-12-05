import React, { useCallback, useEffect, useRef, useState } from 'react';
import {
  Activity,
  ChevronDown,
  ChevronUp,
  Maximize2,
  Minimize2,
  Pause,
  Play,
  RectangleHorizontal,
  ShieldAlert,
  VolumeX,
  WifiOff,
} from 'lucide-react';
import {
  AccessBadge,
  ConnectionBadgeState,
  ConnectionStateBadge,
  LiveBadge,
} from './StatusBadge';

export interface VideoPlayerStageProps {
  title: string;
  isLive: boolean;
  isPrivate?: boolean;
  connectionState: ConnectionBadgeState;
  connectionLabel?: string;
  statusDetail?: string;
  resolutionLabel?: string;
  codecLabel?: string;
  isPaused?: boolean;
  onTogglePause?: () => void;
  theatreMode: boolean;
  onToggleTheatreMode: () => void;
  /** Optional state overlay when stream is ended, expired, unauthorized, or unavailable */
  terminalOverlay?: {
    kind: 'ended' | 'expired' | 'unauthorized' | 'unavailable';
    heading: string;
    message: string;
    actionLabel?: string;
    onAction?: () => void;
  } | null;
  /** Optional expandable technical diagnostics panel rendered below the player bar */
  diagnosticsContent?: React.ReactNode;
  /** Optional audio controls slot for Deliverable B (Agent 6). When omitted, renders the honest video-only indicator. */
  audioControlsSlot?: React.ReactNode;
  /** Main video surface (e.g. canvas or SubscriberVideoCanvas) */
  children: React.ReactNode;
  testId?: string;
}

export const VideoPlayerStage: React.FC<VideoPlayerStageProps> = ({
  title,
  isLive,
  isPrivate = false,
  connectionState,
  connectionLabel,
  statusDetail,
  resolutionLabel,
  codecLabel,
  isPaused = false,
  onTogglePause,
  theatreMode,
  onToggleTheatreMode,
  terminalOverlay = null,
  diagnosticsContent,
  audioControlsSlot,
  children,
  testId = 'video-player-stage',
}) => {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const [isFullscreen, setIsFullscreen] = useState(false);
  const [diagnosticsOpen, setDiagnosticsOpen] = useState(false);

  useEffect(() => {
    const handleFsChange = () => {
      setIsFullscreen(Boolean(document.fullscreenElement));
    };
    document.addEventListener('fullscreenchange', handleFsChange);
    return () => document.removeEventListener('fullscreenchange', handleFsChange);
  }, []);

  const handleToggleFullscreen = useCallback(() => {
    const el = containerRef.current;
    if (!el) return;
    if (document.fullscreenElement) {
      void document.exitFullscreen?.().catch(() => {});
    } else {
      void el.requestFullscreen?.().catch(() => {});
    }
  }, []);

  return (
    <div
      ref={containerRef}
      data-testid={testId}
      className="rounded-2xl bg-black border border-white/[0.1] overflow-hidden shadow-lg"
    >
      {/* 16:9 Distraction-Free Video Canvas */}
      <div
        className={`relative w-full bg-black flex items-center justify-center overflow-hidden ${
          theatreMode ? 'aspect-[21/9] max-h-[72vh] min-h-[300px]' : 'aspect-video'
        }`}
      >
        {children}

        {/* Subtle Top Status Bar (only unobtrusive status pills) */}
        <div className="absolute top-3 left-3 right-3 flex flex-wrap items-center justify-between gap-2 pointer-events-none">
          <div className="flex items-center gap-2 pointer-events-auto">
            {isLive && <LiveBadge size="md" />}
            <ConnectionStateBadge
              state={connectionState}
              label={connectionLabel}
            />
            {isPrivate && <AccessBadge isPrivate size="sm" />}
          </div>
          {(resolutionLabel || codecLabel) && (
            <div className="hidden sm:flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-black/70 border border-white/10 text-[11px] font-mono text-slate-200 tabular-nums">
              {codecLabel && <span>{codecLabel}</span>}
              {codecLabel && resolutionLabel && <span aria-hidden="true">·</span>}
              {resolutionLabel && <span>{resolutionLabel}</span>}
            </div>
          )}
        </div>

        {/* Terminal / Admission-Rejected / Ended / Unavailable Overlay */}
        {terminalOverlay && (
          <div
            role="status"
            aria-live="polite"
            data-testid={`player-overlay-${terminalOverlay.kind}`}
            className="absolute inset-0 bg-[#050609]/88 backdrop-blur-sm flex flex-col items-center justify-center p-6 text-center z-10"
          >
            <div
              className={`w-12 h-12 rounded-2xl flex items-center justify-center mb-3 ${
                terminalOverlay.kind === 'unauthorized'
                  ? 'bg-red-500/15 text-red-300 border border-red-500/30'
                  : 'bg-white/[0.08] text-slate-200 border border-white/15'
              }`}
              aria-hidden="true"
            >
              {terminalOverlay.kind === 'unauthorized' ? (
                <ShieldAlert className="w-6 h-6" />
              ) : (
                <WifiOff className="w-6 h-6" />
              )}
            </div>
            <h2 className="font-display text-lg sm:text-xl font-bold text-white">
              {terminalOverlay.heading}
            </h2>
            <p className="mt-1.5 text-sm text-slate-300 max-w-md leading-relaxed">
              {terminalOverlay.message}
            </p>
            {terminalOverlay.actionLabel && terminalOverlay.onAction && (
              <button
                type="button"
                onClick={terminalOverlay.onAction}
                className="mt-5 min-h-[44px] px-5 py-2.5 text-sm font-semibold rounded-xl bg-[#E11D48] hover:bg-[#BE123C] text-white transition-colors cursor-pointer"
              >
                {terminalOverlay.actionLabel}
              </button>
            )}
          </div>
        )}
      </div>

      {/* Accessible Player Control Bar */}
      <div
        role="toolbar"
        aria-label={`Playback controls for ${title}`}
        className="px-3 sm:px-4 py-2 bg-[#0E1016] border-t border-white/[0.08] flex flex-wrap items-center justify-between gap-2"
      >
        <div className="flex items-center gap-1.5">
          {onTogglePause && (
            <button
              type="button"
              onClick={onTogglePause}
              aria-label={isPaused ? 'Resume stream' : 'Pause stream'}
              aria-pressed={isPaused}
              className="min-w-[44px] min-h-[44px] px-3 inline-flex items-center justify-center gap-1.5 rounded-lg text-xs font-medium text-slate-100 hover:bg-white/[0.08] transition-colors cursor-pointer"
            >
              {isPaused ? (
                <>
                  <Play className="w-4 h-4 fill-current" aria-hidden="true" />
                  <span className="hidden sm:inline">Resume</span>
                </>
              ) : (
                <>
                  <Pause className="w-4 h-4" aria-hidden="true" />
                  <span className="hidden sm:inline">Pause</span>
                </>
              )}
            </button>
          )}

          {/* Audio controls slot (Deliverable B hook) or honest video-only indicator */}
          {audioControlsSlot ?? (
            <button
              type="button"
              disabled
              aria-label="Audio playback is not yet wired into the browser interface"
              title="Audio playback is not yet wired into the React browser interface (video-only WebCodecs bridge)"
              className="min-h-[44px] px-2.5 inline-flex items-center gap-1.5 rounded-lg text-xs text-slate-400 bg-white/[0.03] border border-white/[0.06] cursor-not-allowed"
            >
              <VolumeX className="w-4 h-4 text-slate-500 shrink-0" aria-hidden="true" />
              <span className="hidden md:inline">Video only · Audio not wired</span>
            </button>
          )}

          {statusDetail && (
            <span className="hidden lg:inline-block text-xs text-slate-400 truncate max-w-[260px] pl-1">
              {statusDetail}
            </span>
          )}
        </div>

        <div className="flex items-center gap-1">
          {diagnosticsContent && (
            <button
              type="button"
              onClick={() => setDiagnosticsOpen((prev) => !prev)}
              aria-expanded={diagnosticsOpen}
              aria-label="Stream statistics"
              aria-controls="player-diagnostics-panel"
              className="min-h-[44px] px-3 inline-flex items-center gap-1.5 rounded-lg text-xs font-medium text-slate-200 hover:bg-white/[0.08] transition-colors cursor-pointer"
            >
              <Activity className="w-4 h-4 text-blue-400" aria-hidden="true" />
              <span className="hidden sm:inline">Stream Stats</span>
              {diagnosticsOpen ? (
                <ChevronUp className="w-3.5 h-3.5" aria-hidden="true" />
              ) : (
                <ChevronDown className="w-3.5 h-3.5" aria-hidden="true" />
              )}
            </button>
          )}

          <button
            type="button"
            onClick={onToggleTheatreMode}
            aria-label={theatreMode ? 'Exit theatre mode' : 'Enter theatre mode'}
            aria-pressed={theatreMode}
            title={theatreMode ? 'Exit theatre mode' : 'Theatre mode'}
            className={`min-w-[44px] min-h-[44px] px-2.5 inline-flex items-center justify-center rounded-lg transition-colors cursor-pointer ${
              theatreMode
                ? 'bg-blue-500/20 text-blue-200'
                : 'text-slate-200 hover:bg-white/[0.08]'
            }`}
          >
            <RectangleHorizontal className="w-4 h-4" aria-hidden="true" />
          </button>

          <button
            type="button"
            onClick={handleToggleFullscreen}
            aria-label={isFullscreen ? 'Exit fullscreen' : 'Enter fullscreen'}
            aria-pressed={isFullscreen}
            title={isFullscreen ? 'Exit fullscreen' : 'Fullscreen'}
            className="min-w-[44px] min-h-[44px] px-2.5 inline-flex items-center justify-center rounded-lg text-slate-200 hover:bg-white/[0.08] transition-colors cursor-pointer"
          >
            {isFullscreen ? (
              <Minimize2 className="w-4 h-4" aria-hidden="true" />
            ) : (
              <Maximize2 className="w-4 h-4" aria-hidden="true" />
            )}
          </button>
        </div>
      </div>

      {/* Expandable Stream Diagnostics Panel */}
      {diagnosticsContent && diagnosticsOpen && (
        <div
          id="player-diagnostics-panel"
          className="px-4 py-4 bg-[#11131A] border-t border-white/[0.08]"
        >
          {diagnosticsContent}
        </div>
      )}
    </div>
  );
};
