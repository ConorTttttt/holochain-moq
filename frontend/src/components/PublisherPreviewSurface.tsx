import React, { useEffect, useRef } from 'react';
import {
  CaptureSourceMode,
  WebCodecsMediaController,
} from '../engine/webcodecs';
import { FrameCanvas } from './FrameCanvas';

interface PublisherPreviewSurfaceProps {
  controller: WebCodecsMediaController | null;
  sourceMode: CaptureSourceMode;
  fallbackFrameIndex: number;
  ended?: boolean;
  errored?: boolean;
  width?: number;
  height?: number;
  darkBorder?: boolean;
  testId?: string;
}

/**
 * Renders the broadcaster's live local capture preview:
 * - Webcam / Screen Share: live <video> bound to the active MediaStream
 * - Synthetic: live <canvas> fed directly into the WebCodecs VideoEncoder
 */
export const PublisherPreviewSurface: React.FC<PublisherPreviewSurfaceProps> = ({
  controller,
  sourceMode,
  fallbackFrameIndex,
  ended = false,
  errored = false,
  width = 152,
  height = 88,
  darkBorder = false,
  testId = 'publisher-canvas',
}) => {
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);

  const webCodecsSupported = controller?.getState().supported ?? false;
  const activeStream = controller?.getActiveMediaStream() ?? null;
  const showLiveMediaVideo =
    (sourceMode === 'webcam' || sourceMode === 'screen') && activeStream !== null;

  useEffect(() => {
    const videoEl = videoRef.current;
    if (!videoEl) return;
    if (showLiveMediaVideo && activeStream) {
      if (videoEl.srcObject !== activeStream) {
        videoEl.srcObject = activeStream;
      }
      void videoEl.play().catch(() => {});
    } else {
      videoEl.srcObject = null;
    }
  }, [showLiveMediaVideo, activeStream]);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!controller || !webCodecsSupported || showLiveMediaVideo || !canvas) {
      return;
    }
    return controller.registerPreviewCanvas(canvas);
  }, [controller, webCodecsSupported, showLiveMediaVideo]);

  if (!controller || (!webCodecsSupported && !showLiveMediaVideo)) {
    return (
      <FrameCanvas
        frameIndex={fallbackFrameIndex}
        ended={ended}
        errored={errored}
        label="Publisher local capture preview"
        width={width}
        height={height}
        testId={testId}
      />
    );
  }

  const badgeText =
    sourceMode === 'webcam'
      ? 'CAM LIVE'
      : sourceMode === 'screen'
      ? 'SCREEN'
      : 'SYNTH';

  return (
    <div
      className={`relative rounded-lg overflow-hidden bg-[#0c1220] border shrink-0 ${
        errored
          ? 'border-red-500'
          : darkBorder
          ? 'border-white/15'
          : 'border-slate-200'
      }`}
      style={{ width, height }}
    >
      {showLiveMediaVideo ? (
        <video
          ref={videoRef}
          autoPlay
          playsInline
          muted
          aria-label={`Live ${sourceMode} local preview`}
          data-testid={testId}
          className={`block w-full h-full ${
            sourceMode === 'screen' ? 'object-contain bg-black' : 'object-cover'
          } ${ended || errored ? 'opacity-40' : ''}`}
        />
      ) : (
        <canvas
          ref={canvasRef}
          width={320}
          height={180}
          role="img"
          aria-label="Live synthetic local preview"
          data-testid={testId}
          className={`block w-full h-full object-cover ${
            ended || errored ? 'opacity-40' : ''
          }`}
        />
      )}

      <div className="absolute top-1 left-1 px-1.5 py-0.5 rounded bg-black/75 font-mono text-[9px] font-semibold text-slate-100 pointer-events-none">
        {badgeText}
      </div>

      {errored && (
        <div className="absolute inset-0 bg-red-950/75 flex items-center justify-center">
          <span className="font-mono text-[10px] font-semibold text-red-200">
            ABORTED
          </span>
        </div>
      )}

      {ended && !errored && (
        <div className="absolute inset-0 bg-slate-950/75 flex items-center justify-center">
          <span className="font-mono text-[10px] font-semibold text-slate-200">
            ENDED
          </span>
        </div>
      )}
    </div>
  );
};
