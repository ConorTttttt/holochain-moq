import React, { useEffect, useRef } from 'react';
import { WebCodecsMediaController } from '../engine/webcodecs';
import { FrameCanvas } from './FrameCanvas';

interface SubscriberVideoCanvasProps {
  controller: WebCodecsMediaController | null;
  subscriberId: string;
  fallbackFrameIndex: number | null;
  frozen?: boolean;
  reconnecting?: boolean;
  errored?: boolean;
  ended?: boolean;
  label: string;
  width?: number;
  height?: number;
  className?: string;
  testId?: string;
}

/**
 * Renders real WebCodecs VideoDecoder frames for a specific subscriber onto a <canvas>.
 * When RecoveringDecoder discards delta frames after sequence loss, no new chunks are
 * passed to this subscriber's VideoDecoder, so the canvas visibly freezes on the last
 * decoded frame until the publisher emits a forced keyframe.
 */
export const SubscriberVideoCanvas: React.FC<SubscriberVideoCanvasProps> = ({
  controller,
  subscriberId,
  fallbackFrameIndex,
  frozen = false,
  reconnecting = false,
  errored = false,
  ended = false,
  label,
  width = 144,
  height = 82,
  className = '',
  testId,
}) => {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const webCodecsSupported = controller?.getState().supported ?? false;

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!controller || !webCodecsSupported || !canvas) return;
    return controller.registerSubscriberCanvas(subscriberId, canvas);
  }, [controller, webCodecsSupported, subscriberId]);

  if (!controller || !webCodecsSupported) {
    return (
      <FrameCanvas
        frameIndex={fallbackFrameIndex}
        frozen={frozen}
        reconnecting={reconnecting}
        errored={errored}
        ended={ended}
        label={label}
        width={width}
        height={height}
        testId={testId}
      />
    );
  }

  return (
    <div
      className={`relative rounded-lg overflow-hidden bg-[#0c1220] border shrink-0 ${
        frozen
          ? 'border-amber-500 ring-2 ring-amber-400/50'
          : reconnecting
          ? 'border-blue-500'
          : errored
          ? 'border-red-500'
          : 'border-slate-200'
      } ${className}`}
      style={className ? undefined : { width, height }}
    >
      <canvas
        ref={canvasRef}
        width={320}
        height={180}
        role="img"
        aria-label={label}
        data-testid={testId}
        className={`block w-full h-full object-cover ${
          errored || ended ? 'opacity-40' : ''
        }`}
      />

      {frozen && !reconnecting && !errored && !ended && (
        <div className="absolute inset-x-0 bottom-0 bg-amber-950/90 text-amber-200 font-mono text-[9px] font-semibold tracking-wide text-center py-0.5 px-1">
          FROZEN · WAIT KEY
        </div>
      )}

      {reconnecting && (
        <div className="absolute inset-0 bg-slate-950/75 flex items-center justify-center">
          <span className="font-mono text-[10px] font-semibold text-blue-300">
            RECONNECTING
          </span>
        </div>
      )}

      {errored && (
        <div className="absolute inset-0 bg-red-950/75 flex items-center justify-center">
          <span className="font-mono text-[10px] font-semibold text-red-200">
            ERR · ABORTED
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
