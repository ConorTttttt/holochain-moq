import React, { useEffect, useRef } from 'react';
import { generateSyntheticLuma } from '../engine/wire';

interface FrameCanvasProps {
  frameIndex: number | null;
  frozen?: boolean;
  reconnecting?: boolean;
  errored?: boolean;
  ended?: boolean;
  label: string;
  width?: number;
  height?: number;
  testId?: string;
}

/**
 * Renders the deterministic 32x32 8-bit synthetic AV1 luma plane (`synthetic_luma(n)`)
 * onto an HTML canvas with crisp pixel scaling and subtle status overlay only when
 * waiting for a keyframe, reconnecting, or terminated.
 */
export const FrameCanvas: React.FC<FrameCanvasProps> = ({
  frameIndex,
  frozen = false,
  reconnecting = false,
  errored = false,
  ended = false,
  label,
  width = 160,
  height = 104,
  testId,
}) => {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    const srcW = 32;
    const srcH = 32;
    ctx.imageSmoothingEnabled = false;

    if (frameIndex === null) {
      ctx.fillStyle = '#0F172A';
      ctx.fillRect(0, 0, srcW, srcH);
      return;
    }

    const luma = generateSyntheticLuma(frameIndex, srcW, srcH);
    const imgData = ctx.createImageData(srcW, srcH);
    const data = imgData.data;

    for (let i = 0; i < luma.length; i++) {
      const yVal = luma[i];
      const r = Math.max(0, Math.min(255, Math.round(yVal * 0.9)));
      const g = Math.max(0, Math.min(255, Math.round(yVal * 0.98)));
      const b = Math.max(0, Math.min(255, Math.round(yVal * 1.04)));
      const idx = i * 4;
      data[idx] = errored ? Math.min(255, r + 48) : r;
      data[idx + 1] = errored ? Math.round(g * 0.55) : g;
      data[idx + 2] = errored ? Math.round(b * 0.55) : b;
      data[idx + 3] = 255;
    }

    ctx.putImageData(imgData, 0, 0);
  }, [frameIndex, errored]);

  return (
    <div
      className="relative overflow-hidden rounded-md border border-slate-200 bg-slate-950 shrink-0"
      style={{ width, height }}
      data-testid={testId}
    >
      <canvas
        ref={canvasRef}
        width={32}
        height={32}
        aria-label={label}
        className="w-full h-full block"
        style={{ imageRendering: 'pixelated' }}
      />
      {(frozen || reconnecting || errored || ended) && (
        <div className="absolute inset-0 bg-slate-950/75 flex flex-col items-center justify-center px-2 text-center">
          <span className="font-mono text-[11px] font-medium text-white">
            {errored
              ? 'Stream Aborted (Err)'
              : ended
              ? 'Clean End (Ok(None))'
              : reconnecting
              ? 'Reconnecting…'
              : 'Waiting for Keyframe'}
          </span>
        </div>
      )}
    </div>
  );
};
