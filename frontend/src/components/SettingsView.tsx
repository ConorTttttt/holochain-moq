import React, { useState } from 'react';
import {
  Activity,
  FlaskConical,
  Monitor,
  Radio,
  Server,
  ShieldCheck,
  User,
  Wrench,
} from 'lucide-react';
import { BackendHealthProbe, RuntimeBackendMode } from '../services/backendContracts';
import { BackendModeBadge } from './ui/StatusBadge';

export interface SettingsViewProps {
  backendMode: RuntimeBackendMode;
  backendUrl: string;
  healthProbe: BackendHealthProbe;
  theatreModeDefault: boolean;
  onChangeBackendMode: (mode: RuntimeBackendMode) => void;
  onChangeBackendUrl: (url: string) => void;
  onChangeTheatreModeDefault: (enabled: boolean) => void;
  onOpenProfileModal: () => void;
  onOpenDiagnostics: () => void;
  onOpenLabs: () => void;
  onOpenWorkbench: () => void;
}

export const SettingsView: React.FC<SettingsViewProps> = ({
  backendMode,
  backendUrl,
  healthProbe,
  theatreModeDefault,
  onChangeBackendMode,
  onChangeBackendUrl,
  onChangeTheatreModeDefault,
  onOpenProfileModal,
  onOpenDiagnostics,
  onOpenLabs,
  onOpenWorkbench,
}) => {
  const [urlDraft, setUrlDraft] = useState(backendUrl);
  const [savedNotice, setSavedNotice] = useState(false);
  const isReal = backendMode === 'real_backend';

  return (
    <div className="max-w-3xl space-y-6">
      <header className="space-y-1.5 pb-4 border-b border-white/[0.08]">
        <h1 className="font-display text-2xl sm:text-3xl font-bold tracking-tight text-white">
          Settings
        </h1>
        <p className="text-sm text-slate-300">
          Configure your connection mode, viewing preferences, channel profile, and advanced developer tools.
        </p>
      </header>

      {/* Connection & Backend Mode */}
      <section className="rounded-2xl bg-[#13161F] border border-white/[0.08] p-5 sm:p-6 space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h2 className="font-display text-base font-semibold text-white">
              Runtime Connection Mode
            </h2>
            <p className="text-xs text-slate-300 mt-0.5">
              Choose between the local browser simulation and a live Holochain MoQ app-web backend.
            </p>
          </div>
          <BackendModeBadge isRealBackend={isReal} />
        </div>

        <div
          role="group"
          aria-label="Runtime connection mode"
          className="grid grid-cols-1 sm:grid-cols-2 gap-3"
        >
          <button
            type="button"
            onClick={() => onChangeBackendMode('simulation')}
            aria-pressed={!isReal}
            className={`min-h-[64px] p-4 rounded-xl border text-left transition-colors cursor-pointer ${
              !isReal
                ? 'bg-amber-500/12 border-amber-500/40 text-white'
                : 'bg-[#0E1016] border-white/[0.08] text-slate-300 hover:border-white/20'
            }`}
          >
            <div className="flex items-center gap-2 font-semibold text-sm">
              <Radio className="w-4 h-4 text-amber-300" aria-hidden="true" />
              <span>Simulation Mode</span>
            </div>
            <p className="text-xs text-slate-300 mt-1">
              Runs locally in-browser with sample channels and deterministic protocol scenarios.
            </p>
          </button>

          <button
            type="button"
            onClick={() => onChangeBackendMode('real_backend')}
            aria-pressed={isReal}
            className={`min-h-[64px] p-4 rounded-xl border text-left transition-colors cursor-pointer ${
              isReal
                ? 'bg-emerald-500/12 border-emerald-500/40 text-white'
                : 'bg-[#0E1016] border-white/[0.08] text-slate-300 hover:border-white/20'
            }`}
          >
            <div className="flex items-center gap-2 font-semibold text-sm">
              <Server className="w-4 h-4 text-emerald-300" aria-hidden="true" />
              <span>Real Backend Mode</span>
            </div>
            <p className="text-xs text-slate-300 mt-1">
              Connects strictly to your local Holochain conductor and MoQ gateway. Never falls back to simulated data.
            </p>
          </button>
        </div>

        <form
          onSubmit={(e) => {
            e.preventDefault();
            onChangeBackendUrl(urlDraft.trim());
            setSavedNotice(true);
            window.setTimeout(() => setSavedNotice(false), 2000);
          }}
          className="pt-3 border-t border-white/[0.08] space-y-2"
        >
          <label
            htmlFor="settings-backend-url"
            className="block text-xs font-medium text-slate-200"
          >
            Backend Gateway Base URL (optional; leave blank for same-origin `/api` proxy)
          </label>
          <div className="flex flex-col sm:flex-row gap-2">
            <input
              id="settings-backend-url"
              type="url"
              value={urlDraft}
              onChange={(e) => setUrlDraft(e.target.value)}
              placeholder="http://127.0.0.1:4480"
              className="flex-1 min-h-[44px] px-3.5 text-sm font-mono rounded-xl bg-[#0A0B0F] border border-white/[0.14] text-white placeholder:text-slate-500"
            />
            <button
              type="submit"
              className="min-h-[44px] px-5 rounded-xl text-sm font-semibold bg-blue-600 hover:bg-blue-500 text-white transition-colors cursor-pointer"
            >
              {savedNotice ? 'Saved' : 'Apply URL'}
            </button>
          </div>
          <p className="text-xs text-slate-400">
            Status: <span className="text-slate-200">{healthProbe.detail}</span>
          </p>
        </form>
      </section>

      {/* Viewing & Playback Preferences */}
      <section className="rounded-2xl bg-[#13161F] border border-white/[0.08] p-5 sm:p-6 space-y-4">
        <h2 className="font-display text-base font-semibold text-white flex items-center gap-2">
          <Monitor className="w-4 h-4 text-blue-400" aria-hidden="true" />
          <span>Playback &amp; Interface</span>
        </h2>

        <label className="flex items-center justify-between gap-4 min-h-[44px] cursor-pointer">
          <div>
            <span className="text-sm font-medium text-white block">
              Default to Theatre Mode on Watch pages
            </span>
            <span className="text-xs text-slate-400 block">
              Expands the video player stage to wide cinema proportions automatically.
            </span>
          </div>
          <input
            type="checkbox"
            checked={theatreModeDefault}
            onChange={(e) => onChangeTheatreModeDefault(e.target.checked)}
            className="w-5 h-5 accent-[#E11D48] rounded cursor-pointer"
          />
        </label>

        <div className="pt-3 border-t border-white/[0.08] flex items-center justify-between gap-4">
          <div>
            <p className="text-sm font-medium text-white">Channel Identity &amp; Profile</p>
            <p className="text-xs text-slate-400">
              Update your display name, biography, avatar URL, and social links.
            </p>
          </div>
          <button
            type="button"
            onClick={onOpenProfileModal}
            className="min-h-[44px] px-4 rounded-xl text-xs font-semibold bg-white/[0.07] hover:bg-white/[0.12] text-white border border-white/12 inline-flex items-center gap-2 transition-colors cursor-pointer shrink-0"
          >
            <User className="w-4 h-4" aria-hidden="true" />
            <span>Edit Profile</span>
          </button>
        </div>
      </section>

      {/* Advanced Developer Tools */}
      <section className="rounded-2xl bg-[#13161F] border border-white/[0.08] p-5 sm:p-6 space-y-4">
        <div className="flex items-center gap-2">
          <ShieldCheck className="w-4 h-4 text-slate-300" aria-hidden="true" />
          <h2 className="font-display text-base font-semibold text-white">
            Advanced &amp; Developer Tools
          </h2>
        </div>
        <p className="text-xs text-slate-300 leading-relaxed">
          Inspect provenance-tagged telemetry, export sanitized diagnostic bundles, or switch to the technical Developer Workbench.
        </p>

        <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
          <button
            type="button"
            onClick={onOpenDiagnostics}
            className="min-h-[44px] p-3.5 rounded-xl bg-[#0E1016] hover:bg-white/[0.06] border border-white/[0.08] text-left transition-colors cursor-pointer"
          >
            <Activity className="w-4 h-4 text-blue-400 mb-1.5" aria-hidden="true" />
            <span className="block text-sm font-semibold text-white">Diagnostics</span>
            <span className="block text-xs text-slate-400 mt-0.5">Telemetry &amp; health</span>
          </button>

          <button
            type="button"
            onClick={onOpenLabs}
            className="min-h-[44px] p-3.5 rounded-xl bg-[#0E1016] hover:bg-white/[0.06] border border-white/[0.08] text-left transition-colors cursor-pointer"
          >
            <FlaskConical className="w-4 h-4 text-purple-400 mb-1.5" aria-hidden="true" />
            <span className="block text-sm font-semibold text-white">Protocol Labs</span>
            <span className="block text-xs text-slate-400 mt-0.5">Roadmap &amp; architecture</span>
          </button>

          <button
            type="button"
            onClick={onOpenWorkbench}
            className="min-h-[44px] p-3.5 rounded-xl bg-[#0E1016] hover:bg-white/[0.06] border border-white/[0.08] text-left transition-colors cursor-pointer"
          >
            <Wrench className="w-4 h-4 text-emerald-400 mb-1.5" aria-hidden="true" />
            <span className="block text-sm font-semibold text-white">Workbench</span>
            <span className="block text-xs text-slate-400 mt-0.5">Pipeline, TLS &amp; Wire</span>
          </button>
        </div>
      </section>
    </div>
  );
};
