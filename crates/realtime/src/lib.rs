//! Ephemeral realtime data plane, backed by MoQ over QUIC.
//!
//! This crate never depends on `hdk`/`hdi` and never sees Holochain source
//! chain or DHT data. It only knows how to move ephemeral bytes between two
//! directly-connected peers. See `/ARCHITECTURE.md`.

pub mod access;
pub mod admission;
pub mod certs;
pub mod frames;
pub mod identity;
pub mod live;
pub mod media;
pub mod path;
pub mod publish;
pub mod quic_transport;
pub mod recovery;
pub mod renewal;
pub mod stats;
pub mod subscribe;
pub mod transport;
mod viewer_track;

pub use access::{
    AccessControl, AccessPolicy, Closer, RegisteredSession, SessionKind, DEFAULT_MAX_ADMISSION_AGE,
    MAX_ADMISSION_AGE, MIN_ADMISSION_AGE,
};
pub use admission::{
    admission_setup_error, admit_v2, signer_budget_peek, signer_budget_wait, SignerBudgetExhausted, binding_v2, decode_proof_v2, encode_proof_v2,
    is_admission_refused, present_proof, refusal_reason, retryable_admission_code,
    AdmissionIdentity, AdmissionRefused, AdmissionSetupError, Binding, DecodeError, ProofBytes,
    ProofSignature, ProofV2, Refusal, RefusalReason, RetryableAdmission,
    ACCESS_POLICY_CHANGED_CODE, ADMISSION_EXPIRED_CODE, ADMISSION_REFUSED_CODE,
    ADMISSION_REFUSED_REASON, PROOF_V2_LEN,
};
pub use frames::{
    publish_frames, FrameSource, GeneratedFrame, SequenceReport, SyntheticFrameSource,
};
pub use identity::{
    fingerprint_of_der_cert, short_fingerprint, transport_identity_from_hex,
    PinnedFingerprintVerifier,
};
pub use live::{
    LiveStats, MoqLivePublication, TrackHandle, TrackSpec, MAX_SUBSCRIBER_SESSIONS, MAX_TRACKS,
};
pub use media::{
    expected_object, next_media, publish_media, GroupedSyntheticSource, MediaObject,
    MediaObjectSource, MediaPublication, MediaReport,
};
pub use path::{PathKind, TransportPath};
pub use publish::{MoqPublication, MoqPublishNode};
pub use recovery::{
    decode_request, encode_request, KeyframeRequester, KeyframeRequests, PublisherStage,
    RecoveryError, RecoveryStats, CONTROL_NAMESPACE, CONTROL_TRACK,
};
pub use renewal::{AdmissionRenewalFailed, RenewalPolicy, RenewingSubscription};
pub use stats::{PublicationStats, QuicPathStats, Stat, SubscriptionStats};
pub use subscribe::{
    is_namespace_not_offered, is_track_absent, is_transport_lost, AdmissionSigner,
    MoqKeyframeRequester, MoqSubscribeNode, MoqSubscription, NamespaceNotOffered,
    ReceiveLimitExceeded, ReceiveLimits, TrackAbsent, TransportLost, SUBSCRIPTION_QUEUE_AGE,
    SUBSCRIPTION_QUEUE_CAPACITY, SUBSCRIPTION_QUEUE_MAX_BYTES,
};
pub use transport::{Publication, PublishTransport, SubscribeTransport, Subscription};
