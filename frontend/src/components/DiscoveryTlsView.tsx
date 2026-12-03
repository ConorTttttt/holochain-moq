import React, { useMemo, useState } from 'react';
import { CheckCircle2, KeyRound, ShieldAlert, ShieldCheck, XCircle } from 'lucide-react';
import {
  ALICE_AGENT_KEY,
  ALICE_CERT_SHA256,
  BOB_AGENT_KEY,
  CapGrantType,
  DirectoryBackend,
  INVALID_CAP_SECRET,
  MALLORY_AGENT_KEY,
  SPOOFED_CERT_SHA256,
  ScenarioId,
  StreamAccessPolicy,
  VALID_CAP_SECRET,
  runControlPlaneScenario,
} from '../engine/controlPlane';
import { NetworkTopology } from '../engine/simulation';

const SCENARIOS: {
  id: ScenarioId;
  title: string;
  subtitle: string;
}[] = [
  {
    id: 'honest_discovery',
    title: 'Honest Discovery & TLS Pin',
    subtitle: 'Alice publishes endpoint + stream; Bob discovers via DHT, pins SHA-256, and streams MoQ bytes.',
  },
  {
    id: 'cap_unauthorized',
    title: 'Unauthorized CapGrant (Phase 7+)',
    subtitle: 'Mallory invokes gated stream discovery without a valid grant; conductor returns ZomeCallResponse::Unauthorized.',
  },
  {
    id: 'cap_authorized',
    title: 'Authorized CapClaim (Phase 7+)',
    subtitle: 'Bob presents a valid Assigned grant or Transferable CapSecret to unlock endpoint, TLS pin, and A/V stream.',
  },
  {
    id: 'wrong_transport_identity',
    title: 'Wrong TLS Identity (MITM)',
    subtitle: 'Discovery succeeds, but the QUIC server presents a mismatched certificate; rustls verifier aborts.',
  },
  {
    id: 'forged_ownership',
    title: 'Forged Ownership Attack',
    subtitle: 'Mallory attempts to commit a PeerEndpoint claiming Alice’s AgentPubKey; integrity zome rejects.',
  },
  {
    id: 'address_squatting',
    title: 'Address Squatting Check',
    subtitle: 'Compare InMemoryPeerDirectory (rejects duplicate addr) vs append-only DNA (mitigated by TLS pinning).',
  },
];

export const DiscoveryTlsView: React.FC = () => {
  const [backend, setBackend] = useState<DirectoryBackend>('HolochainPeerDirectory');
  const [topology, setTopology] = useState<NetworkTopology>('direct_quic');
  const [accessPolicy, setAccessPolicy] = useState<StreamAccessPolicy>('Invite-Only');
  const [capGrantType, setCapGrantType] = useState<CapGrantType>('Assigned');
  const [presentedSecret, setPresentedSecret] = useState<string>(VALID_CAP_SECRET);
  const [scenarioId, setScenarioId] = useState<ScenarioId>('honest_discovery');
  const [customCert, setCustomCert] = useState<string>(SPOOFED_CERT_SHA256);

  const handleSelectScenario = (id: ScenarioId) => {
    setScenarioId(id);
    if (id === 'cap_unauthorized') {
      setAccessPolicy('Invite-Only');
      setPresentedSecret(INVALID_CAP_SECRET);
    } else if (id === 'cap_authorized') {
      setAccessPolicy('Invite-Only');
      setPresentedSecret(VALID_CAP_SECRET);
    }
  };

  const result = useMemo(
    () =>
      runControlPlaneScenario(scenarioId, backend, {
        topology,
        accessPolicy,
        capGrantType,
        presentedCapSecret: presentedSecret,
        customPresentedCert: customCert,
      }),
    [scenarioId, backend, topology, accessPolicy, capGrantType, presentedSecret, customCert]
  );

  const isSuccess = result.overallOutcome === 'MoQ Stream Established';
  const isCapScenario =
    scenarioId === 'cap_authorized' || scenarioId === 'cap_unauthorized';

  return (
    <div className="space-y-6">
      {/* Header */}
      <section className="flex flex-col lg:flex-row lg:items-end justify-between gap-4 pb-5 border-b border-slate-200">
        <div className="space-y-1.5 max-w-2xl">
          <p className="text-xs font-medium text-blue-700">
            Control Plane, CapGrants & Identity Binding · Phases 2, 2.5, 3 & 7+
          </p>
          <h1 className="font-display text-2xl sm:text-3xl font-bold tracking-tight text-slate-900 text-balance">
            Holochain 0.7 Discovery, CapGrants & TLS Pinning Lab
          </h1>
          <p className="text-sm text-slate-600 leading-relaxed">
            Verify author-bound peer discovery, capability-gated Invite-Only stream access (<span className="font-mono text-xs">ZomeCallResponse::Unauthorized</span>), relay/NAT endpoint advertisements, and SHA-256 TLS pinning before a single MoQ byte flows.
          </p>
        </div>

        {/* Backend & Topology Controls */}
        <div className="flex flex-wrap items-center gap-3 shrink-0">
          <div className="inline-flex p-1 bg-slate-100 rounded-lg border border-slate-200">
            {(
              ['HolochainPeerDirectory', 'InMemoryPeerDirectory'] as DirectoryBackend[]
            ).map((b) => (
              <button
                key={b}
                type="button"
                onClick={() => setBackend(b)}
                className={`px-3 py-1.5 text-xs font-medium rounded-md transition-colors whitespace-nowrap cursor-pointer ${
                  backend === b
                    ? 'bg-white text-slate-900 shadow-xs'
                    : 'text-slate-600 hover:text-slate-900'
                }`}
              >
                {b === 'HolochainPeerDirectory'
                  ? 'Holochain DNA'
                  : 'InMemory'}
              </button>
            ))}
          </div>

          <div
            className="inline-flex p-1 bg-slate-100 rounded-lg border border-slate-200"
            role="group"
            aria-label="Advertised endpoint topology"
          >
            {(
              [
                { id: 'direct_quic', label: 'Direct QUIC' },
                { id: 'nat_traversal', label: 'NAT Punch' },
                { id: 'moq_relay', label: 'MoQ Relay' },
              ] as { id: NetworkTopology; label: string }[]
            ).map((t) => (
              <button
                key={t.id}
                type="button"
                onClick={() => setTopology(t.id)}
                className={`px-2.5 py-1.5 text-xs font-medium rounded-md transition-colors whitespace-nowrap cursor-pointer ${
                  topology === t.id
                    ? 'bg-white text-slate-900 shadow-xs'
                    : 'text-slate-600 hover:text-slate-900'
                }`}
              >
                {t.label}
              </button>
            ))}
          </div>
        </div>
      </section>

      {/* Scenario Selector (3x2 grid) */}
      <section
        aria-label="Verification scenarios"
        className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-4"
      >
        {SCENARIOS.map((sc) => {
          const active = sc.id === scenarioId;
          return (
            <button
              key={sc.id}
              type="button"
              onClick={() => handleSelectScenario(sc.id)}
              aria-pressed={active}
              className={`text-left p-4 rounded-xl border transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-600 ${
                active
                  ? 'bg-white border-blue-600 ring-1 ring-blue-600'
                  : 'bg-white border-slate-200 hover:border-slate-300'
              }`}
            >
              <div className="font-display text-sm font-semibold text-slate-900">
                {sc.title}
              </div>
              <p className="text-xs text-slate-600 mt-1.5 leading-relaxed">
                {sc.subtitle}
              </p>
            </button>
          );
        })}
      </section>

      {/* Main Split: Verification Trace (left) + CapGrant & Identity Inspector (right) */}
      <div className="grid grid-cols-1 xl:grid-cols-12 gap-6 items-start">
        <section className="xl:col-span-8 bg-white border border-slate-200 rounded-xl p-6 space-y-6">
          {/* Outcome Header */}
          <div className="flex flex-wrap items-center justify-between gap-4 pb-4 border-b border-slate-100">
            <div className="flex items-center gap-3">
              {isSuccess ? (
                <ShieldCheck className="w-6 h-6 text-emerald-600 shrink-0" aria-hidden="true" />
              ) : (
                <ShieldAlert className="w-6 h-6 text-red-600 shrink-0" aria-hidden="true" />
              )}
              <div>
                <div
                  className={`font-display text-lg font-bold ${
                    isSuccess ? 'text-emerald-800' : 'text-red-800'
                  }`}
                  data-testid="scenario-outcome"
                >
                  {result.overallOutcome}
                </div>
                <div className="text-xs text-slate-500 font-mono tabular-nums">
                  Backend: {result.backend} · Topology: {result.topology} · Control calls: {result.holochainCalls} · MoQ payload bytes: {result.moqBytesDelivered} B
                </div>
              </div>
            </div>
          </div>

          {/* Interactive Step-by-Step Verification Trace */}
          <ol className="space-y-5">
            {result.steps.map((step) => {
              const Icon =
                step.status === 'passed'
                  ? CheckCircle2
                  : step.status === 'rejected'
                  ? XCircle
                  : ShieldAlert;
              const statusColor =
                step.status === 'passed'
                  ? 'text-emerald-700'
                  : step.status === 'rejected'
                  ? 'text-red-700'
                  : 'text-slate-400';

              return (
                <li
                  key={step.stepNumber}
                  className="flex items-start gap-4 pb-5 border-b border-slate-100 last:border-b-0 last:pb-0"
                >
                  <div className={`mt-0.5 shrink-0 ${statusColor}`}>
                    <Icon className="w-5 h-5" aria-hidden="true" />
                  </div>
                  <div className="space-y-1 min-w-0 flex-1">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <span className="text-xs font-medium text-blue-700">
                        {step.stepNumber}. {step.plane}
                      </span>
                      <span className="font-mono text-xs text-slate-500">
                        {step.zomeOrModule}
                      </span>
                    </div>
                    <h3 className="font-display text-sm font-semibold text-slate-900">
                      {step.title}
                    </h3>
                    <p className="text-sm text-slate-600 leading-relaxed">
                      {step.detail}
                    </p>
                  </div>
                </li>
              );
            })}
          </ol>

          {/* Delivered Payloads Preview when Accepted */}
          {result.deliveredPayloads.length > 0 && (
            <div className="pt-4 border-t border-slate-100">
              <div className="text-xs font-medium text-slate-900 mb-2">
                Received MoQ Track Payloads ({topology === 'moq_relay' ? 'via opaque relay hop' : 'direct QUIC'})
              </div>
              <div className="font-mono text-xs bg-slate-50 border border-slate-200 rounded-lg p-3.5 space-y-1 text-slate-700">
                {result.deliveredPayloads.map((line, i) => (
                  <div key={i}>received: {line}</div>
                ))}
              </div>
            </div>
          )}
        </section>

        {/* Right Panel: CapGrant Policy Inspector & Cryptographic Bindings */}
        <aside className="xl:col-span-4 space-y-6">
          {/* Phase 7+ Capability-Based Stream Permissions Control */}
          <section className="bg-white border border-slate-200 rounded-xl p-5 space-y-4">
            <div className="flex items-center gap-2">
              <KeyRound className="w-4 h-4 text-blue-700" aria-hidden="true" />
              <h2 className="font-display text-sm font-semibold text-slate-900">
                Stream CapGrant Policy (Phase 7+)
              </h2>
            </div>

            <div className="space-y-3">
              <div>
                <span className="block text-xs font-medium text-slate-700 mb-1.5">
                  Stream Access Policy
                </span>
                <div className="grid grid-cols-2 p-0.5 bg-slate-100 rounded-lg border border-slate-200">
                  {(['Public', 'Invite-Only'] as StreamAccessPolicy[]).map((pol) => (
                    <button
                      key={pol}
                      type="button"
                      onClick={() => {
                        setAccessPolicy(pol);
                        if (pol === 'Public') {
                          setCapGrantType('Unrestricted');
                        } else if (capGrantType === 'Unrestricted') {
                          setCapGrantType('Assigned');
                        }
                      }}
                      className={`py-1.5 text-xs font-medium rounded-md transition-colors cursor-pointer ${
                        accessPolicy === pol
                          ? 'bg-white text-slate-900 shadow-xs'
                          : 'text-slate-600 hover:text-slate-900'
                      }`}
                    >
                      {pol}
                    </button>
                  ))}
                </div>
              </div>

              <div>
                <span className="block text-xs font-medium text-slate-700 mb-1.5">
                  Holochain CapGrant Mode
                </span>
                <div className="grid grid-cols-3 p-0.5 bg-slate-100 rounded-lg border border-slate-200">
                  {(['Unrestricted', 'Transferable', 'Assigned'] as CapGrantType[]).map(
                    (mode) => (
                      <button
                        key={mode}
                        type="button"
                        onClick={() => {
                          setCapGrantType(mode);
                          if (mode !== 'Unrestricted') {
                            setAccessPolicy('Invite-Only');
                          }
                        }}
                        className={`py-1.5 text-xs font-medium rounded-md transition-colors whitespace-nowrap cursor-pointer ${
                          capGrantType === mode
                            ? 'bg-white text-slate-900 shadow-xs'
                            : 'text-slate-600 hover:text-slate-900'
                        }`}
                      >
                        {mode}
                      </button>
                    )
                  )}
                </div>
              </div>

              {isCapScenario && capGrantType === 'Transferable' && (
                <div className="pt-2 border-t border-slate-100 space-y-2">
                  <label
                    htmlFor="cap-secret-input"
                    className="block text-xs font-medium text-slate-700"
                  >
                    Presented CapSecret
                  </label>
                  <input
                    id="cap-secret-input"
                    type="text"
                    value={presentedSecret}
                    onChange={(e) => setPresentedSecret(e.target.value)}
                    className="w-full font-mono text-[11px] px-2.5 py-2 rounded-lg border border-slate-300 text-slate-900 focus:outline-none focus:ring-2 focus:ring-blue-600"
                  />
                  <div className="flex items-center gap-2">
                    <button
                      type="button"
                      onClick={() => setPresentedSecret(VALID_CAP_SECRET)}
                      className="px-2.5 py-1 text-xs font-medium text-emerald-800 bg-emerald-50 hover:bg-emerald-100 border border-emerald-200 rounded-md cursor-pointer"
                    >
                      Valid Secret
                    </button>
                    <button
                      type="button"
                      onClick={() => setPresentedSecret(INVALID_CAP_SECRET)}
                      className="px-2.5 py-1 text-xs font-medium text-red-800 bg-red-50 hover:bg-red-100 border border-red-200 rounded-md cursor-pointer"
                    >
                      Invalid Secret
                    </button>
                  </div>
                </div>
              )}

              <p className="text-xs text-slate-500 leading-relaxed pt-1">
                {capGrantType === 'Assigned'
                  ? 'Assigned CapGrant binds discovery exclusively to Bob’s AgentPubKey; Mallory is rejected with ZomeCallResponse::Unauthorized.'
                  : capGrantType === 'Transferable'
                  ? 'Transferable CapGrant authorizes any peer holding the matching CapSecret.'
                  : 'Unrestricted grant permits any DHT peer to discover the public stream.'}
              </p>
            </div>
          </section>

          <section className="bg-white border border-slate-200 rounded-xl p-5 space-y-4">
            <h2 className="font-display text-sm font-semibold text-slate-900">
              Agent & Certificate Bindings
            </h2>
            <dl className="space-y-3 text-xs">
              <div>
                <dt className="text-slate-500">Alice (Publisher AgentPubKey)</dt>
                <dd className="font-mono text-slate-900 break-all mt-0.5">
                  {ALICE_AGENT_KEY}
                </dd>
              </div>
              <div>
                <dt className="text-slate-500">Bob (Authorized Assignee)</dt>
                <dd className="font-mono text-slate-900 break-all mt-0.5">
                  {BOB_AGENT_KEY}
                </dd>
              </div>
              <div>
                <dt className="text-slate-500">Mallory (Unauthorized Peer)</dt>
                <dd className="font-mono text-slate-900 break-all mt-0.5">
                  {MALLORY_AGENT_KEY}
                </dd>
              </div>
              <div className="pt-2 border-t border-slate-100">
                <dt className="text-slate-500">
                  Alice Pinned TLS DER SHA-256 (published in Holochain)
                </dt>
                <dd className="font-mono text-[11px] text-emerald-800 break-all mt-1">
                  {ALICE_CERT_SHA256}
                </dd>
              </div>
            </dl>

            {scenarioId === 'wrong_transport_identity' && (
              <div className="pt-3 border-t border-slate-100 space-y-2">
                <label
                  htmlFor="presented-cert-input"
                  className="block text-xs font-medium text-slate-700"
                >
                  Presented QUIC Server Fingerprint (edit to test match/mismatch)
                </label>
                <textarea
                  id="presented-cert-input"
                  rows={3}
                  value={customCert}
                  onChange={(e) => setCustomCert(e.target.value)}
                  className="w-full font-mono text-[11px] p-2.5 rounded-lg border border-slate-300 text-slate-900 focus:outline-none focus:ring-2 focus:ring-blue-600"
                />
                <div className="flex items-center gap-2">
                  <button
                    type="button"
                    onClick={() => setCustomCert(ALICE_CERT_SHA256)}
                    className="px-2.5 py-1 text-xs font-medium text-emerald-800 bg-emerald-50 hover:bg-emerald-100 border border-emerald-200 rounded-md cursor-pointer"
                  >
                    Use Alice’s Valid Cert
                  </button>
                  <button
                    type="button"
                    onClick={() => setCustomCert(SPOOFED_CERT_SHA256)}
                    className="px-2.5 py-1 text-xs font-medium text-red-800 bg-red-50 hover:bg-red-100 border border-red-200 rounded-md cursor-pointer"
                  >
                    Use Spoofed Cert
                  </button>
                </div>
              </div>
            )}
          </section>
        </aside>
      </div>
    </div>
  );
};
