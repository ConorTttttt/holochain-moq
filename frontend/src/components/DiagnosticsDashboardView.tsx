import React, { useEffect, useMemo, useState } from 'react';
import {
  Activity,
  AlertTriangle,
  Check,
  Copy,
  Download,
  RefreshCw,
  Server,
  ShieldCheck,
} from 'lucide-react';
import {
  BackendHealthProbe,
  OPERATION_CONTRACT_REGISTRY,
  OperationOrigin,
  RuntimeBackendMode,
} from '../services/backendContracts';
import {
  buildSanitizedDiagnosticReport,
  collectDiagnosticSnapshot,
} from '../engine/diagnostics';
import { PipelineSnapshot } from '../engine/simulation';
import { SocialPlaneState } from '../engine/socialPlane';
import { WebCodecsRuntimeState } from '../engine/webcodecs';
import { AppStateView, DiagnosticsResponse } from '../api/types';
import { RealBackendClient } from '../api/realBackendClient';
import { ProvenanceBadge } from './ui/StatusBadge';

interface DiagnosticsDashboardViewProps {
  backendMode: RuntimeBackendMode;
  backendUrl: string;
  healthProbe: BackendHealthProbe;
  probingHealth: boolean;
  pipeline: PipelineSnapshot;
  social: SocialPlaneState;
  mediaState: WebCodecsRuntimeState;
  realAppState?: AppStateView | null;
  onChangeBackendMode: (mode: RuntimeBackendMode) => void;
  onChangeBackendUrl: (url: string) => void;
  onRefreshHealthProbe: () => void;
}

const ORIGIN_LABELS: Record<OperationOrigin, { label: string; tone: string }> = {
  existing_real_backend: { label: 'Existing Real Backend', tone: 'text-emerald-400' },
  proposed_backend: { label: 'Proposed Backend', tone: 'text-blue-400' },
  simulated: { label: 'Simulated', tone: 'text-amber-300' },
  browser_local: { label: 'Browser-Local', tone: 'text-slate-300' },
};

export const DiagnosticsDashboardView: React.FC<DiagnosticsDashboardViewProps> = ({
  backendMode,
  backendUrl,
  healthProbe,
  probingHealth,
  pipeline,
  social,
  mediaState,
  realAppState = null,
  onChangeBackendMode,
  onChangeBackendUrl,
  onRefreshHealthProbe,
}) => {
  const [urlDraft, setUrlDraft] = useState(backendUrl);
  const [copiedJson, setCopiedJson] = useState(false);
  const [showJsonPreview, setShowJsonPreview] = useState(false);
  const [realDiagnostics, setRealDiagnostics] = useState<DiagnosticsResponse | null>(null);

  useEffect(() => {
    if (backendMode !== 'real_backend') {
      setRealDiagnostics(null);
      return;
    }
    let cancelled = false;
    const client = new RealBackendClient(backendUrl);
    const poll = async () => {
      try {
        const d = await client.getDiagnostics();
        if (!cancelled) setRealDiagnostics(d);
      } catch {
        if (!cancelled) setRealDiagnostics(null);
      }
    };
    void poll();
    const id = window.setInterval(() => {
      void poll();
    }, 2000);
    return () => {
      cancelled = true;
      window.clearInterval(id);
    };
  }, [backendMode, backendUrl]);

  const diagnosticSnapshot = useMemo(
    () =>
      collectDiagnosticSnapshot({
        backendMode,
        healthProbe,
        pipeline,
        social,
        mediaState,
        realAppState,
        realDiagnostics,
      }),
    [backendMode, healthProbe, pipeline, social, mediaState, realAppState, realDiagnostics]
  );

  const sanitizedReport = useMemo(
    () =>
      buildSanitizedDiagnosticReport({
        snapshot: diagnosticSnapshot,
        dhtMediaFrameCalls: backendMode === 'simulation' ? pipeline.holochainFrameCalls : null,
        dhtChatWrites: backendMode === 'simulation' ? social.dhtChatWrites : null,
        extraContext: backendMode === 'real_backend'
          ? { appState: realAppState?.state ?? 'unavailable' }
          : {
              activeCaptureSource: mediaState.sourceMode,
              webCodecsSupported: mediaState.supported,
              activeCodec: mediaState.activeCodec ?? 'none',
              topology: pipeline.config.topology,
              channelCount: social.channels.length,
            },
      }),
    [
      backendMode,
      diagnosticSnapshot,
      pipeline.holochainFrameCalls,
      pipeline.config.topology,
      social.dhtChatWrites,
      social.channels.length,
      mediaState.sourceMode,
      mediaState.supported,
      mediaState.activeCodec,
      realAppState?.state,
    ]
  );

  const serializedJson = useMemo(
    () => JSON.stringify(sanitizedReport, null, 2),
    [sanitizedReport]
  );

  const handleDownloadJson = () => {
    const blob = new Blob([serializedJson], { type: 'application/json' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = `holochain-moq-diagnostics-sanitized-${Date.now()}.json`;
    a.click();
    URL.revokeObjectURL(url);
  };

  const handleCopyJson = () => {
    void navigator.clipboard?.writeText(serializedJson).catch(() => {});
    setCopiedJson(true);
    window.setTimeout(() => setCopiedJson(false), 1800);
  };

  const groups = [
    'Holochain Control Plane',
    'MoQ Transport',
    'Media & WebCodecs',
    'Host Runtime',
  ] as const;

  return (
    <div className="space-y-6">
      {/* Page Header */}
      <section className="flex flex-col lg:flex-row lg:items-end justify-between gap-4 pb-5 border-b border-white/10">
        <div className="space-y-1.5 max-w-2xl">
          <p className="text-xs font-medium text-blue-400">
            Diagnostics &amp; Integration Contracts · Provenance-Tagged Telemetry
          </p>
          <h1 className="font-display text-2xl sm:text-3xl font-bold tracking-tight text-white text-balance">
            Network &amp; Media Diagnostics
          </h1>
          <p className="text-sm text-slate-400 leading-relaxed">
            Every metric is explicitly labelled as Measured, Estimated, Simulated, or Unavailable. Exported reports automatically strip private keys, credentials, watch tokens, and capability secrets.
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2.5 shrink-0">
          <button
            type="button"
            onClick={handleCopyJson}
            data-testid="copy-diagnostics-json-btn"
            className="inline-flex items-center gap-1.5 px-3.5 py-2 text-xs font-medium text-slate-200 bg-[#121721] hover:bg-white/[0.08] border border-white/10 rounded-lg transition-colors cursor-pointer"
          >
            {copiedJson ? (
              <Check className="w-3.5 h-3.5 text-emerald-400" aria-hidden="true" />
            ) : (
              <Copy className="w-3.5 h-3.5 text-slate-400" aria-hidden="true" />
            )}
            <span>{copiedJson ? 'Copied Sanitized JSON' : 'Copy Sanitized JSON'}</span>
          </button>
          <button
            type="button"
            onClick={handleDownloadJson}
            data-testid="export-diagnostics-btn"
            className="inline-flex items-center gap-1.5 px-4 py-2 text-xs font-semibold text-white bg-blue-600 hover:bg-blue-500 rounded-lg transition-colors cursor-pointer"
          >
            <Download className="w-3.5 h-3.5" aria-hidden="true" />
            <span>Export Sanitized Diagnostics</span>
          </button>
        </div>
      </section>

      {/* Runtime Backend Mode Switcher (Strict Real vs Simulation Separation) */}
      <section className="bg-[#121721] border border-white/10 rounded-xl p-5 space-y-4">
        <div className="flex flex-col lg:flex-row lg:items-center justify-between gap-4">
          <div className="space-y-1">
            <h2 className="font-display text-base font-semibold text-white flex items-center gap-2">
              <Server className="w-4 h-4 text-blue-400" aria-hidden="true" />
              <span>Backend Runtime Adapter Mode</span>
            </h2>
            <p className="text-xs text-slate-400 leading-relaxed max-w-2xl">
              Simulation Mode uses local browser workbench engines. Real Backend Mode connects only to the configured Rust/Holochain gateway and{' '}
              <strong className="text-slate-200">never silently falls back</strong> to simulated results when endpoints are unreachable.
            </p>
          </div>

          <div
            role="group"
            aria-label="Select backend runtime mode"
            className="inline-flex p-0.5 bg-[#0B0E14] border border-white/15 rounded-lg shrink-0 self-start"
          >
            <button
              type="button"
              onClick={() => onChangeBackendMode('simulation')}
              aria-pressed={backendMode === 'simulation'}
              data-testid="backend-mode-simulation"
              className={`px-3.5 py-1.5 text-xs font-medium rounded-md transition-colors whitespace-nowrap cursor-pointer ${
                backendMode === 'simulation'
                  ? 'bg-blue-600 text-white'
                  : 'text-slate-400 hover:text-white'
              }`}
            >
              Simulation Mode
            </button>
            <button
              type="button"
              onClick={() => onChangeBackendMode('real_backend')}
              aria-pressed={backendMode === 'real_backend'}
              data-testid="backend-mode-real"
              className={`px-3.5 py-1.5 text-xs font-medium rounded-md transition-colors whitespace-nowrap cursor-pointer ${
                backendMode === 'real_backend'
                  ? 'bg-amber-800 text-white'
                  : 'text-slate-400 hover:text-white'
              }`}
            >
              Real Backend Mode
            </button>
          </div>
        </div>

        {/* Optional Gateway URL Configuration for Real Backend Probing */}
        <form
          onSubmit={(e) => {
            e.preventDefault();
            onChangeBackendUrl(urlDraft.trim());
          }}
          className="flex flex-col sm:flex-row sm:items-center gap-2.5 pt-3 border-t border-white/10"
        >
          <label
            htmlFor="real-backend-url-input"
            className="text-xs text-slate-300 whitespace-nowrap"
          >
            Gateway Base URL (optional):
          </label>
          <input
            id="real-backend-url-input"
            type="url"
            value={urlDraft}
            onChange={(e) => setUrlDraft(e.target.value)}
            placeholder="http://127.0.0.1:8080 (or set VITE_BACKEND_URL)"
            className="flex-1 min-w-0 px-3 py-1.5 text-xs font-mono bg-[#0B0E14] border border-white/15 rounded-lg text-white placeholder:text-slate-500 focus:outline-none focus:ring-2 focus:ring-blue-500"
          />
          <button
            type="submit"
            className="px-3 py-1.5 text-xs font-medium text-slate-200 bg-white/[0.06] hover:bg-white/[0.12] border border-white/10 rounded-lg whitespace-nowrap cursor-pointer"
          >
            Apply URL
          </button>
          <button
            type="button"
            disabled={probingHealth}
            onClick={onRefreshHealthProbe}
            className="inline-flex items-center justify-center gap-1.5 px-3 py-1.5 text-xs font-medium text-white bg-blue-600 hover:bg-blue-500 rounded-lg whitespace-nowrap disabled:opacity-50 cursor-pointer"
          >
            <RefreshCw
              className={`w-3.5 h-3.5 ${probingHealth ? 'animate-spin' : ''}`}
              aria-hidden="true"
            />
            <span>Probe Health</span>
          </button>
        </form>

        {diagnosticSnapshot.warnings.length > 0 && (
          <div
            role="alert"
            className="space-y-1.5 p-3.5 rounded-lg bg-amber-500/10 border border-amber-500/30 text-xs text-amber-200"
          >
            {diagnosticSnapshot.warnings.map((w, i) => (
              <div key={i} className="flex items-start gap-2">
                <AlertTriangle className="w-4 h-4 text-amber-400 shrink-0 mt-0.5" aria-hidden="true" />
                <span>{w}</span>
              </div>
            ))}
          </div>
        )}
      </section>

      {/* Provenance Legend */}
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2 text-xs text-slate-300 px-1">
        <span className="font-medium text-white">Provenance:</span>
        <span className="inline-flex items-center gap-1.5">
          <ProvenanceBadge provenance="measured" />
          <span className="text-slate-400">real reading</span>
        </span>
        <span className="inline-flex items-center gap-1.5">
          <ProvenanceBadge provenance="estimated" />
          <span className="text-slate-400">derived</span>
        </span>
        <span className="inline-flex items-center gap-1.5">
          <ProvenanceBadge provenance="simulated" />
          <span className="text-slate-400">workbench sim</span>
        </span>
        <span className="inline-flex items-center gap-1.5">
          <ProvenanceBadge provenance="unavailable" />
          <span className="text-slate-400">not exposed</span>
        </span>
      </div>

      {/* 4 Telemetry Groups Covering All Requested Diagnostics */}
      <div className="grid grid-cols-1 xl:grid-cols-2 gap-6">
        {groups.map((group) => {
          const items = diagnosticSnapshot.metrics.filter((m) => m.group === group);
          return (
            <section
              key={group}
              className="bg-[#13161F] border border-white/[0.08] rounded-2xl p-5 space-y-3"
            >
              <h2 className="font-display text-sm font-semibold text-white flex items-center gap-2 pb-2 border-b border-white/[0.08]">
                <Activity className="w-4 h-4 text-blue-400" aria-hidden="true" />
                <span>{group}</span>
              </h2>
              <dl className="divide-y divide-white/[0.06]">
                {items.map((metric) => (
                  <div
                    key={metric.id}
                    className="py-3 first:pt-1 last:pb-0 space-y-1"
                  >
                    <dt className="text-xs font-medium text-slate-200">{metric.label}</dt>
                    <dd className="space-y-1">
                      <div className="flex flex-wrap items-center gap-2.5">
                        <span className="font-mono text-xs font-semibold text-white tabular-nums">{metric.value}</span>
                        <ProvenanceBadge provenance={metric.provenance} />
                      </div>
                      <p className="text-[11px] text-slate-400 leading-relaxed">{metric.detail}</p>
                    </dd>
                  </div>
                ))}
              </dl>
            </section>
          );
        })}
      </div>

      {/* Sanitized Export Preview Drawer */}
      <section className="bg-[#121721] border border-white/10 rounded-xl p-5 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2">
            <ShieldCheck className="w-4 h-4 text-emerald-400" aria-hidden="true" />
            <h2 className="font-display text-sm font-semibold text-white">
              Sanitized Diagnostic Report Policy &amp; Preview
            </h2>
          </div>
          <button
            type="button"
            onClick={() => setShowJsonPreview((v) => !v)}
            data-testid="toggle-sanitized-preview-btn"
            className="text-xs font-medium text-blue-400 hover:text-blue-300 cursor-pointer"
          >
            {showJsonPreview ? 'Hide JSON Preview' : 'Inspect Redacted JSON Preview'}
          </button>
        </div>
        <p className="text-xs text-slate-400 leading-relaxed">
          {sanitizedReport.redactionPolicy}
        </p>
        {showJsonPreview && (
          <pre
            data-testid="sanitized-json-preview"
            tabIndex={0}
            aria-label="Sanitized JSON preview"
            className="p-4 rounded-lg bg-[#0B0E14] border border-white/10 font-mono text-[11px] text-slate-300 overflow-x-auto max-h-80"
          >
            {serializedJson}
          </pre>
        )}
      </section>

      {/* Frontend-to-Backend Integration Contract Matrix */}
      <section className="bg-[#121721] border border-white/10 rounded-xl p-5 space-y-4">
        <div className="space-y-1">
          <h2 className="font-display text-base font-semibold text-white">
            Frontend Integration Contract Registry
          </h2>
          <p className="text-xs text-slate-400">
            Explicit separation of Existing Real Backend, Proposed Backend, Simulated, and Browser-Local operations. Arbitrary Holochain zome calls are never exposed to the browser.
          </p>
        </div>

        <div className="overflow-x-auto" tabIndex={0} role="region" aria-label="Frontend integration contracts">
          <table className="w-full text-left border-collapse text-xs">
            <thead>
              <tr className="border-b border-white/10 text-slate-400 font-mono text-[11px]">
                <th className="py-2 pr-4 font-medium">Operation</th>
                <th className="py-2 pr-4 font-medium">Plane</th>
                <th className="py-2 pr-4 font-medium">Status</th>
                <th className="py-2 pr-4 font-medium">Endpoint / Surface</th>
                <th className="py-2 font-medium">Error Cases</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-white/5">
              {OPERATION_CONTRACT_REGISTRY.map((spec) => {
                const origin = ORIGIN_LABELS[spec.status];
                return (
                  <tr key={spec.id} className="align-top">
                    <td className="py-2.5 pr-4">
                      <div className="font-medium text-slate-100">{spec.name}</div>
                      <div className="text-[11px] text-slate-400 mt-0.5">
                        {spec.notes}
                      </div>
                    </td>
                    <td className="py-2.5 pr-4 text-slate-300 whitespace-nowrap">
                      {spec.plane}
                    </td>
                    <td
                      className={`py-2.5 pr-4 font-mono text-[11px] whitespace-nowrap ${origin.tone}`}
                    >
                      {origin.label}
                    </td>
                    <td className="py-2.5 pr-4 font-mono text-[11px] text-slate-300">
                      {spec.endpointOrApi}
                    </td>
                    <td className="py-2.5 font-mono text-[11px] text-slate-400">
                      {spec.errorCases}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      </section>
    </div>
  );
};
