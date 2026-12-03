import React from 'react';

export interface EmptyStateProps {
  icon: React.ReactNode;
  title: string;
  description: string;
  tone?: 'neutral' | 'warning' | 'error';
  primaryAction?: {
    label: string;
    onClick: () => void;
    disabled?: boolean;
    testId?: string;
  };
  secondaryAction?: {
    label: string;
    onClick: () => void;
    disabled?: boolean;
    testId?: string;
  };
  testId?: string;
  className?: string;
}

export const EmptyState: React.FC<EmptyStateProps> = ({
  icon,
  title,
  description,
  tone = 'neutral',
  primaryAction,
  secondaryAction,
  testId,
  className = '',
}) => {
  const toneRing =
    tone === 'error'
      ? 'border-red-500/30 bg-red-500/[0.06]'
      : tone === 'warning'
        ? 'border-amber-500/30 bg-amber-500/[0.06]'
        : 'border-white/[0.08] bg-[#13161F]';

  const iconBg =
    tone === 'error'
      ? 'bg-red-500/15 text-red-300'
      : tone === 'warning'
        ? 'bg-amber-500/15 text-amber-300'
        : 'bg-white/[0.06] text-slate-300';

  return (
    <section
      data-testid={testId}
      className={`rounded-2xl border p-8 sm:p-10 text-center flex flex-col items-center justify-center gap-4 ${toneRing} ${className}`}
    >
      <div
        className={`w-12 h-12 rounded-xl flex items-center justify-center ${iconBg}`}
        aria-hidden="true"
      >
        {icon}
      </div>
      <div className="space-y-1.5 max-w-md">
        <h2 className="font-display text-lg font-semibold text-white">{title}</h2>
        <p className="text-sm text-slate-300 leading-relaxed">{description}</p>
      </div>
      {(primaryAction || secondaryAction) && (
        <div className="flex flex-wrap items-center justify-center gap-3 pt-1">
          {primaryAction && (
            <button
              type="button"
              onClick={primaryAction.onClick}
              disabled={primaryAction.disabled}
              data-testid={primaryAction.testId}
              className="min-h-[44px] px-5 py-2.5 text-sm font-semibold rounded-xl bg-[#E11D48] hover:bg-[#BE123C] text-white transition-colors cursor-pointer disabled:opacity-50"
            >
              {primaryAction.label}
            </button>
          )}
          {secondaryAction && (
            <button
              type="button"
              onClick={secondaryAction.onClick}
              disabled={secondaryAction.disabled}
              data-testid={secondaryAction.testId}
              className="min-h-[44px] px-4 py-2.5 text-sm font-medium rounded-xl bg-white/[0.07] hover:bg-white/[0.12] text-slate-100 border border-white/12 transition-colors cursor-pointer disabled:opacity-50"
            >
              {secondaryAction.label}
            </button>
          )}
        </div>
      )}
    </section>
  );
};
