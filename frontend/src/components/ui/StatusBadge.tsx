import React from 'react';
import { Globe, Lock, Radio, Server, Wifi, WifiOff, RefreshCw, ShieldAlert } from 'lucide-react';
import type { MetricProvenance } from '../../services/backendContracts';

export const LiveBadge: React.FC<{
  label?: string;
  size?: 'sm' | 'md';
  className?: string;
}> = ({ label = 'LIVE', size = 'sm', className = '' }) => (
  <span
    className={`inline-flex items-center gap-1.5 font-semibold tracking-wide uppercase rounded-full bg-[#E11D48] text-white shadow-sm select-none ${
      size === 'sm' ? 'px-2 py-0.5 text-[11px]' : 'px-2.5 py-1 text-xs'
    } ${className}`}
  >
    <span
      aria-hidden="true"
      className="w-1.5 h-1.5 rounded-full bg-white motion-safe:animate-pulse"
    />
    <span>{label}</span>
  </span>
);

export const AccessBadge: React.FC<{
  isPrivate: boolean;
  size?: 'sm' | 'md';
  className?: string;
}> = ({ isPrivate, size = 'sm', className = '' }) => (
  <span
    className={`inline-flex items-center gap-1 font-medium rounded-full border select-none ${
      size === 'sm' ? 'px-2 py-0.5 text-[11px]' : 'px-2.5 py-1 text-xs'
    } ${
      isPrivate
        ? 'bg-amber-500/15 text-amber-200 border-amber-500/30'
        : 'bg-white/[0.06] text-slate-200 border-white/12'
    } ${className}`}
  >
    {isPrivate ? (
      <>
        <Lock className="w-3 h-3 shrink-0" aria-hidden="true" />
        <span>Invite-only</span>
      </>
    ) : (
      <>
        <Globe className="w-3 h-3 shrink-0" aria-hidden="true" />
        <span>Public</span>
      </>
    )}
  </span>
);

export const BackendModeBadge: React.FC<{
  isRealBackend: boolean;
  compact?: boolean;
  className?: string;
}> = ({ isRealBackend, compact = false, className = '' }) => (
  <span
    className={`inline-flex items-center gap-1.5 font-medium rounded-full border select-none whitespace-nowrap ${
      compact ? 'px-2 py-0.5 text-[11px]' : 'px-2.5 py-1 text-xs'
    } ${
      isRealBackend
        ? 'bg-emerald-500/12 text-emerald-200 border-emerald-500/30'
        : 'bg-amber-500/12 text-amber-200 border-amber-500/30'
    } ${className}`}
  >
    {isRealBackend ? (
      <>
        <Server className="w-3 h-3 shrink-0" aria-hidden="true" />
        <span>Real Backend</span>
      </>
    ) : (
      <>
        <Radio className="w-3 h-3 shrink-0" aria-hidden="true" />
        <span>Simulation</span>
      </>
    )}
  </span>
);

const PROVENANCE_CONFIG: Record<
  MetricProvenance,
  { label: string; classes: string }
> = {
  measured: {
    label: 'Measured',
    classes: 'bg-emerald-500/12 text-emerald-300 border-emerald-500/30',
  },
  estimated: {
    label: 'Estimated',
    classes: 'bg-blue-500/12 text-blue-300 border-blue-500/30',
  },
  simulated: {
    label: 'Simulated',
    classes: 'bg-amber-500/12 text-amber-200 border-amber-500/30',
  },
  unavailable: {
    label: 'Unavailable',
    classes: 'bg-slate-500/15 text-slate-300 border-slate-500/30',
  },
};

export const ProvenanceBadge: React.FC<{
  provenance: MetricProvenance;
  className?: string;
}> = ({ provenance, className = '' }) => {
  const cfg = PROVENANCE_CONFIG[provenance];
  return (
    <span
      className={`inline-flex items-center px-2 py-0.5 text-[11px] font-medium rounded-full border select-none whitespace-nowrap ${cfg.classes} ${className}`}
    >
      {cfg.label}
    </span>
  );
};

export type ConnectionBadgeState =
  | 'connected'
  | 'connecting'
  | 'reconnecting'
  | 'ended'
  | 'expired'
  | 'unauthorized'
  | 'offline';

export const ConnectionStateBadge: React.FC<{
  state: ConnectionBadgeState;
  label?: string;
  className?: string;
}> = ({ state, label, className = '' }) => {
  const styles: Record<
    ConnectionBadgeState,
    { text: string; classes: string; icon: React.ReactNode }
  > = {
    connected: {
      text: label ?? 'Connected',
      classes: 'bg-emerald-500/15 text-emerald-200 border-emerald-500/30',
      icon: <Wifi className="w-3 h-3 shrink-0" aria-hidden="true" />,
    },
    connecting: {
      text: label ?? 'Connecting',
      classes: 'bg-blue-500/15 text-blue-200 border-blue-500/30',
      icon: (
        <RefreshCw
          className="w-3 h-3 shrink-0 motion-safe:animate-spin"
          aria-hidden="true"
        />
      ),
    },
    reconnecting: {
      text: label ?? 'Reconnecting',
      classes: 'bg-amber-500/15 text-amber-200 border-amber-500/30',
      icon: (
        <RefreshCw
          className="w-3 h-3 shrink-0 motion-safe:animate-spin"
          aria-hidden="true"
        />
      ),
    },
    ended: {
      text: label ?? 'Stream Ended',
      classes: 'bg-slate-500/20 text-slate-200 border-slate-500/35',
      icon: <WifiOff className="w-3 h-3 shrink-0" aria-hidden="true" />,
    },
    expired: {
      text: label ?? 'Expired',
      classes: 'bg-slate-500/20 text-slate-200 border-slate-500/35',
      icon: <WifiOff className="w-3 h-3 shrink-0" aria-hidden="true" />,
    },
    unauthorized: {
      text: label ?? 'Admission Rejected',
      classes: 'bg-red-500/15 text-red-200 border-red-500/35',
      icon: <ShieldAlert className="w-3 h-3 shrink-0" aria-hidden="true" />,
    },
    offline: {
      text: label ?? 'Offline',
      classes: 'bg-slate-500/15 text-slate-300 border-slate-500/30',
      icon: <WifiOff className="w-3 h-3 shrink-0" aria-hidden="true" />,
    },
  };

  const s = styles[state];
  return (
    <span
      className={`inline-flex items-center gap-1.5 px-2.5 py-0.5 text-[11px] font-medium rounded-full border select-none whitespace-nowrap ${s.classes} ${className}`}
    >
      {s.icon}
      <span>{s.text}</span>
    </span>
  );
};
