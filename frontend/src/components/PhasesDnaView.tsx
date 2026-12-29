import React, { useState } from 'react';
import { Check, Copy, ShieldCheck, ShieldX } from 'lucide-react';
import {
  CRATE_BOUNDARIES,
  HOLOCHAIN_SKILL_PATTERNS,
  PHASES,
  PhaseRecord,
} from '../engine/catalog';
import { PipelineSnapshot } from '../engine/simulation';
import { SocialPlaneState } from '../engine/socialPlane';

interface PhasesDnaViewProps {
  snapshot: PipelineSnapshot;
  social?: SocialPlaneState;
}

type PhaseFilter = 'all' | PhaseRecord['category'];

const FILTER_OPTIONS: { id: PhaseFilter; label: string }[] = [
  { id: 'all', label: 'All Phases' },
  { id: 'control-plane', label: 'Control Plane' },
  { id: 'transport', label: 'MoQ Transport' },
  { id: 'media', label: 'Video & Capture' },
  { id: 'recovery', label: 'Recovery' },
  { id: 'phase7', label: 'Phase 7+' },
  { id: 'phase8', label: 'Phase 8' },
];

export const PhasesDnaView: React.FC<PhasesDnaViewProps> = ({ snapshot, social }) => {
  const [filter, setFilter] = useState<PhaseFilter>('all');
  const [selectedCrateName, setSelectedCrateName] = useState<string>('crates/relay');
  const [selectedPatternId, setSelectedPatternId] = useState<string>(
    HOLOCHAIN_SKILL_PATTERNS[0].id
  );
  const [copiedId, setCopiedId] = useState<string | null>(null);

  const filteredPhases =
    filter === 'all'
      ? PHASES
      : PHASES.filter((p) => p.category === filter);

  const selectedCrate =
    CRATE_BOUNDARIES.find((c) => c.name === selectedCrateName) ??
    CRATE_BOUNDARIES[0];

  const selectedPattern =
    HOLOCHAIN_SKILL_PATTERNS.find((p) => p.id === selectedPatternId) ??
    HOLOCHAIN_SKILL_PATTERNS[0];

  const handleCopy = (id: string, text: string) => {
    if (navigator.clipboard?.writeText) {
      navigator.clipboard.writeText(text).catch(() => {});
    }
    setCopiedId(id);
    window.setTimeout(() => {
      setCopiedId((prev) => (prev === id ? null : prev));
    }, 1800);
  };

  // Compute live measured metrics from the running Phase 7+ workbench
  const activeSub = snapshot.subscribers.find((s) => s.connected) ?? snapshot.subscribers[0];
  const totalAbrSwitches = snapshot.subscribers.reduce(
    (acc, s) => acc + s.abrSwitchCount,
    0
  );
  const livePhase7Evidence = `Live workbench telemetry: Topology = ${snapshot.relay.topologyLabel} (relay inspected ${snapshot.relay.relayInspectedMediaBytes} B) · Opus frames = ${snapshot.publishedAudioFrames} (A/V drift ${
    activeSub ? `${activeSub.avSyncDriftMs >= 0 ? '+' : ''}${activeSub.avSyncDriftMs} ms` : '0 ms'
  }) · Active ABR rendition = ${snapshot.activeRendition} (${totalAbrSwitches} switches) · Hardening evictions = ${snapshot.hardening.evictedHostileSessions} · Holochain frame calls = ${snapshot.holochainFrameCalls}.`;

  const livePhase8Evidence = social
    ? `Live App Mode telemetry: Live channels = ${
        social.channels.filter((c) => c.status === 'Active').length
      }/${social.channels.length} · Follows (AgentToChannel) = ${
        social.followedChannelKeys.length
      } · P2P chat remote signals = ${social.remoteSignalsDelivered} (${
        social.dhtChatWrites
      } DHT writes) · Dropped banned signals = ${
        social.droppedSignals.length
      } · Holochain frame calls = ${snapshot.holochainFrameCalls}.`
    : 'Interactive in App Mode: 0 DHT chat writes, deterministic ban/timeout drops, atomic StreamSession + MoqLivePublication lifecycle.';

  return (
    <div className="space-y-10">
      {/* Header */}
      <section className="pb-5 border-b border-slate-200">
        <div className="space-y-1.5 max-w-3xl">
          <p className="text-xs font-medium text-blue-700">
            Architecture Reference · ConorTttttt/holochain-moq & Holochain 0.7 Agent Skills
          </p>
          <h1 className="font-display text-2xl sm:text-3xl font-bold tracking-tight text-slate-900 text-balance">
            Phase 0–8 Roadmap, Crate Boundaries & Holochain 0.7 DNA
          </h1>
          <p className="text-sm text-slate-600 leading-relaxed">
            Explore every milestone from Phase 0 through interactive Phase 8 (Twitch-Style Social & Control Plane), strict crate boundaries, and Holochain 0.7 <span className="font-mono text-xs">CapGrant</span> &amp; <span className="font-mono text-xs">recv_remote_signal</span> patterns.
          </p>
        </div>
      </section>

      {/* Section 1: Crate Boundary Matrix */}
      <section className="bg-white border border-slate-200 rounded-xl p-6 space-y-5">
        <div className="flex flex-col sm:flex-row sm:items-end justify-between gap-2 pb-4 border-b border-slate-100">
          <div>
            <h2 className="font-display text-lg font-semibold text-slate-900">
              Workspace Crate Boundary Inspector
            </h2>
            <p className="text-xs text-slate-500 mt-0.5">
              Enforced by automated boundary tests — includes Phase 7+ crates/audio-opus, crates/relay, and dna/ CapGrants.
            </p>
          </div>
        </div>

        <div className="grid grid-cols-1 lg:grid-cols-12 gap-6 items-start">
          <div className="lg:col-span-5 grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-1 gap-2">
            {CRATE_BOUNDARIES.map((crate) => {
              const active = crate.name === selectedCrate.name;
              return (
                <button
                  key={crate.name}
                  type="button"
                  onClick={() => setSelectedCrateName(crate.name)}
                  aria-pressed={active}
                  className={`flex items-center justify-between gap-3 px-3.5 py-2.5 text-left rounded-lg border transition-colors cursor-pointer ${
                    active
                      ? 'bg-slate-900 text-white border-slate-900'
                      : 'bg-white text-slate-800 border-slate-200 hover:bg-slate-50'
                  }`}
                >
                  <span className="font-mono text-xs font-medium truncate">
                    {crate.name}
                  </span>
                  <span
                    className={`text-[11px] whitespace-nowrap shrink-0 ${
                      active ? 'text-slate-300' : 'text-slate-500'
                    }`}
                  >
                    {crate.plane}
                  </span>
                </button>
              );
            })}
          </div>

          <div
            className="lg:col-span-7 space-y-5 lg:pl-4 lg:border-l border-slate-100"
            data-testid="crate-boundary-detail"
          >
            <div>
              <div className="text-xs text-blue-700 font-medium">
                {selectedCrate.plane} · {selectedCrate.path}
              </div>
              <h3 className="font-display text-xl font-bold text-slate-900 mt-0.5 font-mono">
                {selectedCrate.name}
              </h3>
              <p className="text-sm text-slate-600 mt-1.5 leading-relaxed">
                {selectedCrate.responsibility}
              </p>
            </div>

            <div className="grid grid-cols-1 sm:grid-cols-2 gap-5 pt-2 border-t border-slate-100">
              <div>
                <div className="inline-flex items-center gap-1.5 text-xs font-semibold text-emerald-800 mb-2">
                  <ShieldCheck className="w-4 h-4" aria-hidden="true" />
                  <span>Allowed Dependencies</span>
                </div>
                <ul className="font-mono text-xs text-slate-700 space-y-1.5">
                  {selectedCrate.allowedDeps.map((dep) => (
                    <li key={dep}>{dep}</li>
                  ))}
                </ul>
              </div>

              <div>
                <div className="inline-flex items-center gap-1.5 text-xs font-semibold text-red-800 mb-2">
                  <ShieldX className="w-4 h-4" aria-hidden="true" />
                  <span>Strictly Forbidden Dependencies</span>
                </div>
                <ul className="font-mono text-xs text-slate-700 space-y-1.5">
                  {selectedCrate.forbiddenDeps.map((dep) => (
                    <li key={dep}>{dep}</li>
                  ))}
                </ul>
              </div>
            </div>

            <div className="pt-3 border-t border-slate-100">
              <div className="text-xs font-medium text-slate-500 mb-1.5">
                Primary Exported Symbols
              </div>
              <div className="font-mono text-xs text-slate-900">
                {selectedCrate.keyTypes.join(' · ')}
              </div>
            </div>
          </div>
        </div>
      </section>

      {/* Section 2: Holochain 0.7 DNA & Agent-Skills Blueprint */}
      <section className="bg-white border border-slate-200 rounded-xl p-6 space-y-5">
        <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-4 pb-4 border-b border-slate-100">
          <div>
            <h2 className="font-display text-lg font-semibold text-slate-900">
              Holochain 0.7 DNA Patterns (hdi 0.8.0 · hdk 0.7.0)
            </h2>
            <p className="text-xs text-slate-500 mt-0.5">
              Grounded in holochain-agent-skills pinned to Holochain 0.7 stable releases, including CapGrant / CapClaim gating
            </p>
          </div>
          <div className="inline-flex p-1 bg-slate-100 rounded-lg border border-slate-200 overflow-x-auto">
            {HOLOCHAIN_SKILL_PATTERNS.map((pat) => (
              <button
                key={pat.id}
                type="button"
                onClick={() => setSelectedPatternId(pat.id)}
                className={`px-3 py-1.5 text-xs font-medium rounded-md transition-colors whitespace-nowrap cursor-pointer ${
                  selectedPattern.id === pat.id
                    ? 'bg-white text-slate-900 shadow-xs'
                    : 'text-slate-600 hover:text-slate-900'
                }`}
              >
                {pat.id === 'remote_signals'
                  ? 'Remote Signals & Mod'
                  : pat.id === 'capgrant'
                  ? 'CapGrant / CapClaim'
                  : pat.id === 'integrity'
                  ? 'Integrity Zome'
                  : pat.id === 'coordinator'
                  ? 'Coordinator Zome'
                  : 'Sweettest E2E'}
              </button>
            ))}
          </div>
        </div>

        <div className="space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h3 className="font-display text-sm font-semibold text-slate-900">
                {selectedPattern.title}
              </h3>
              <p className="text-xs text-slate-600 mt-0.5">
                {selectedPattern.summary}
              </p>
            </div>
            <span className="font-mono text-xs text-slate-500">
              {selectedPattern.crateVersion}
            </span>
          </div>

          <pre className="bg-slate-950 text-slate-100 rounded-lg p-4 overflow-x-auto font-mono text-xs leading-relaxed">
            <code>{selectedPattern.snippet}</code>
          </pre>
        </div>
      </section>

      {/* Section 3: Phase 0 -> 7+ Roadmap & Live Measured Telemetry */}
      <section className="space-y-4">
        <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3">
          <div>
            <h2 className="font-display text-lg font-semibold text-slate-900">
              Milestone Status & Measured Test Evidence
            </h2>
            <p className="text-xs text-slate-500 mt-0.5">
              Showing {filteredPhases.length} of {PHASES.length} phases (Phase 7+ reflects live workbench metrics)
            </p>
          </div>

          <div
            className="flex flex-wrap items-center gap-1 p-1 bg-slate-100 rounded-lg border border-slate-200"
            role="group"
            aria-label="Filter phases by subsystem"
          >
            {FILTER_OPTIONS.map((opt) => (
              <button
                key={opt.id}
                type="button"
                onClick={() => setFilter(opt.id)}
                aria-pressed={filter === opt.id}
                className={`px-3 py-1.5 text-xs font-medium rounded-md transition-colors whitespace-nowrap cursor-pointer ${
                  filter === opt.id
                    ? 'bg-white text-slate-900 shadow-xs'
                    : 'text-slate-600 hover:text-slate-900'
                }`}
              >
                {opt.label}
              </button>
            ))}
          </div>
        </div>

        <div
          className="bg-white border border-slate-200 rounded-xl divide-y divide-slate-200"
          data-testid="phase-list"
        >
          {filteredPhases.map((item) => {
            const isPhase7 = item.id === 'p7';
            const isPhase8 = item.id === 'p8';
            return (
              <article key={item.id} className="p-5 sm:p-6 space-y-3">
                <div className="flex flex-wrap items-baseline justify-between gap-2">
                  <div className="flex flex-wrap items-baseline gap-x-2.5 gap-y-1">
                    <span className="font-mono text-xs font-semibold text-blue-700">
                      {item.phase}
                    </span>
                    <h3 className="font-display text-base font-semibold text-slate-900">
                      {item.title}
                    </h3>
                  </div>
                  <div className="text-xs font-mono text-slate-500">
                    <span
                      className={
                        item.status === 'Done'
                          ? 'text-emerald-700 font-semibold'
                          : item.status === 'Interactive (Phase 7+)' ||
                            item.status === 'Interactive (Phase 8)'
                          ? 'text-blue-700 font-semibold'
                          : 'text-amber-700 font-semibold'
                      }
                      data-testid={
                        isPhase7
                          ? 'phase7-status'
                          : isPhase8
                          ? 'phase8-status'
                          : undefined
                      }
                    >
                      {item.status}
                    </span>{' '}
                    · {item.location}
                  </div>
                </div>

                <p className="text-sm text-slate-600 leading-relaxed">
                  {item.summary}
                </p>

                <div className="grid grid-cols-1 lg:grid-cols-12 gap-4 pt-1 text-xs">
                  <div className="lg:col-span-6 space-y-1">
                    <div className="font-medium text-slate-900">
                      {isPhase7 || isPhase8
                        ? 'Live Measured Evidence'
                        : 'Measured Evidence'}
                    </div>
                    <p
                      className="text-slate-600 leading-relaxed font-mono text-[11px] sm:text-xs tabular-nums"
                      data-testid={
                        isPhase7
                          ? 'phase7-live-evidence'
                          : isPhase8
                          ? 'phase8-live-evidence'
                          : undefined
                      }
                    >
                      {isPhase7
                        ? livePhase7Evidence
                        : isPhase8
                        ? livePhase8Evidence
                        : item.measuredResult}
                    </p>
                  </div>
                  <div className="lg:col-span-6 space-y-1">
                    <div className="font-medium text-slate-900">Known Limitations</div>
                    <ul className="text-slate-600 space-y-1">
                      {item.limitations.map((lim, i) => (
                        <li key={i}>• {lim}</li>
                      ))}
                    </ul>
                  </div>
                </div>

                <div className="flex items-center justify-between gap-3 pt-2 border-t border-slate-100">
                  <code className="font-mono text-xs text-slate-700 overflow-x-auto whitespace-nowrap">
                    {item.testCommand}
                  </code>
                  <button
                    type="button"
                    onClick={() => handleCopy(item.id, item.testCommand)}
                    aria-label={`Copy cargo command for ${item.phase}`}
                    className="inline-flex items-center gap-1 px-2.5 py-1 text-xs font-medium text-slate-600 hover:text-slate-900 bg-slate-50 hover:bg-slate-100 border border-slate-200 rounded-md whitespace-nowrap shrink-0 cursor-pointer"
                  >
                    {copiedId === item.id ? (
                      <>
                        <Check className="w-3.5 h-3.5 text-emerald-600" aria-hidden="true" />
                        <span>Copied</span>
                      </>
                    ) : (
                      <>
                        <Copy className="w-3.5 h-3.5" aria-hidden="true" />
                        <span>Copy</span>
                      </>
                    )}
                  </button>
                </div>
              </article>
            );
          })}
        </div>
      </section>
    </div>
  );
};
