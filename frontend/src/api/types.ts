/**
 * Typed API contract matching `crates/app-web` (`view.rs`, `routes/*.rs`) and
 * the upcoming `moq_social` durable social API routes.
 */

export type BackendMode = 'simulation' | 'real';

export type OuterAppState = 'starting' | 'ready' | 'sharing' | 'watching';

export type ShareLifecycleState = 'choosing_source' | 'live' | 'ending' | 'ended';

export type WatchLifecycleState =
  | 'discovering'
  | 'selecting'
  | 'connecting'
  | 'live'
  | 'reconnecting'
  | 'ended'
  | 'expired'
  | 'unauthorized';

export type WatchErrorKind =
  | 'unauthorized'
  | 'expired'
  | 'ended'
  | 'not_found'
  | 'no_longer_shared'
  | 'publisher_unavailable'
  | 'connection_failed';

export type ShareErrorKind =
  | 'capture_failed'
  | 'encoder_failed'
  | 'transport_failed'
  | 'session_cleanup_failed'
  | 'publisher_task_failed';

export type WatchNoticeKind = 'session_ended' | 'left';

export type StreamProfileId =
  | 'low_bandwidth'
  | 'standard'
  | 'smooth'
  | 'high_quality'
  | 'high_performance';

export type EncoderBackend = 'rav1e' | 'svt_av1';

export interface StreamConfigRequest {
  profile?: StreamProfileId;
  width?: number;
  height?: number;
  fps?: number;
  encoder?: EncoderBackend;
  preset?: number;
  quality?: number;
  keyframe_interval_ms?: number;
  keyframe_interval_frames?: number;
  threads?: number;
  tiles?: number;
  in_flight?: number;
  raw_queue_capacity?: number;
  allow_exploratory?: boolean;
}

export interface StreamProfileView {
  id: StreamProfileId;
  label: string;
  width: number;
  height: number;
  fps: number;
  exploratory: boolean;
}

export interface EncoderCapabilityView {
  id: EncoderBackend;
  label: string;
  available: boolean;
  version: string | null;
  reason: string | null;
  preset_min: number;
  preset_max: number;
  default_preset: number;
  quality_mode: 'quantizer' | 'crf';
  quality_min: number;
  quality_max: number;
  default_quality: number;
  supports_tiles: boolean;
  supports_in_flight: boolean;
}

export interface StreamLimitsView {
  min_width: number;
  max_width: number;
  width_step: number;
  min_height: number;
  max_height: number;
  height_step: number;
  min_fps: number;
  max_core_fps: number;
  max_exploratory_fps: number;
  min_keyframe_ms: number;
  max_keyframe_ms: number;
  min_keyframe_frames: number;
  max_keyframe_frames: number;
  default_keyframe_frames: number;
  max_threads: number;
  default_threads: number;
  max_tiles: number;
  default_tiles: number;
  max_in_flight: number;
  max_raw_queue_capacity: number;
  default_raw_queue_capacity: number;
}

export interface StreamCapabilitiesView {
  default_profile: StreamProfileId;
  default_encoder: EncoderBackend;
  profiles: StreamProfileView[];
  encoders: EncoderCapabilityView[];
  sound_sources?: SoundSource[];
  limits: StreamLimitsView;
}

export interface EffectiveStreamConfigView {
  profile: string;
  source: 'screen' | 'synthetic';
  width: number;
  height: number;
  fps: number;
  encoder: EncoderBackend;
  encoder_version: string | null;
  preset: number;
  quality_mode: 'quantizer' | 'crf';
  quality_value: number;
  keyframe_interval_frames: number;
  keyframe_interval_ms: number;
  threads: number;
  tiles: number | null;
  in_flight: number;
  raw_queue_capacity: number;
  exploratory: boolean;
}

export interface SoundInputView {
  source: 'microphone' | 'computer';
  muted: boolean;
  /** In percent, 0 to 100. */
  volume: number;
  ended: boolean;
  /** Why it ended, unless it just did. */
  error: string | null;
}

export interface ShareSoundView {
  state: 'starting' | 'live' | 'ended';
  /** Whether every input is muted. */
  muted: boolean;
  /** Why the sound ended, unless it just did. The video goes on without it. */
  error: string | null;
  /** One or two. With two, one can end while the sound goes on. */
  inputs: SoundInputView[];
}

/** A change to one input of the running share. */
export interface SoundInputChange {
  input: SoundInputView['source'];
  muted?: boolean;
  volume?: number;
}

export interface ShareView {
  state: ShareLifecycleState;
  source: 'screen' | 'synthetic' | null;
  session_id: string | null;
  title: string | null;
  created_at: number | null;
  expires_at: number | null;
  access: 'public' | 'allowed' | null;
  allowed_agents: string[] | null;
  objects_published: number | null;
  viewers: number | null;
  finished: boolean;
  /** Null: the share has no sound. */
  sound?: ShareSoundView | null;
  effective_config?: EffectiveStreamConfigView | null;
}

export interface WatchView {
  watch_id: string | null;
  state: WatchLifecycleState;
  reconnect_attempt: number | null;
  session_id: string | null;
  connection_state: 'connected' | 'reconnecting' | 'completed' | 'shut_down' | 'failed' | null;
  pictures: number;
  epoch: number;
  width: number;
  height: number;
  finished: boolean;
  /** Whether the share is sending sound now. */
  sound?: boolean;
}

export interface DiagView {
  op: string;
  phase: string;
  phase_age_ms: number;
  video_socket: string;
}

export interface BuildInfoView {
  git_sha: string;
  git_short_sha: string;
  version: string;
  profile: string;
  target: string;
  os: string;
  arch: string;
  features: string[];
  dirty: boolean | null;
}

export interface ProcessView {
  cpu_seconds: number;
  cpu_percent_since_last: number;
  cpu_percent_total: number | null;
  cpu_percent_semantics: string;
  cpu_cores: number;
  rss_mb: number;
  threads: number;
  uptime_seconds: number;
}

export interface SubprocessView {
  pid: number;
  cpu_seconds: number;
  cpu_percent_since_last: number | null;
  cpu_percent_total: number | null;
  rss_mb: number;
  threads: number;
}

export interface PublisherMediaView {
  frames_captured: number;
  frames_encoded: number;
  objects_published: number;
  capture_fps: number;
  encode_fps: number;
  output_fps: number;
  encode_avg_ms: number;
  encode_p50_ms: number;
  encode_p95_ms: number;
  encode_max_ms: number;
  queue_wait_avg_ms: number;
  raw_queue_depth: number;
  raw_queue_capacity: number;
  source_dropped: number;
  encoder_queue_dropped: number;
  skipped_frames: number;
  encoded_bytes: number;
  bitrate_bps: number;
  rolling_bitrate_bps: number;
  bytes_per_frame: number;
  keyframes: number;
  keyframe_interval_ms: number;
  avg_keyframe_bytes: number;
  avg_interframe_bytes: number;
  first_object_ms: number | null;
  first_keyframe_ms: number | null;
}

export interface ViewerDiscardView {
  detached_socket: number;
  initial_buffer_overflow: number;
  waiting_for_keyframe: number;
  stale_generation: number;
  reattach_clear: number;
  detach_clear: number;
  queue_overflow: number;
  send_aborted: number;
  duplicate_objects: number;
  invalid_media: number;
  explicit_cancel: number;
  total: number;
}

export interface ViewerMediaView {
  objects_received: number;
  bytes_received: number;
  keyframes_received: number;
  objects_forwarded: number;
  bytes_forwarded: number;
  queue_dropped: number;
  queue_depth: number;
  queue_capacity: number;
  discards: ViewerDiscardView;
  bitrate_bps: number;
  media_time_ms: number;
}

export type BrowserAudioState =
  | 'muted'
  | 'connecting'
  | 'buffering'
  | 'playing'
  | 'autoplay_suspended'
  | 'no_audio_track'
  | 'missing_metadata'
  | 'invalid_credentials'
  | 'superseded'
  | 'temporarily_unavailable'
  | 'codec_unsupported'
  | 'worklet_unavailable'
  | 'insecure_context'
  | 'decoder_error'
  | 'protocol_error'
  | 'watch_ended';

export interface BrowserAudioTelemetry {
  state: BrowserAudioState;
  audio_generation: number | null;
  epoch: number;
  sample_rate: number | null;
  channels: number | null;
  output_sample_rate: number | null;
  clock_source: 'output_timestamp' | 'fallback_estimated' | 'unavailable';
  sync_mode: 'audio_master' | 'unaligned' | 'video_only';
  packets_received: number;
  packets_decoded: number;
  packets_dropped_invalid: number;
  packets_dropped_old_epoch: number;
  packets_dropped_out_of_order: number;
  packets_dropped_overflow: number;
  decoder_errors: number;
  decoder_resets: number;
  underrun_count: number;
  rebuffer_count: number;
  silence_ms: number;
  buffer_fill_ms: number;
  resampler_ratio: number;
  av_skew_ms: number | null;
  av_video_held: number;
  av_video_dropped_late: number;
}

export interface BrowserTelemetryReport {
  seq: number;
  ws_generation: number | null;
  epoch: number;
  chunks_received: number;
  decoder_inputs: number;
  frames_decoded: number;
  frames_rendered: number;
  dropped_before_render: number;
  decoder_errors: number;
  waiting_for_keyframe: boolean;
  discarded_waiting_for_keyframe: number;
  discarded_old_epoch: number;
  render_backlog: number;
  width: number;
  height: number;
  decode_fps: number | null;
  render_fps: number | null;
  first_decoded_ms: number | null;
  first_rendered_ms: number | null;
  refresh_recovery_ms: number | null;
  avg_decode_ms: number | null;
  avg_render_delay_ms: number | null;
  js_heap_used_mb: number | null;
  js_heap_limit_mb: number | null;
  hardware_concurrency: number | null;
  audio?: BrowserAudioTelemetry | null;
}

export interface BrowserTelemetryView extends BrowserTelemetryReport {
  watch_id: string;
  ws_generation: number;
  age_ms: number;
  rendering_measurement_note: string;
}

export interface EventView {
  name: string;
  at_ms: number;
  detail: string | null;
}

export interface OpView {
  id: string;
  kind: string;
  session_id: string | null;
  elapsed_ms: number;
  phase: string;
  phase_age_ms: number;
  terminal: string | null;
  failure_kind: string | null;
  finalisation_started_ms: number | null;
  finalisation_completed_ms: number | null;
  finalisation_duration_ms: number | null;
  finalisation_attempts: number;
  duplicate_finalisation: boolean;
  events: EventView[];
}

export interface DiagnosticsResponse {
  build: BuildInfoView;
  lease: Record<string, unknown> | null;
  effective_config: Record<string, unknown> | null;
  media: {
    process: ProcessView | null;
    capture_subprocess: SubprocessView | null;
    publisher: PublisherMediaView | null;
    viewer: ViewerMediaView | null;
    browser: BrowserTelemetryView | null;
  };
  resources: {
    active_shares: number;
    active_watches: number;
    video_sockets_open: number;
    encoded_queue_depth: number;
    encoded_queue_capacity: number;
    encoded_queue_dropped: number;
    operations_in_flight: number;
    runtime_tasks: number;
  };
  app_state: OuterAppState;
  liveness: {
    last_page_contact_age_ms: number;
    last_owner_contact_age_ms: number | null;
    video_sockets_open: number;
    video_socket_generation: number;
    stale_telemetry_rejected: number;
  };
  current_share: OpView | null;
  current_watch: OpView | null;
  recent: OpView[];
}

export interface AppStateView {
  state: OuterAppState;
  agent: string | null;
  share: ShareView | null;
  watch: WatchView | null;
  last_error: string | null;
  last_error_kind: WatchErrorKind | ShareErrorKind | null;
  last_notice: WatchNoticeKind | null;
  diag: DiagView | null;
  watch_token?: string | null;
  watch_owned?: boolean;
}

export interface SessionView {
  session_id: string;
  publisher: string;
  title: string | null;
  source: string;
  state: string;
  created_at: number;
  expires_at: number;
  private: boolean;
}

/** `computer`: everything the computer plays. `both`: that and the microphone. */
export type SoundSource = 'none' | 'microphone' | 'computer' | 'both';

export interface ShareRequest {
  source: 'screen' | 'synthetic';
  access?: 'public' | 'allowed';
  allowed_agents?: string[];
  title?: string;
  stream_config?: StreamConfigRequest;
  /** Omitted: no sound. */
  sound?: SoundSource;
}

export interface WatchRequest {
  session_id: string;
}

export interface ApiErrorBody {
  error: string;
  kind?: WatchErrorKind | string;
}

// --- Durable Social API types (Phase 5) ---

export interface DurableChannelProfile {
  agent: string;
  display_name: string;
  bio: string;
  avatar_url: string | null;
  action_hash?: string;
  timestamp_us?: number;
}

export interface PublishProfileRequest {
  display_name: string;
  bio: string;
  avatar_url: string | null;
}

export interface SocialFollowLists {
  following: string[];
  followers: string[];
}

export interface SocialModerationLists {
  moderators: string[];
  banned: string[];
}

export type BackendErrorCategory =
  | 'service_unavailable'
  | 'unauthorized'
  | 'expired'
  | 'ended'
  | 'not_found'
  | 'conflict'
  | 'bad_request'
  | 'transport_failed'
  | 'not_implemented'
  | 'server_error';

export class RealBackendError extends Error {
  readonly category: BackendErrorCategory;
  readonly status: number | null;
  readonly kind: string | null;

  constructor(
    message: string,
    category: BackendErrorCategory,
    status: number | null = null,
    kind: string | null = null
  ) {
    super(message);
    this.name = 'RealBackendError';
    this.category = category;
    this.status = status;
    this.kind = kind;
  }
}
