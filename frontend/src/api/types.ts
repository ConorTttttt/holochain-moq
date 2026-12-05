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
}

export interface DiagView {
  op_id: string;
  kind: string;
  phase: string;
  phase_age_ms: number;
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

export interface ShareRequest {
  source: 'screen' | 'synthetic';
  access?: 'public' | 'allowed';
  allowed_agents?: string[];
  title?: string;
  stream_config?: StreamConfigRequest;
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
