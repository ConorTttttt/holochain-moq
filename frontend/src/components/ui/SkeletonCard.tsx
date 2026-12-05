import React from 'react';

export const StreamCardSkeleton: React.FC = () => (
  <div
    aria-hidden="true"
    className="rounded-2xl bg-[#13161F] border border-white/[0.08] overflow-hidden"
  >
    <div className="aspect-video bg-white/[0.05] motion-safe:animate-pulse" />
    <div className="p-4 flex items-start gap-3">
      <div className="w-10 h-10 rounded-full bg-white/[0.07] shrink-0 motion-safe:animate-pulse" />
      <div className="flex-1 space-y-2">
        <div className="h-4 w-4/5 rounded bg-white/[0.07] motion-safe:animate-pulse" />
        <div className="h-3 w-1/2 rounded bg-white/[0.05] motion-safe:animate-pulse" />
        <div className="h-3 w-2/3 rounded bg-white/[0.04] motion-safe:animate-pulse" />
      </div>
    </div>
  </div>
);

export const StreamGridSkeleton: React.FC<{ count?: number; label?: string }> = ({
  count = 6,
  label = 'Loading live broadcasts...',
}) => (
  <div role="status" aria-busy="true" aria-label={label}>
    <span className="sr-only">{label}</span>
    <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-5">
      {Array.from({ length: count }).map((_, idx) => (
        <StreamCardSkeleton key={idx} />
      ))}
    </div>
  </div>
);
