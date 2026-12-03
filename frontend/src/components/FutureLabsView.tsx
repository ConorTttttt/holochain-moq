import React, { useState } from 'react';
import {
  BarChart3,
  CalendarDays,
  Disc,
  Film,
  FlaskConical,
  Headphones,
  LayoutGrid,
  Scissors,
  UserPlus,
  Users,
} from 'lucide-react';

interface FutureFeatureSpec {
  id: string;
  title: string;
  planeImpact: string;
  summary: string;
  dhtConstraint: string;
  milestoneNote: string;
  icon: React.FC<{ className?: string; 'aria-hidden'?: boolean | 'true' | 'false' }>;
}

const FUTURE_FEATURES: FutureFeatureSpec[] = [
  {
    id: 'recordings',
    title: 'Stream Recordings & Replays',
    planeImpact: 'Local Node Storage + Optional Object Store',
    summary:
      'Broadcaster-initiated local segment archival of MoQ AV1 + Opus groups into replayable MP4/WebM manifests.',
    dhtConstraint:
      'Video/audio chunks never touch the Holochain DHT; only signed replay metadata hashes would be published.',
    milestoneNote: 'Requires Rust publisher segment writer & signed manifest format.',
    icon: Disc,
  },
  {
    id: 'vod',
    title: 'VOD Libraries',
    planeImpact: 'Durable Social Plane + P2P Blob Mirror',
    summary:
      'Channel-owned catalog of archived broadcasts with chapter markers, searchable tags, and access-policy inheritance.',
    dhtConstraint:
      'Only VOD pointers and duration metadata live in Social DNA; media fetches happen over HTTP/MoQ fetch tracks.',
    milestoneNote: 'Deferred until persistent blob seeding and retention policies are defined.',
    icon: Film,
  },
  {
    id: 'clips',
    title: 'Clips & Highlights',
    planeImpact: 'Realtime Ring Buffer + Signed Clip Entry',
    summary:
      'Viewer- or broadcaster-triggered 15–60 second highlight extraction starting on the nearest random-access keyframe.',
    dhtConstraint:
      'Clip byte ranges stay off-DHT; only creator attribution and content hash are committed.',
    milestoneNote: 'Requires keyframe-aligned rolling buffer in the Rust media node.',
    icon: Scissors,
  },
  {
    id: 'collab',
    title: 'Collaborative Broadcasts',
    planeImpact: 'Directory Control Plane + Multi-Track MoQ',
    summary:
      'Co-streaming between two or more Holochain agents linked into a shared virtual broadcast room.',
    dhtConstraint:
      'Co-host invitations use explicit signed Holochain links; media remains peer-to-peer or relay fanned-out.',
    milestoneNote: 'Requires multi-publisher MoQ track catalog negotiation.',
    icon: Users,
  },
  {
    id: 'guests',
    title: 'Guest Broadcasters',
    planeImpact: 'CapGrant Scoped Publish Slot + Local Compositor',
    summary:
      'Invite a viewer onto stage with a time-bounded Holochain capability grant and independent audio/video tracks.',
    dhtConstraint:
      'Guest media never routes through Holochain; revoking the CapGrant immediately terminates guest publish admission.',
    milestoneNote: 'Depends on backend-enforced scoped publish grants.',
    icon: UserPlus,
  },
  {
    id: 'audio-only',
    title: 'Audio-Only Broadcasts',
    planeImpact: 'Realtime Plane (Opus Priority-0 Only)',
    summary:
      'Low-bandwidth radio/podcast mode publishing exclusively the 20 ms Opus track with zero video bitrate overhead.',
    dhtConstraint:
      'StreamSession declares `video_track: None, audio_track: Some(opus)` so viewers skip video decoder setup.',
    milestoneNote: 'Lightweight milestone once MoQ track catalog supports optional video.',
    icon: Headphones,
  },
  {
    id: 'events',
    title: 'Community Events',
    planeImpact: 'Durable Social Plane Extension',
    summary:
      'Scheduled multi-channel livestreams, RSVP counters via signed agent links, and local calendar `.ics` exports.',
    dhtConstraint:
      'No centralized notification push server; local clients poll followed agent schedules.',
    milestoneNote: 'Proposed Social DNA schema extension.',
    icon: CalendarDays,
  },
  {
    id: 'analytics',
    title: 'Creator Analytics',
    planeImpact: 'Local Aggregated Telemetry (Privacy-Preserving)',
    summary:
      'Broadcaster-only local session history covering peak concurrent viewers, bitrate stability, and keyframe recovery rate.',
    dhtConstraint:
      'Stored locally on the broadcaster node — no third-party viewer tracking or centralized analytics pipeline.',
    milestoneNote: 'Requires local SQLite/IndexedDB session rollups.',
    icon: BarChart3,
  },
  {
    id: 'multistream',
    title: 'Multi-Stream Viewing',
    planeImpact: 'Browser Decoder Pool + Multi-Session MoQ',
    summary:
      'Side-by-side 2×2 watch grid with independent mute controls, active-speaker audio focus, and unified chat switcher.',
    dhtConstraint:
      'Each tile holds its own server-admitted watch session and independent TLS SHA-256 verification.',
    milestoneNote: 'Requires multi-session admission lifecycle and GPU decoder budget limits.',
    icon: LayoutGrid,
  },
];

export const FutureLabsView: React.FC = () => {
  const [selectedId, setSelectedId] = useState<string>('multistream');
  const activeFeature =
    FUTURE_FEATURES.find((f) => f.id === selectedId) ?? FUTURE_FEATURES[0];

  return (
    <div className="space-y-6">
      {/* Explicit Isolation Banner */}
      <section className="flex flex-col lg:flex-row lg:items-end justify-between gap-4 pb-5 border-b border-white/10">
        <div className="space-y-1.5 max-w-3xl">
          <p className="text-xs font-mono font-medium text-amber-300 flex items-center gap-1.5">
            <FlaskConical className="w-3.5 h-3.5" aria-hidden="true" />
            <span>
              Experimental / Future Milestone · Isolated From Core Streaming &amp; Current Backend Integration
            </span>
          </p>
          <h1 className="font-display text-2xl sm:text-3xl font-bold tracking-tight text-white text-balance">
            Future Media Features Lab
          </h1>
          <p className="text-sm text-slate-400 leading-relaxed">
            Architectural concepts and interface blueprints for post-baseline milestones. None of the controls in this section trigger backend API calls or alter active broadcast state.
          </p>
        </div>
      </section>

      {/* Interactive Feature Blueprint Grid */}
      <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-4">
        {FUTURE_FEATURES.map((feat) => {
          const Icon = feat.icon;
          const selected = feat.id === activeFeature.id;
          return (
            <button
              key={feat.id}
              type="button"
              onClick={() => setSelectedId(feat.id)}
              aria-pressed={selected}
              className={`text-left p-5 rounded-xl border transition-colors flex flex-col gap-3 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500 ${
                selected
                  ? 'bg-[#151D2B] border-blue-500/60'
                  : 'bg-[#121721] border-white/10 hover:border-white/25'
              }`}
            >
              <div className="flex items-start justify-between gap-3">
                <div className="p-2 rounded-lg bg-white/[0.06] text-blue-400 shrink-0">
                  <Icon className="w-4 h-4" aria-hidden="true" />
                </div>
                <span className="font-mono text-[10px] text-amber-300 uppercase tracking-wider">
                  Experimental
                </span>
              </div>
              <div className="space-y-1">
                <h2 className="font-display text-sm font-semibold text-white">
                  {feat.title}
                </h2>
                <p className="text-xs text-slate-400 leading-relaxed">
                  {feat.summary}
                </p>
              </div>
              <div className="mt-auto pt-2 border-t border-white/5 text-[11px] font-mono text-slate-400">
                {feat.planeImpact}
              </div>
            </button>
          );
        })}
      </div>

      {/* Selected Blueprint Architectural Specification Card */}
      <section
        aria-label="Selected future feature specification"
        className="bg-[#121721] border border-white/10 rounded-xl p-6 space-y-4"
      >
        <div className="flex flex-wrap items-center justify-between gap-2 pb-3 border-b border-white/10">
          <h2 className="font-display text-base font-semibold text-white">
            Blueprint Detail: {activeFeature.title}
          </h2>
          <span className="font-mono text-xs text-amber-300">
            Not Implemented · Future Milestone Concept
          </span>
        </div>

        <div className="grid grid-cols-1 md:grid-cols-3 gap-4 text-xs">
          <div className="bg-[#0B0E14] border border-white/10 rounded-lg p-4 space-y-1.5">
            <div className="font-medium text-slate-200">Three-Plane Placement</div>
            <p className="text-slate-400 leading-relaxed">
              {activeFeature.planeImpact}
            </p>
          </div>
          <div className="bg-[#0B0E14] border border-white/10 rounded-lg p-4 space-y-1.5">
            <div className="font-medium text-emerald-300">
              DHT Invariant Preservation
            </div>
            <p className="text-slate-400 leading-relaxed">
              {activeFeature.dhtConstraint}
            </p>
          </div>
          <div className="bg-[#0B0E14] border border-white/10 rounded-lg p-4 space-y-1.5">
            <div className="font-medium text-blue-300">
              Backend Dependency Note
            </div>
            <p className="text-slate-400 leading-relaxed">
              {activeFeature.milestoneNote}
            </p>
          </div>
        </div>
      </section>
    </div>
  );
};
