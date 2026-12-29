//! Admission v2 (spec docs/networking/ADMISSION-V2-SPEC.md, Revision 2): how a *private*
//! session's viewer proves its Holochain agent identity to the publisher over MoQT.
//!
//! Wire framing, the channel binding and the viewer/publisher checks live here. What is signed
//! and how it is verified is `holochain_moq_protocol::admission`'s job (unchanged): the zome
//! signs `ADMISSION_CONTEXT || session_id || challenge || agent_raw`, and v2 only changes what
//! the 32-byte `challenge` contains.
//!
//! ```text
//! binding = SHA-256( BINDING_LABEL_V2 || 0x00 || role || freshness_mode || verifier_fp(32)
//!                    || exporter(32) || session_id(16) || agent_raw(32) )
//! challenge := binding
//!
//! wire (153 bytes, the first and only pre-admission object on the reverse control track):
//!   0 version=2 | 1 kind=3 | 2 role=0x01 | 3 freshness_mode=0x01
//!   4..57 agent (ASCII AgentPubKeyB64, 53) | 57..89 verifier_fp (32) | 89..153 signature (64)
//! ```
//!
//! * `exporter` is the TLS exporter of the connection the proof travels on (read by the
//!   transport wrapper from the same `quinn::Connection` it wraps into the session), so a proof
//!   is useless on any other connection.
//! * `verifier_fp` is the certificate fingerprint of the party the viewer believes it is
//!   talking to. A forwarder holds a different certificate than the real publisher, so a proof
//!   made for the forwarder names a verifier the real publisher is not.
//! * There is no global replay state: replay protection is the exporter and verifier binding
//!   plus a per-connection "one proof" flag in the publisher's session task.
//!
//! The proof object travels on the *existing* reverse control track
//! ([`crate::recovery::CONTROL_NAMESPACE`]) as a distinct `kind` (never overloading
//! [`crate::recovery::decode_request`]). A *public* session never touches any of this.
//!
//! There is no v1 and no negotiation: v1 objects are refused with
//! [`RefusalReason::V1Unsupported`], and a v2 object offered to a v1 publisher is refused by that
//! publisher's own decoder (the viewer then explains the likely version mismatch).
//!
//! # Close codes (R9)
//!
//! | code | meaning | class |
//! |---|---|---|
//! | `0x4144` | admission refused (fixed `hm-admission/...` tokens) | terminal |
//! | `0x4145` | admission AGE expired (`hm-admission/expired`) | retryable with a fresh proof on a new connection (not when it recurs within seconds) |
//! | `0x4146` | pre-admission overload / deadline | retryable |
//! | `0x4147` | access policy changed | retryable |
//!
//! # Maximum admission age (not a lease, not a deadline)
//!
//! Three different clocks exist and must not be confused:
//!
//! * the **connection-setup / admission DEADLINE** (`ADMISSION_DEADLINE`, 5 s): from the incoming
//!   connection to REGISTER; missing it closes `0x4146`;
//! * the **session lease** (`Session.expires_at`, application metadata in Holochain): whether a
//!   session may still be *joined*; never enforced on a connected viewer;
//! * the **admission age** (this section): measured from the moment a viewer is REGISTERED on a
//!   PRIVATE session. Public sessions have none.
//!
//! When it elapses the publisher closes the connection `0x4145 hm-admission/expired`. The age is
//! per-publication configuration on [`crate::access::AccessControl`]
//! (`with_max_admission_age`): default [`crate::access::DEFAULT_MAX_ADMISSION_AGE`] (15 min), hard
//! bounds [`crate::access::MIN_ADMISSION_AGE`]..[`crate::access::MAX_ADMISSION_AGE`]; zero means
//! "use the default", anything above the maximum is clamped, and there is NO unlimited setting. The
//! 200 ms floor exists so tests can exercise expiry; production values are minutes.
//!
//! ## What the age does and does not add
//!
//! Renewal is checked against the SAME in-memory policy as the first admission, so it does NOT
//! catch a stale allow-list: if the application's list is wrong, the renewal is wrong too. What the
//! age adds is a bound on how long ANY connection (and therefore any admission decision, including
//! one made under an older policy or by a since-compromised key) can keep streaming without a fresh
//! proof and a fresh policy check: at most the age, even if a `set_policy` revocation was lost or
//! never issued for that connection. It also gives long-lived connections a natural point to
//! re-verify identity binding to a new exporter. 15 minutes keeps that exposure bounded while one
//! signer call per connection per quarter hour stays negligible.
//!
//! ## Exception to "no Holochain calls during realtime delivery" (needs owner acceptance)
//!
//! The viewer's signer is a Holochain zome call on the application side. Renewal therefore makes
//! one such call per connection per renewal while media flows. This is an EXPLICIT EXCEPTION to the
//! hard rule "Holochain must not be called during realtime media delivery". What stays true: no
//! Holochain call happens for any media object or for keyframe recovery, and a proof is signed only
//! at connection start or renewal (rate-limited by [`MIN_SIGNING_INTERVAL`] per publisher and
//! session, and bounded per window by [`crate::renewal::RenewalPolicy`]). The default age is not
//! changed here; the exception needs the project owner's acceptance.
//!
//! ## Renewal
//!
//! A proof is bound to one connection, so renewal is a NEW connection with a fresh proof:
//! [`crate::renewal::RenewingSubscription`] starts the replacement before expiry (make-before-break,
//! with jitter), bounded per window with backoff, with one attempt reserved for after expiry.
//! `0x4144` (including revocation) stays terminal. `0x4145` is retryable with a fresh proof; the
//! node reconnect layer retries an expiry close, but treats an expiry that recurs within seconds of
//! a new session as terminal and rate-limits admission-coded closes. During the overlap a replacement
//! is admitted beyond the per-agent cap only while its predecessor is in its renewal phase
//! ([`crate::access::RENEWAL_PHASE`]), never above twice the cap.
//!
//! # A viewer without an identity
//!
//! A viewer that presents no proof to a private publisher is not refused explicitly: the publisher
//! cannot tell "no identity" from "slow signer", so it waits for the whole admission deadline and
//! closes with the retryable `0x4146 hm-admission/deadline`, which a reconnect loop will retry.
//! Callers should not dial a private session without an identity (`screenshare` fails locally with
//! `WatchError::IdentityRequired`). Wire behaviour is intentionally unchanged.
//!
//! # Deadline and signing latency
//!
//! The publisher's admission deadline (`ADMISSION_DEADLINE`, 5 s) runs from the incoming QUIC
//! connection and covers QUIC/TLS, MoQ setup, the viewer's SIGNING (a Holochain zome call in
//! production) and the proof read. A signer slower than the deadline minus the setup time loses and
//! the session is closed `0x4146 hm-admission/deadline` (retryable); each retry signs afresh.
//!
//! No peer-supplied data is ever echoed in a close reason or an error (R14).

use crate::quic_transport::{ChannelBinding, Exporter, PinnedConnection};
use crate::subscribe::AdmissionSigner;
use anyhow::{Context, Result};
use bytes::{BufMut, Bytes, BytesMut};
use holochain_moq_protocol::{
    agent_verifying_key, verify_proof, AgentPubKeyB64, Challenge, SessionId, TransportIdentity,
};
use sha2::{Digest, Sha256};
use std::fmt;

/// Wire version of the v2 proof object.
pub const WIRE_VERSION_V2: u8 = 2;
/// Kind byte of the v2 proof object (1 = keyframe request, 2 = retired v1 proof).
pub const KIND_ADMISSION_PROOF_V2: u8 = 3;
/// A direct viewer-to-publisher proof (0x02 and 0x03 are reserved and refused now).
pub const ROLE_DIRECT: u8 = 0x01;
/// Freshness comes from the TLS exporter (every other value is refused).
pub const FRESHNESS_EXPORTER: u8 = 0x01;
/// Domain label of the binding hash (34 bytes).
pub const BINDING_LABEL_V2: &[u8] = b"holochain-moq/admission-binding/v2";
/// Exact size of the v2 proof object; also the pre-admission control object bound.
pub const PROOF_V2_LEN: usize = 153;

const AGENT_B64_LEN: usize = 53;
const SIGNATURE_LEN: usize = 64;

/// Application close code a publisher ends a *refused* session with (ASCII "AD"). Terminal.
pub const ADMISSION_REFUSED_CODE: u32 = 0x4144;
/// The bare reason a pre-v2 publisher sends with [`ADMISSION_REFUSED_CODE`] (no `hm-admission/`
/// token). A v2 viewer that sees exactly this suggests the publisher may be running an older
/// version. v2 publishers never send it.
pub const ADMISSION_REFUSED_REASON: &str = "admission refused";
/// The maximum ADMISSION AGE elapsed (see the module docs). Retryable with a fresh proof on a new connection (see the module docs).
pub const ADMISSION_EXPIRED_CODE: u32 = 0x4145;
/// Fixed close reason for [`ADMISSION_EXPIRED_CODE`].
pub const EXPIRED_REASON: &str = "hm-admission/expired";
/// Pre-admission overload or deadline. Retryable. Same value as
/// [`crate::quic_transport::OVERLOAD_CODE`].
pub const PREADMISSION_OVERLOAD_CODE: u32 = crate::quic_transport::OVERLOAD_CODE;
/// The access policy changed under a connected session. Retryable.
pub const ACCESS_POLICY_CHANGED_CODE: u32 = 0x4147;
/// Fixed close reason for [`ACCESS_POLICY_CHANGED_CODE`].
pub const POLICY_CHANGED_REASON: &str = "hm-admission/policy-changed";

// ------------------------------------------------------------------------------------------
// Redacted newtypes (R14)
// ------------------------------------------------------------------------------------------

/// The 32-byte binding that is signed in the challenge slot. `Debug` is redacted; no
/// `Display`/`Serialize`.
#[derive(Clone, PartialEq, Eq)]
pub struct Binding([u8; 32]);

impl Binding {
    /// The challenge value to hand to the (unchanged) signer.
    pub fn as_challenge(&self) -> &Challenge {
        &self.0
    }
}

impl fmt::Debug for Binding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// A 64-byte Ed25519 proof signature. `Debug` is redacted; no `Display`/`Serialize`.
#[derive(Clone, PartialEq, Eq)]
pub struct ProofSignature([u8; SIGNATURE_LEN]);

impl ProofSignature {
    pub fn new(bytes: [u8; SIGNATURE_LEN]) -> Self {
        Self(bytes)
    }
}

impl fmt::Debug for ProofSignature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// An encoded proof object. `Debug` is redacted; no `Display`/`Serialize`.
#[derive(Clone, PartialEq, Eq)]
pub struct ProofBytes(Bytes);

impl ProofBytes {
    pub fn as_slice(&self) -> &[u8] {
        &self.0
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// The object to write on the control track.
    pub fn into_bytes(self) -> Bytes {
        self.0
    }
}

impl fmt::Debug for ProofBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

// ------------------------------------------------------------------------------------------
// Binding, encoding, decoding
// ------------------------------------------------------------------------------------------

/// `SHA-256(label || 0x00 || role || freshness_mode || verifier_fp || exporter || session_id ||
/// agent_raw)`. Used identically by the viewer (before signing) and the publisher (before
/// verifying); `exporter` is each side's own value for the same connection.
pub fn binding_v2(
    role: u8,
    freshness_mode: u8,
    verifier_fp: &TransportIdentity,
    exporter: &Exporter,
    session_id: SessionId,
    agent_raw: &[u8; 32],
) -> Binding {
    let mut h = Sha256::new();
    h.update(BINDING_LABEL_V2);
    h.update([0u8]);
    h.update([role, freshness_mode]);
    h.update(verifier_fp.fingerprint);
    h.update(exporter.as_bytes());
    h.update(session_id.0.as_bytes());
    h.update(agent_raw);
    Binding(h.finalize().into())
}

/// Encode a v2 proof object (exactly [`PROOF_V2_LEN`] bytes).
pub fn encode_proof_v2(
    agent: &AgentPubKeyB64,
    verifier_fp: &TransportIdentity,
    signature: &ProofSignature,
) -> Result<ProofBytes, DecodeError> {
    if agent.len() != AGENT_B64_LEN || !agent.is_ascii() {
        return Err(DecodeError::Malformed);
    }
    let mut b = BytesMut::with_capacity(PROOF_V2_LEN);
    b.put_u8(WIRE_VERSION_V2);
    b.put_u8(KIND_ADMISSION_PROOF_V2);
    b.put_u8(ROLE_DIRECT);
    b.put_u8(FRESHNESS_EXPORTER);
    b.put_slice(agent.as_bytes());
    b.put_slice(&verifier_fp.fingerprint);
    b.put_slice(&signature.0);
    debug_assert_eq!(b.len(), PROOF_V2_LEN);
    Ok(ProofBytes(b.freeze()))
}

/// A decoded (not yet verified) v2 proof object.
#[derive(Clone, PartialEq, Eq)]
pub struct ProofV2 {
    pub role: u8,
    pub freshness_mode: u8,
    pub agent: AgentPubKeyB64,
    pub verifier_fp: TransportIdentity,
    pub signature: ProofSignature,
}

impl fmt::Debug for ProofV2 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProofV2").finish_non_exhaustive()
    }
}

/// Why an object did not decode as a v2 proof (R4). There is no fallback and no negotiation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DecodeError {
    /// First byte is not 2. `legacy_v1` is true exactly when it is 1.
    #[error("unsupported admission wire version")]
    UnsupportedVersion { legacy_v1: bool },
    #[error("malformed admission proof object")]
    Malformed,
}

/// Decode one proof object. Byte 0 == 1 -> `UnsupportedVersion{legacy_v1: true}`; any other
/// non-2 first byte -> `UnsupportedVersion{legacy_v1: false}`; version 2 with the wrong length,
/// kind or agent text -> `Malformed`.
pub fn decode_proof_v2(bytes: &[u8]) -> Result<ProofV2, DecodeError> {
    match bytes.first() {
        None => return Err(DecodeError::Malformed),
        Some(1) => return Err(DecodeError::UnsupportedVersion { legacy_v1: true }),
        Some(&WIRE_VERSION_V2) => {}
        Some(_) => return Err(DecodeError::UnsupportedVersion { legacy_v1: false }),
    }
    if bytes.len() != PROOF_V2_LEN || bytes[1] != KIND_ADMISSION_PROOF_V2 {
        return Err(DecodeError::Malformed);
    }
    let agent = std::str::from_utf8(&bytes[4..4 + AGENT_B64_LEN])
        .map_err(|_| DecodeError::Malformed)?
        .to_string();
    let mut fp = [0u8; 32];
    fp.copy_from_slice(&bytes[4 + AGENT_B64_LEN..4 + AGENT_B64_LEN + 32]);
    let mut sig = [0u8; SIGNATURE_LEN];
    sig.copy_from_slice(&bytes[4 + AGENT_B64_LEN + 32..]);
    Ok(ProofV2 {
        role: bytes[2],
        freshness_mode: bytes[3],
        agent,
        verifier_fp: TransportIdentity { fingerprint: fp },
        signature: ProofSignature(sig),
    })
}

/// Is this control object an admission proof of any version (v1 kind 2 or v2 kind 3)? Used after
/// admission to recognise and ignore a further proof.
pub(crate) fn looks_like_proof(object: &[u8]) -> bool {
    matches!(
        (object.first(), object.get(1)),
        (Some(1), Some(2)) | (Some(2), Some(3))
    )
}

// ------------------------------------------------------------------------------------------
// Refusals (publisher side) and their viewer-visible classification
// ------------------------------------------------------------------------------------------

/// Why a publisher refused admission. Each maps to a fixed `hm-admission/...` close reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalReason {
    NotAllowed,
    InvalidProof,
    WrongVerifier,
    V1Unsupported,
    VersionUnsupported,
    Revoked,
    /// A bare `0x4144` with no `hm-admission/` token: what a pre-v2 publisher sends.
    Unspecified,
}

impl RefusalReason {
    /// The fixed close-reason token (`None` for [`RefusalReason::Unspecified`], which is never sent).
    pub fn token(self) -> Option<&'static str> {
        Some(match self {
            RefusalReason::NotAllowed => "hm-admission/not-allowed",
            RefusalReason::InvalidProof => "hm-admission/invalid-proof",
            RefusalReason::WrongVerifier => "hm-admission/wrong-verifier",
            RefusalReason::V1Unsupported => "hm-admission/v1-unsupported",
            RefusalReason::VersionUnsupported => "hm-admission/version-unsupported",
            RefusalReason::Revoked => "hm-admission/revoked",
            RefusalReason::Unspecified => return None,
        })
    }

    /// Classify a received close reason. Anything that is not exactly a known token (including
    /// the old bare "admission refused") is [`RefusalReason::Unspecified`]; peer text is never kept.
    pub fn from_close_reason(reason: &str) -> Self {
        [
            RefusalReason::NotAllowed,
            RefusalReason::InvalidProof,
            RefusalReason::WrongVerifier,
            RefusalReason::V1Unsupported,
            RefusalReason::VersionUnsupported,
            RefusalReason::Revoked,
        ]
        .into_iter()
        .find(|r| r.token() == Some(reason))
        .unwrap_or(RefusalReason::Unspecified)
    }

    /// User-facing text (R9).
    pub fn user_message(self) -> &'static str {
        match self {
            RefusalReason::Unspecified => {
                "Admission refused. The publisher may be running an older version without secure admission (v2). Ask them to upgrade."
            }
            RefusalReason::NotAllowed => "You are not on this session's allowed list.",
            RefusalReason::Revoked => "Your access to this session was removed by the publisher.",
            RefusalReason::InvalidProof | RefusalReason::WrongVerifier => {
                "Admission failed: secure identity check did not match this publisher."
            }
            RefusalReason::V1Unsupported | RefusalReason::VersionUnsupported => {
                "Admission refused: this viewer and the publisher use incompatible admission versions. Update both to the latest version."
            }
        }
    }
}

/// A publisher-side refusal: the close code and fixed reason a session is ended with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// `0x4144` + token. Terminal.
    Admission(RefusalReason),
    /// `0x4146` `hm-admission/deadline`. Retryable.
    Deadline,
    /// `0x4146` `hm-admission/overload`. Retryable.
    Overload,
    /// `0x4147` `hm-admission/policy-changed`. Retryable.
    PolicyChanged,
    /// `0x4145` `hm-admission/expired`: the admission age elapsed. Retryable once, with a fresh
    /// proof on a new connection.
    Expired,
}

impl Refusal {
    pub fn close_code(self) -> u32 {
        match self {
            Refusal::Admission(_) => ADMISSION_REFUSED_CODE,
            Refusal::Deadline | Refusal::Overload => PREADMISSION_OVERLOAD_CODE,
            Refusal::PolicyChanged => ACCESS_POLICY_CHANGED_CODE,
            Refusal::Expired => ADMISSION_EXPIRED_CODE,
        }
    }

    pub fn close_reason(self) -> &'static str {
        match self {
            Refusal::Admission(r) => r.token().unwrap_or(ADMISSION_REFUSED_REASON),
            Refusal::Deadline => crate::quic_transport::DEADLINE_REASON,
            Refusal::Overload => crate::quic_transport::OVERLOAD_REASON,
            Refusal::PolicyChanged => POLICY_CHANGED_REASON,
            Refusal::Expired => EXPIRED_REASON,
        }
    }
}

/// The publisher definitively refused this viewer's admission (close code `0x4144`). Deliberately
/// **not** [`crate::TransportLost`]: a lost transport is worth retrying, a refusal will not change
/// by trying again. See [`is_admission_refused`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{}", .reason.user_message())]
pub struct AdmissionRefused {
    pub reason: RefusalReason,
}

/// Is this (or any error it wraps) an [`AdmissionRefused`]?
pub fn is_admission_refused(err: &anyhow::Error) -> bool {
    err.chain().any(|e| e.is::<AdmissionRefused>())
}

/// The [`RefusalReason`] of an [`AdmissionRefused`] anywhere in the chain.
pub fn refusal_reason(err: &anyhow::Error) -> Option<RefusalReason> {
    err.chain()
        .find_map(|e| e.downcast_ref::<AdmissionRefused>())
        .map(|r| r.reason)
}

/// The publisher closed the session with a *retryable* admission code (`0x4146` overload or
/// deadline, `0x4147` policy changed, `0x4145` admission age expired). It wraps a [`crate::TransportLost`], so
/// [`crate::is_transport_lost`] (and therefore the reconnect layer) treats it as retryable, while
/// callers can still see the typed cause.
#[derive(Debug, thiserror::Error)]
#[error("the publisher asked this viewer to retry admission (close code {code:#x}, {reason})")]
pub struct RetryableAdmission {
    pub code: u32,
    /// One of the fixed `hm-admission/...` tokens, or `"unrecognised"`; never peer text.
    pub reason: &'static str,
    #[source]
    lost: crate::subscribe::TransportLost,
}

impl RetryableAdmission {
    pub(crate) fn new(code: u32, reason: &str) -> Self {
        let reason: &'static str = match reason {
            "hm-admission/overload" => "hm-admission/overload",
            "hm-admission/deadline" => "hm-admission/deadline",
            "hm-admission/policy-changed" => "hm-admission/policy-changed",
            _ => "unrecognised",
        };
        Self {
            code,
            reason,
            lost: crate::subscribe::TransportLost(format!(
                "admission close code {code:#x} ({reason})"
            )),
        }
    }
}

/// The retryable admission close code in the chain, if any.
pub fn retryable_admission_code(err: &anyhow::Error) -> Option<u32> {
    retryable_admission(err).map(|r| r.code)
}

/// The [`RetryableAdmission`] in the chain, if any.
pub fn retryable_admission(err: &anyhow::Error) -> Option<&RetryableAdmission> {
    err.chain()
        .find_map(|e| e.downcast_ref::<RetryableAdmission>())
}

/// A local failure to set up a proof. Terminal (never [`crate::TransportLost`]) and nothing was
/// sent to the publisher.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AdmissionSetupError {
    #[error("admission proofs require a connection pinned to the publisher's certificate")]
    Unpinned,
    #[error("the certificate the publisher presented does not match the pinned identity")]
    PinMismatch,
    #[error("the signer returned a different agent than this viewer's identity")]
    IdentityMismatch,
    #[error("the signed admission proof failed local verification")]
    SelfVerifyFailed,
    #[error("this viewer's own agent key is malformed")]
    MalformedOwnAgent,
    #[error("the connection's TLS exporter is unavailable")]
    ExporterUnavailable,
}

/// The [`AdmissionSetupError`] anywhere in the chain, if any.
pub fn admission_setup_error(err: &anyhow::Error) -> Option<AdmissionSetupError> {
    err.chain()
        .find_map(|e| e.downcast_ref::<AdmissionSetupError>())
        .copied()
}

// ------------------------------------------------------------------------------------------
// Viewer: present a proof
// ------------------------------------------------------------------------------------------

/// Who the viewer proves to be (the signer call happens INSIDE the publisher's admission
/// deadline - see the module docs; a slow conductor shows up as retryable `0x4146`): its Holochain agent (known BEFORE signing) and the signer that
/// holds the key (the application layer's `HolochainPeerDirectory::sign_admission_proof`; this
/// crate never constructs one).
#[derive(Clone)]
pub struct AdmissionIdentity {
    pub agent: AgentPubKeyB64,
    pub signer: AdmissionSigner,
}

impl AdmissionIdentity {
    pub fn new(agent: AgentPubKeyB64, signer: AdmissionSigner) -> Self {
        Self { agent, signer }
    }
}

impl fmt::Debug for AdmissionIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AdmissionIdentity").finish_non_exhaustive()
    }
}

/// Build (but do not send) the v2 proof for `pinned` (R5 steps 1-7). Requires a
/// [`PinnedConnection`], so a proof cannot be produced for a connection that was never pinned;
/// `expected_pin` is the pin the connection was dialled with (`None` = the test-only unpinned
/// endpoint, which can never present a proof).
///
/// Order, all before anything is sent: pin present; own agent parses; presented certificate equals
/// the pin; binding computed from this connection's exporter; signer called (once); returned agent
/// equals `identity.agent` (else [`AdmissionSetupError::IdentityMismatch`]); proof self-verified
/// (else [`AdmissionSetupError::SelfVerifyFailed`]).
///
/// ```compile_fail
/// // A forged connection cannot exist: `VerifiedPeer::new` is private to the transport wrapper,
/// // so no `PinnedConnection` can be built outside it.
/// use holochain_moq_realtime::quic_transport::VerifiedPeer;
/// let _ = VerifiedPeer::new(holochain_moq_protocol::TransportIdentity { fingerprint: [0; 32] });
/// ```
pub async fn present_proof(
    pinned: &PinnedConnection,
    expected_pin: Option<&TransportIdentity>,
    session_id: SessionId,
    identity: &AdmissionIdentity,
) -> Result<ProofBytes> {
    present_proof_via(
        pinned,
        expected_pin,
        session_id,
        identity,
        SigningRoute::Primary,
    )
    .await
}

/// [`present_proof`], charging the signature to `route` as well (see [`SigningRoute`]).
pub(crate) async fn present_proof_via(
    pinned: &PinnedConnection,
    expected_pin: Option<&TransportIdentity>,
    session_id: SessionId,
    identity: &AdmissionIdentity,
    route: SigningRoute,
) -> Result<ProofBytes> {
    // 1. Pinned.
    let Some(pin) = expected_pin else {
        return Err(AdmissionSetupError::Unpinned.into());
    };
    // 2. Own agent.
    let key = agent_verifying_key(&identity.agent)
        .map_err(|_| anyhow::Error::from(AdmissionSetupError::MalformedOwnAgent))?;
    let agent_raw = *key.as_bytes();
    // 3. The certificate actually presented on THIS connection equals the pin.
    let presented = pinned
        .binding
        .peer_fp
        .as_ref()
        .ok_or(AdmissionSetupError::PinMismatch)?;
    if presented != pin || pinned.verified_peer.identity() != pin {
        return Err(AdmissionSetupError::PinMismatch.into());
    }
    // 4. Binding from this connection's exporter.
    let binding = binding_v2(
        ROLE_DIRECT,
        FRESHNESS_EXPORTER,
        presented,
        &pinned.binding.exporter,
        session_id,
        &agent_raw,
    );
    // 5. Sign (exactly one signer call per attempt), no faster than MIN_SIGNING_INTERVAL per
    // (publisher, session): a misbehaving renewal or reconnect loop cannot turn into a stream of
    // conductor zome calls.
    signing_slot(pin, session_id, route)
        .await
        .map_err(anyhow::Error::from)?;
    let (agent, signature) = (identity.signer)(session_id, *binding.as_challenge())
        .await
        .context("signing the admission proof")?;
    // 6. Signed as who we said we are.
    if agent != identity.agent {
        return Err(AdmissionSetupError::IdentityMismatch.into());
    }
    // 7. Self-verify with the unchanged protocol verifier.
    if verify_proof(session_id, binding.as_challenge(), &agent, &signature).is_err() {
        return Err(AdmissionSetupError::SelfVerifyFailed.into());
    }
    encode_proof_v2(&agent, presented, &ProofSignature(signature))
        .map_err(|_| AdmissionSetupError::MalformedOwnAgent.into())
}

// ------------------------------------------------------------------------------------------
// Signer budget (sliding window) and spacing
// ------------------------------------------------------------------------------------------

/// DEF: SIGNER BUDGET - the enforced bound on signer (Holochain zome) calls made through
/// [`present_proof`], checked BEFORE every signer call (so `establish` retries, reconnects and
/// renewals alike), under one lock, as THREE sliding windows that must all have room:
///
/// 1. per SESSION id (`SIGNER_SESSION_*`): the key a hostile publisher CANNOT rotate (it does not
///    control the session id the viewer asks for; rotating its certificate or advertising a relay
///    pin gives it nothing);
/// 2. per (publisher certificate fingerprint, session id) (`SIGNER_PIN_*`): an ADDITIONAL limit per
///    publication. It has the same per-minute cap as the session window and a LOWER hourly cap
///    (a pin carries about half of a session's connections);
/// 3. one process-wide ceiling (`SIGNER_GLOBAL_*`) across every session.
///
/// SIZING (production minimum admission age: 5 minutes; `MIN_ADMISSION_AGE`, 200 ms, is a TEST
/// floor only). Supported maximum: 4 audio+video watches of one stream = 8 connections per session
/// (2 pins, 4 connections per pin). A renewal cycle is 0.75 x age minus up to 0.10 x age of
/// jitter, i.e. 0.65 to 0.75 x age. At 300 s that is 195 to 225 s, so 16.0 to 18.5 cycles per hour
/// per connection. Per hour per session: 8 x 18.5 = 148 renewals + 3 network blips x 8 = 24 =
/// 172, cap 240 (about 1.4x margin for retries). Per pin: 4 x 18.5 = 74 + 12 = 86, cap 120. At the
/// 15-minute default it is 5.3 cycles per hour, far below. A blip reconnects all 8 connections at
/// once, so the per-minute caps are 8. Global hourly cap 960: four sessions at
/// once fit up to 180 per hour each (see FAIR SHARE).
///
/// ASSUMPTIONS: default `RenewalPolicy` only (a renew fraction down to 0.5 is accepted by
/// `validated()` and would exceed the session cap at 300 s: 8 x 30 + 24 = 264 > 240); successful
/// renewals only (retries after `0x4146` can add up to 8 x 4 x 12 = 384 per hour); the 5-minute
/// minimum is documentation only (`MIN_ADMISSION_AGE` is 200 ms in code); at the 15-minute default
/// and the 0.65 jitter end it is 6.2 cycles per hour; the process-wide cap supports about 4
/// sessions at the 5-minute maximum load.
///
/// FAIR SHARE of the process-wide window. The caps above are ceilings. Within the process-wide one
/// every session has a fixed guarantee (`SIGNER_GUARANTEED_*`); signatures above it are BORROWED,
/// and all sessions together may borrow only what is left once [`SIGNER_FAIR_SESSIONS`] guarantees
/// are set aside. With `n_i` signatures of session `i` in a window and guarantee `G`, the total is
/// `sum(min(n_i, G)) + borrowed`, so with at most that many sessions a session below `G` always
/// finds a free slot, whatever the others do and in whatever order they start. Hostile private
/// sessions therefore cannot starve the renewals and reconnects of another watched session. The key
/// is the session id, which the VIEWER chooses: a publisher cannot mint more of them. The rule only
/// ever refuses a signature the plain ceilings would have allowed, never the reverse.
///
/// The guarantee covers one audio+video watch at the 5-minute minimum age (2 x 18.5 + 6 = 43 per
/// hour). Borrowing covers the documented maximum: eight sessions may all use their whole
/// per-minute cap at once (8 x 8 = 64), and four sessions may sign 172 per hour each. COST: with five
/// sessions at that maximum some are refused where the plain ceiling (960) would still have had room.
///
/// FALLBACK SHARE of the session window: a relay dialled because the advertised direct path failed
/// ([`SigningRoute::Fallback`]) may take at most `SIGNER_FALLBACK_*` of the session's signatures, so
/// a hostile relay always leaves room in the SESSION window for the direct path to recover. It does
/// spend the session's process-wide guarantee, so a hostile relay together with other hostile
/// sessions that borrow the whole pool can still make the direct path wait. COST: a viewer whose direct
/// path never works and that opens more than `SIGNER_FALLBACK_SHORT_CAP` connections to one session
/// within a minute waits for the rest.
///
/// RESIDUAL (stated, not prevented): with more than [`SIGNER_FAIR_SESSIONS`] sessions signing in the
/// same hour the guarantees are no longer all covered; several connections of ONE session (tabs,
/// audio and video) share that session's window first come, first served; and the budget is per
/// process. When it is exhausted a stream waits at most `max_budget_wait` and then fails visibly.
pub const SIGNER_SHORT_WINDOW: std::time::Duration = std::time::Duration::from_secs(60);
pub const SIGNER_LONG_WINDOW: std::time::Duration = std::time::Duration::from_secs(60 * 60);
pub const SIGNER_SESSION_SHORT_CAP: usize = 8;
pub const SIGNER_SESSION_LONG_CAP: usize = 240;
pub const SIGNER_PIN_SHORT_CAP: usize = 8;
pub const SIGNER_PIN_LONG_CAP: usize = 120;
pub const SIGNER_GLOBAL_SHORT_CAP: usize = 64;
pub const SIGNER_GLOBAL_LONG_CAP: usize = 960;
/// How many concurrently signing sessions the guarantees cover.
pub const SIGNER_FAIR_SESSIONS: usize = 8;
/// The part of the process-wide window each of those sessions can always use.
pub const SIGNER_GUARANTEED_SHORT: usize = 4;
pub const SIGNER_GUARANTEED_LONG: usize = 60;
/// Most of a session's signatures that may go to a relay standing in for a failed direct path: all
/// but 2 per minute and one guarantee per hour.
pub const SIGNER_FALLBACK_SHORT_CAP: usize = SIGNER_SESSION_SHORT_CAP - 2;
pub const SIGNER_FALLBACK_LONG_CAP: usize = SIGNER_SESSION_LONG_CAP - SIGNER_GUARANTEED_LONG;

/// Which path a signature is for. Budget accounting only: it is not part of the proof, and every
/// route is pinned and verified identically.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SigningRoute {
    /// The direct path, or a relay that is the only advertised path.
    #[default]
    Primary,
    /// A relay dialled because an advertised direct path could not be established.
    Fallback,
}

/// DEF: minimum spacing between signer calls for one key (a DELAY, never a refusal). A cheap
/// burst-smoother in front of the budget; it is NOT the bound (the budget is) and not a security
/// boundary: a caller can bypass both by calling its signer directly. WHERE both sit: inside
/// [`present_proof`], immediately before the signer is called; `MoqSubscribeNode::subscribe` calls
/// it once per connection, in the session task, AFTER QUIC and MoQ setup succeeded.
pub const MIN_SIGNING_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);

/// The signer budget is exhausted for this (publisher, session): the signer was NOT called. It is
/// retryable after `retry_after` (not terminal, not a refusal, not a failed admission) and wraps a
/// [`crate::TransportLost`], so the reconnect layer retries; the layers above wait `retry_after`
/// instead of retrying at once.
#[derive(Debug, thiserror::Error)]
#[error("the signer budget is exhausted; retry after {retry_after:?}")]
pub struct SignerBudgetExhausted {
    pub retry_after: std::time::Duration,
    #[source]
    lost: crate::subscribe::TransportLost,
}

impl SignerBudgetExhausted {
    pub fn new(retry_after: std::time::Duration) -> Self {
        Self {
            retry_after,
            lost: crate::subscribe::TransportLost("signer budget exhausted".into()),
        }
    }
}

/// How long to wait before signing again, if `err` is (or wraps) a [`SignerBudgetExhausted`].
pub fn signer_budget_wait(err: &anyhow::Error) -> Option<std::time::Duration> {
    err.chain()
        .find_map(|e| e.downcast_ref::<SignerBudgetExhausted>())
        .map(|b| b.retry_after)
}

#[derive(Clone, Copy)]
struct BudgetLimits {
    session: (usize, usize),
    pin: (usize, usize),
    fallback: (usize, usize),
    global: (usize, usize),
}

const PRODUCTION_LIMITS: BudgetLimits = BudgetLimits {
    session: (SIGNER_SESSION_SHORT_CAP, SIGNER_SESSION_LONG_CAP),
    pin: (SIGNER_PIN_SHORT_CAP, SIGNER_PIN_LONG_CAP),
    fallback: (SIGNER_FALLBACK_SHORT_CAP, SIGNER_FALLBACK_LONG_CAP),
    global: (SIGNER_GLOBAL_SHORT_CAP, SIGNER_GLOBAL_LONG_CAP),
};

type SlotKey = ([u8; 32], [u8; 16]);
type Log = std::collections::VecDeque<tokio::time::Instant>;
type SessionKey = [u8; 16];

struct Slots {
    /// Next allowed signing instant per (pin, session) (spacing).
    next: std::collections::HashMap<SlotKey, tokio::time::Instant>,
    pin: std::collections::HashMap<SlotKey, Log>,
    session: std::collections::HashMap<SessionKey, Log>,
    /// The part of `session` that went to [`SigningRoute::Fallback`].
    fallback: std::collections::HashMap<SessionKey, Log>,
    /// Every grant with the session it went to, oldest first.
    global: std::collections::VecDeque<(tokio::time::Instant, SessionKey)>,
    limits: BudgetLimits,
}

impl Slots {
    fn new(limits: BudgetLimits) -> Self {
        Slots {
            next: Default::default(),
            pin: Default::default(),
            session: Default::default(),
            fallback: Default::default(),
            global: Default::default(),
            limits,
        }
    }
}

fn slots() -> &'static std::sync::Mutex<Slots> {
    static SLOTS: std::sync::OnceLock<std::sync::Mutex<Slots>> = std::sync::OnceLock::new();
    SLOTS.get_or_init(|| std::sync::Mutex::new(Slots::new(PRODUCTION_LIMITS)))
}

/// TEST ONLY: lift the signer budget so the many-connection regression suites are not throttled
/// (production limits are constants and cannot be changed).
#[cfg(any(test, feature = "test-insecure"))]
pub fn relax_signer_budget_for_tests() {
    let m = (usize::MAX, usize::MAX);
    slots().lock().unwrap().limits = BudgetLimits {
        session: m,
        pin: m,
        fallback: m,
        global: m,
    };
}

/// TEST ONLY: record `count` grants for `session_id` as if they were taken `ago` ago (the
/// PRODUCTION caps and window logic stay in force), so a test can start from an exhausted or
/// nearly exhausted budget without making that many real signatures.
#[cfg(any(test, feature = "test-insecure"))]
pub fn inject_signer_grants_for_tests(
    session_id: SessionId,
    count: usize,
    ago: std::time::Duration,
) {
    let at = tokio::time::Instant::now() - ago;
    let mut s = slots().lock().unwrap();
    let log = s.session.entry(*session_id.0.as_bytes()).or_default();
    for _ in 0..count {
        log.push_back(at);
    }
}

/// TEST ONLY: restore the production limits and forget all history.
#[cfg(any(test, feature = "test-insecure"))]
pub fn reset_signer_budget_for_tests() {
    *slots().lock().unwrap() = Slots::new(PRODUCTION_LIMITS);
}

/// Prune `log` and say how long until one more grant fits under `(short, long)`, or `None`.
fn wait_for(
    log: &mut Log,
    caps: (usize, usize),
    now: tokio::time::Instant,
) -> Option<std::time::Duration> {
    while log
        .front()
        .is_some_and(|t| now.saturating_duration_since(*t) >= SIGNER_LONG_WINDOW)
    {
        log.pop_front();
    }
    let pad = std::time::Duration::from_millis(1);
    let mut wait: Option<std::time::Duration> = None;
    let in_short: Vec<_> = log
        .iter()
        .filter(|t| now.saturating_duration_since(**t) < SIGNER_SHORT_WINDOW)
        .copied()
        .collect();
    if in_short.len() >= caps.0 {
        // The grant whose departure leaves room is the (len - cap + 1)-th oldest.
        let t = in_short[in_short.len() - caps.0];
        wait = Some((t + SIGNER_SHORT_WINDOW).saturating_duration_since(now) + pad);
    }
    if log.len() >= caps.1 {
        let t = log[log.len() - caps.1];
        let w = (t + SIGNER_LONG_WINDOW).saturating_duration_since(now) + pad;
        wait = Some(wait.map_or(w, |x| x.max(w)));
    }
    wait
}

/// How long until `session` may take one more signature from the process-wide window of length
/// `window`, or `None` if it may now. `grants` are the grants inside that window, oldest first.
///
/// Below its `guaranteed` part a session only needs a free slot; above it, it borrows from the pool
/// that is left once [`SIGNER_FAIR_SESSIONS`] guarantees are set aside. Every term only falls as
/// grants age out, so the first moment it fits is exact.
fn global_wait(
    grants: &[(tokio::time::Instant, SessionKey)],
    session: SessionKey,
    cap: usize,
    guaranteed: usize,
    window: std::time::Duration,
    now: tokio::time::Instant,
) -> Option<std::time::Duration> {
    let pool = cap.saturating_sub(SIGNER_FAIR_SESSIONS * guaranteed);
    let mut used: std::collections::HashMap<SessionKey, usize> = std::collections::HashMap::new();
    for (_, s) in grants {
        *used.entry(*s).or_default() += 1;
    }
    let mut own = used.get(&session).copied().unwrap_or(0);
    let mut borrowed: usize = used.values().map(|n| n.saturating_sub(guaranteed)).sum();
    let mut total = grants.len();
    let fits = |own: usize, borrowed: usize, total: usize| {
        total < cap && (own < guaranteed || borrowed < pool)
    };
    if fits(own, borrowed, total) {
        return None;
    }
    // Let the grants age out one by one until it fits (it does at the latest when none are left).
    for (at, s) in grants {
        total -= 1;
        if let Some(n) = used.get_mut(s) {
            if *n > guaranteed {
                borrowed -= 1;
            }
            *n -= 1;
        }
        if *s == session {
            own -= 1;
        }
        if fits(own, borrowed, total) {
            return Some(
                (*at + window).saturating_duration_since(now) + std::time::Duration::from_millis(1),
            );
        }
    }
    Some(window)
}

/// The process-wide check over both windows (see [`global_wait`]).
fn global_budget_wait(
    s: &mut Slots,
    session: SessionKey,
    now: tokio::time::Instant,
) -> Option<std::time::Duration> {
    while s
        .global
        .front()
        .is_some_and(|(t, _)| now.saturating_duration_since(*t) >= SIGNER_LONG_WINDOW)
    {
        s.global.pop_front();
    }
    let caps = s.limits.global;
    let long: &[_] = s.global.make_contiguous();
    let first_short =
        long.partition_point(|(t, _)| now.saturating_duration_since(*t) >= SIGNER_SHORT_WINDOW);
    let a = global_wait(
        &long[first_short..],
        session,
        caps.0,
        SIGNER_GUARANTEED_SHORT,
        SIGNER_SHORT_WINDOW,
        now,
    );
    let b = global_wait(
        long,
        session,
        caps.1,
        SIGNER_GUARANTEED_LONG,
        SIGNER_LONG_WINDOW,
        now,
    );
    a.into_iter().chain(b).max()
}

/// Take one signature from the budget for `key` at `now`, or say how long until one frees up.
/// Every window is checked first; a grant is recorded in all of them or none.
fn take_budget(
    s: &mut Slots,
    key: SlotKey,
    route: SigningRoute,
    now: tokio::time::Instant,
) -> Result<(), std::time::Duration> {
    fn prune<K>(m: &mut std::collections::HashMap<K, Log>, now: tokio::time::Instant) {
        if m.len() > 1024 {
            m.retain(|_, g| {
                g.back()
                    .is_some_and(|t| now.duration_since(*t) < SIGNER_LONG_WINDOW)
            });
        }
    }
    prune(&mut s.pin, now);
    prune(&mut s.session, now);
    prune(&mut s.fallback, now);
    let l = s.limits;
    let fallback = route == SigningRoute::Fallback;
    let waits = [
        wait_for(s.session.entry(key.1).or_default(), l.session, now),
        wait_for(s.pin.entry(key).or_default(), l.pin, now),
        if fallback {
            wait_for(s.fallback.entry(key.1).or_default(), l.fallback, now)
        } else {
            None
        },
        global_budget_wait(s, key.1, now),
    ];
    if let Some(w) = waits.into_iter().flatten().max() {
        return Err(w);
    }
    s.session.entry(key.1).or_default().push_back(now);
    s.pin.entry(key).or_default().push_back(now);
    if fallback {
        s.fallback.entry(key.1).or_default().push_back(now);
    }
    s.global.push_back((now, key.1));
    Ok(())
}

/// How long until the SESSION-level and process-wide windows have room for one more signature
/// (`None` = room now). Does NOT take a grant. The per-pin and relay-fallback windows depend on the
/// path and are not known before dialling, so a `None` here does not guarantee the signer budget at `present_proof`; a `Some` is a sure
/// refusal, so callers use it to avoid dialling a throttled attempt.
pub fn signer_budget_peek(session_id: SessionId) -> Option<std::time::Duration> {
    let mut s = slots().lock().unwrap();
    let now = tokio::time::Instant::now();
    let l = s.limits;
    let a = wait_for(
        s.session.entry(*session_id.0.as_bytes()).or_default(),
        l.session,
        now,
    );
    let b = global_budget_wait(&mut s, *session_id.0.as_bytes(), now);
    a.into_iter().chain(b).max()
}

/// Budget check (no waiting: an exhausted budget is an immediate typed error, never a busy wait),
/// then the spacing delay (cancellable: it is just an await inside the caller's select).
async fn signing_slot(
    pin: &TransportIdentity,
    session_id: SessionId,
    route: SigningRoute,
) -> Result<(), SignerBudgetExhausted> {
    let key = (pin.fingerprint, *session_id.0.as_bytes());
    let (now, at) = {
        let mut s = slots().lock().unwrap();
        // `now` is taken INSIDE the lock so the window logs stay sorted across threads.
        let now = tokio::time::Instant::now();
        take_budget(&mut s, key, route, now).map_err(SignerBudgetExhausted::new)?;
        if s.next.len() > 1024 {
            s.next
                .retain(|_, t| *t + std::time::Duration::from_secs(60) > now);
        }
        let at = s.next.get(&key).map_or(now, |next| (*next).max(now));
        s.next.insert(key, at + MIN_SIGNING_INTERVAL);
        (now, at)
    };
    if at > now {
        tokio::time::sleep_until(at).await;
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------
// Publisher: verify a proof
// ------------------------------------------------------------------------------------------

/// Verify one received proof object against THIS connection (R7 VERIFY): at most
/// [`PROOF_V2_LEN`] bytes; decode; role and freshness mode `0x01`; `verifier_fp` equals our own
/// certificate fingerprint; binding recomputed from the SERVER's exporter; unchanged
/// `verify_proof`. Returns the proven agent. Membership of the agent in the allow-list is NOT
/// checked here: that happens atomically at registration (see [`crate::access::AccessControl`]).
pub fn admit_v2(
    object: &[u8],
    session_id: SessionId,
    binding: &ChannelBinding,
) -> Result<AgentPubKeyB64, RefusalReason> {
    if object.len() > PROOF_V2_LEN {
        return Err(RefusalReason::InvalidProof);
    }
    let proof = decode_proof_v2(object).map_err(|e| match e {
        // A v1 PROOF is 119 bytes of version 1 / kind 2; a version-1 keyframe request (kind 1)
        // arriving first is simply not a proof.
        DecodeError::UnsupportedVersion { legacy_v1: true } if object.get(1) == Some(&2) => {
            RefusalReason::V1Unsupported
        }
        DecodeError::UnsupportedVersion { legacy_v1: true } => RefusalReason::InvalidProof,
        DecodeError::UnsupportedVersion { legacy_v1: false } => RefusalReason::VersionUnsupported,
        DecodeError::Malformed => RefusalReason::InvalidProof,
    })?;
    if proof.role != ROLE_DIRECT || proof.freshness_mode != FRESHNESS_EXPORTER {
        return Err(RefusalReason::VersionUnsupported);
    }
    let Some(own) = binding.local_fp.as_ref() else {
        return Err(RefusalReason::InvalidProof);
    };
    if &proof.verifier_fp != own {
        // Redacted: only the first bytes of each fingerprint are ever logged.
        tracing::debug!(
            claimed_fp = %fp_prefix(&proof.verifier_fp),
            own_fp = %fp_prefix(own),
            "possible_forwarding: proof names a different verifier"
        );
        return Err(RefusalReason::WrongVerifier);
    }
    let key = agent_verifying_key(&proof.agent).map_err(|_| RefusalReason::InvalidProof)?;
    // A small-order key can make signatures verify for many messages: never admit one.
    if key.is_weak() {
        return Err(RefusalReason::InvalidProof);
    }
    let expected = binding_v2(
        ROLE_DIRECT,
        FRESHNESS_EXPORTER,
        own,
        &binding.exporter,
        session_id,
        key.as_bytes(),
    );
    verify_proof(
        session_id,
        expected.as_challenge(),
        &proof.agent,
        &proof.signature.0,
    )
    .map_err(|_| RefusalReason::InvalidProof)?;
    Ok(proof.agent)
}

/// First 8 hex characters of a fingerprint (the only fingerprint text ever logged).
pub(crate) fn fp_prefix(fp: &TransportIdentity) -> String {
    fp.fingerprint[..4]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    //! UNIT tests of framing, binding and verification logic. They run no network and say
    //! nothing about the transport; real-transport behaviour is in `tests/admission_v2.rs`.
    use super::*;
    use crate::quic_transport::{ChannelBinding, Exporter, TransportMode};
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use ed25519_dalek::{Signer, SigningKey};
    use holochain_moq_protocol::signing_payload;

    fn keypair(seed: u8) -> (SigningKey, AgentPubKeyB64) {
        let signing = SigningKey::from_bytes(&[seed; 32]);
        let mut raw = vec![0x84, 0x20, 0x24];
        raw.extend_from_slice(signing.verifying_key().as_bytes());
        raw.extend_from_slice(&[0; 4]);
        (signing, format!("u{}", URL_SAFE_NO_PAD.encode(raw)))
    }

    fn fp(b: u8) -> TransportIdentity {
        TransportIdentity {
            fingerprint: [b; 32],
        }
    }

    fn server_binding(own: u8, exp: u8) -> ChannelBinding {
        ChannelBinding {
            mode: TransportMode::WebTransport,
            exporter: Exporter::for_tests([exp; 32]),
            local_fp: Some(fp(own)),
            peer_fp: None,
        }
    }

    fn make_proof(
        key: &SigningKey,
        agent: &AgentPubKeyB64,
        sid: SessionId,
        verifier: u8,
        exporter: u8,
    ) -> ProofBytes {
        let b = binding_v2(
            ROLE_DIRECT,
            FRESHNESS_EXPORTER,
            &fp(verifier),
            &Exporter::for_tests([exporter; 32]),
            sid,
            key.verifying_key().as_bytes(),
        );
        let payload = signing_payload(sid, b.as_challenge(), &key.verifying_key());
        encode_proof_v2(
            agent,
            &fp(verifier),
            &ProofSignature(key.sign(&payload).to_bytes()),
        )
        .unwrap()
    }

    fn sid(n: u128) -> SessionId {
        SessionId(uuid::Uuid::from_u128(n))
    }

    #[test]
    fn proof_object_is_153_bytes_and_round_trips() {
        let (k, a) = keypair(1);
        let p = make_proof(&k, &a, sid(1), 7, 9);
        assert_eq!(p.len(), 153);
        let d = decode_proof_v2(p.as_slice()).unwrap();
        assert_eq!(
            (d.role, d.freshness_mode, d.agent.as_str()),
            (1, 1, a.as_str())
        );
        assert_eq!(d.verifier_fp, fp(7));
        assert_eq!(&p.as_slice()[..4], &[2, 3, 1, 1]);
    }

    #[test]
    fn decoder_rules_per_r4() {
        let (k, a) = keypair(1);
        let ok = make_proof(&k, &a, sid(1), 7, 9).into_bytes().to_vec();
        let mut v1 = ok.clone();
        v1[0] = 1;
        assert_eq!(
            decode_proof_v2(&v1).unwrap_err(),
            DecodeError::UnsupportedVersion { legacy_v1: true }
        );
        for v in [0u8, 3, 4, 255] {
            let mut x = ok.clone();
            x[0] = v;
            assert_eq!(
                decode_proof_v2(&x).unwrap_err(),
                DecodeError::UnsupportedVersion { legacy_v1: false },
                "{v}"
            );
        }
        let mut wrong_kind = ok.clone();
        wrong_kind[1] = 2;
        assert_eq!(
            decode_proof_v2(&wrong_kind).unwrap_err(),
            DecodeError::Malformed
        );
        assert_eq!(
            decode_proof_v2(&ok[..152]).unwrap_err(),
            DecodeError::Malformed
        );
        let mut long = ok.clone();
        long.push(0);
        assert_eq!(decode_proof_v2(&long).unwrap_err(), DecodeError::Malformed);
        assert_eq!(decode_proof_v2(&[]).unwrap_err(), DecodeError::Malformed);
        let mut bad_agent = ok;
        bad_agent[10] = 0xff;
        assert_eq!(
            decode_proof_v2(&bad_agent).unwrap_err(),
            DecodeError::Malformed
        );
    }

    #[test]
    fn keyframe_requests_and_proofs_are_never_confused() {
        use crate::recovery::{decode_request, encode_request};
        let (k, a) = keypair(1);
        let proof = make_proof(&k, &a, sid(1), 7, 9);
        assert!(decode_request(proof.as_slice()).is_err());
        assert!(decode_proof_v2(&encode_request(42)).is_err());
        assert!(looks_like_proof(proof.as_slice()));
        assert!(!looks_like_proof(&encode_request(42)));
    }

    #[test]
    fn binding_changes_with_every_input() {
        let (k, _) = keypair(1);
        let raw = *k.verifying_key().as_bytes();
        let e = Exporter::for_tests([1; 32]);
        let base = binding_v2(1, 1, &fp(2), &e, sid(3), &raw);
        assert_eq!(base, binding_v2(1, 1, &fp(2), &e, sid(3), &raw));
        for other in [
            binding_v2(2, 1, &fp(2), &e, sid(3), &raw),
            binding_v2(1, 2, &fp(2), &e, sid(3), &raw),
            binding_v2(1, 1, &fp(9), &e, sid(3), &raw),
            binding_v2(1, 1, &fp(2), &Exporter::for_tests([9; 32]), sid(3), &raw),
            binding_v2(1, 1, &fp(2), &e, sid(4), &raw),
            binding_v2(1, 1, &fp(2), &e, sid(3), &[0; 32]),
        ] {
            assert_ne!(base, other);
        }
    }

    /// v1 hashed a connection-id string; v2's hash input begins with the 34-byte label.
    #[test]
    fn v2_binding_is_disjoint_from_a_v1_style_challenge() {
        let v1: [u8; 32] = Sha256::digest(b"0123456789abcdef0123456789abcdef").into();
        let (k, _) = keypair(1);
        let b = binding_v2(
            1,
            1,
            &fp(2),
            &Exporter::for_tests([1; 32]),
            sid(3),
            k.verifying_key().as_bytes(),
        );
        assert_ne!(&v1, b.as_challenge());
        assert_eq!(BINDING_LABEL_V2.len(), 34);
    }

    #[test]
    fn admit_accepts_a_proof_for_this_connection_only() {
        let (k, a) = keypair(1);
        let s = sid(5);
        let proof = make_proof(&k, &a, s, 7, 9);
        assert_eq!(admit_v2(proof.as_slice(), s, &server_binding(7, 9)), Ok(a));
        // wrong exporter (a different connection)
        assert_eq!(
            admit_v2(proof.as_slice(), s, &server_binding(7, 10)),
            Err(RefusalReason::InvalidProof)
        );
        // wrong verifier (forwarded to a publisher with another certificate)
        assert_eq!(
            admit_v2(proof.as_slice(), s, &server_binding(8, 9)),
            Err(RefusalReason::WrongVerifier)
        );
        // wrong session
        assert_eq!(
            admit_v2(proof.as_slice(), sid(6), &server_binding(7, 9)),
            Err(RefusalReason::InvalidProof)
        );
    }

    #[test]
    fn admit_refuses_v1_unknown_versions_roles_and_oversize() {
        let (k, a) = keypair(1);
        let s = sid(5);
        let good = make_proof(&k, &a, s, 7, 9).into_bytes().to_vec();
        let srv = server_binding(7, 9);

        // A v1 proof object: version 1, kind 2, 119 bytes.
        let mut v1 = vec![1u8, 2];
        v1.extend_from_slice(a.as_bytes());
        v1.extend_from_slice(&[0u8; 64]);
        assert_eq!(v1.len(), 119);
        assert_eq!(admit_v2(&v1, s, &srv), Err(RefusalReason::V1Unsupported));
        // A v1 keyframe request is not a proof (but is not "a v1 proof" either).
        assert_eq!(
            admit_v2(&crate::recovery::encode_request(1), s, &srv),
            Err(RefusalReason::InvalidProof)
        );
        let mut v9 = good.clone();
        v9[0] = 9;
        assert_eq!(
            admit_v2(&v9, s, &srv),
            Err(RefusalReason::VersionUnsupported)
        );
        for (idx, val) in [(2usize, 2u8), (2, 3), (3, 2)] {
            let mut x = good.clone();
            x[idx] = val;
            assert_eq!(
                admit_v2(&x, s, &srv),
                Err(RefusalReason::VersionUnsupported)
            );
        }
        let mut big = good;
        big.push(0);
        assert_eq!(admit_v2(&big, s, &srv), Err(RefusalReason::InvalidProof));
    }

    #[test]
    fn small_order_agent_keys_are_refused_even_with_a_signature_that_verifies() {
        // The identity point as an Ed25519 key: with R = identity and S = 0 the (non-strict)
        // verification passes for ANY message, so only the weak-key check stops it.
        let mut raw = vec![0x84, 0x20, 0x24, 1];
        raw.extend_from_slice(&[0u8; 31]);
        raw.extend_from_slice(&[0; 4]);
        let agent = format!("u{}", URL_SAFE_NO_PAD.encode(raw));
        let mut sig = [0u8; 64];
        sig[0] = 1;
        let proof = encode_proof_v2(&agent, &fp(7), &ProofSignature::new(sig)).unwrap();
        assert!(agent_verifying_key(&agent).unwrap().is_weak());
        assert!(
            verify_proof(sid(5), &[0u8; 32], &agent, &sig).is_ok(),
            "premise"
        );
        assert_eq!(
            admit_v2(proof.as_slice(), sid(5), &server_binding(7, 9)),
            Err(RefusalReason::InvalidProof)
        );
    }

    #[test]
    fn refusal_tokens_are_fixed_and_unknown_text_is_not_echoed() {
        for r in [
            RefusalReason::NotAllowed,
            RefusalReason::InvalidProof,
            RefusalReason::WrongVerifier,
            RefusalReason::V1Unsupported,
            RefusalReason::VersionUnsupported,
            RefusalReason::Revoked,
        ] {
            let t = r.token().unwrap();
            assert!(t.starts_with("hm-admission/"));
            assert_eq!(RefusalReason::from_close_reason(t), r);
        }
        assert_eq!(
            RefusalReason::from_close_reason("admission refused"),
            RefusalReason::Unspecified
        );
        assert_eq!(
            RefusalReason::from_close_reason("hm-admission/<peer text>"),
            RefusalReason::Unspecified
        );
        assert_eq!(Refusal::Deadline.close_code(), 0x4146);
        assert_eq!(Refusal::Overload.close_code(), 0x4146);
        assert_eq!(Refusal::PolicyChanged.close_code(), 0x4147);
        assert_eq!(Refusal::Expired.close_code(), 0x4145);
        assert_eq!(Refusal::Expired.close_reason(), "hm-admission/expired");
        assert_eq!(
            Refusal::Admission(RefusalReason::Revoked).close_code(),
            0x4144
        );
        assert!(AdmissionRefused {
            reason: RefusalReason::Unspecified
        }
        .to_string()
        .contains("older version"));
    }

    #[test]
    fn debug_output_is_redacted() {
        let (k, a) = keypair(1);
        let p = make_proof(&k, &a, sid(1), 7, 9);
        let b = binding_v2(
            1,
            1,
            &fp(2),
            &Exporter::for_tests([0xAB; 32]),
            sid(3),
            k.verifying_key().as_bytes(),
        );
        for s in [
            format!("{p:?}"),
            format!("{b:?}"),
            format!("{:?}", ProofSignature::new([0xCD; 64])),
            format!("{:?}", decode_proof_v2(p.as_slice()).unwrap()),
            format!("{:?}", Exporter::for_tests([0xAB; 32])),
        ] {
            assert!(
                !s.to_lowercase().contains("abab") && !s.to_lowercase().contains("cdcd"),
                "{s}"
            );
        }
        assert_eq!(format!("{p:?}"), "<redacted>");
    }

    // ---- signer budget (paused-time UNIT tests of the sliding windows) ----

    fn key(pin: u8, session: u8) -> SlotKey {
        ([pin; 32], [session; 16])
    }

    fn fresh() -> Slots {
        Slots::new(PRODUCTION_LIMITS)
    }

    fn secs(n: u64) -> std::time::Duration {
        std::time::Duration::from_secs(n)
    }

    #[tokio::test(start_paused = true)]
    async fn eight_signatures_per_minute_then_a_typed_wait_then_it_frees_up() {
        let mut s = fresh();
        let t0 = tokio::time::Instant::now();
        for _ in 0..8 {
            take_budget(&mut s, key(1, 1), SigningRoute::Primary, t0).unwrap();
        }
        let wait = take_budget(&mut s, key(1, 1), SigningRoute::Primary, t0).unwrap_err();
        assert!(wait > secs(59) && wait <= secs(61), "{wait:?}");
        // Another session (and pin) has its own budget.
        take_budget(&mut s, key(2, 2), SigningRoute::Primary, t0).unwrap();
        tokio::time::advance(secs(59)).await;
        assert!(take_budget(
            &mut s,
            key(1, 1),
            SigningRoute::Primary,
            tokio::time::Instant::now()
        )
        .is_err());
        tokio::time::advance(secs(2)).await;
        take_budget(
            &mut s,
            key(1, 1),
            SigningRoute::Primary,
            tokio::time::Instant::now(),
        )
        .unwrap();
    }

    /// H1: a hostile publisher that rotates its certificate (a NEW pin per connection) for the
    /// SAME session cannot get a fresh budget: the per-session window caps it.
    #[tokio::test(start_paused = true)]
    async fn rotating_the_pin_does_not_buy_a_fresh_budget_and_relay_and_direct_share_it() {
        let mut s = fresh();
        let t0 = tokio::time::Instant::now();
        let mut granted = 0;
        for i in 0..40u8 {
            if take_budget(&mut s, key(i, 7), SigningRoute::Primary, t0).is_ok() {
                granted += 1;
            }
        }
        assert_eq!(granted, SIGNER_SESSION_SHORT_CAP);
        // A relay pin and a direct pin of one session share the session budget.
        let mut s = fresh();
        for _ in 0..4 {
            take_budget(&mut s, key(1, 9), SigningRoute::Primary, t0).unwrap(); // direct
            take_budget(&mut s, key(2, 9), SigningRoute::Primary, t0).unwrap(); // relay
        }
        assert!(take_budget(&mut s, key(1, 9), SigningRoute::Primary, t0).is_err());
        assert!(take_budget(&mut s, key(2, 9), SigningRoute::Primary, t0).is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn the_process_wide_ceiling_bounds_many_sessions() {
        let mut s = fresh();
        let t0 = tokio::time::Instant::now();
        let granted = (0..200u8)
            .filter(|i| take_budget(&mut s, key(*i, *i), SigningRoute::Primary, t0).is_ok())
            .count();
        assert_eq!(granted, SIGNER_GLOBAL_SHORT_CAP);
    }

    #[tokio::test(start_paused = true)]
    async fn the_long_window_caps_sustained_signing() {
        let mut s = fresh();
        let t0 = tokio::time::Instant::now();
        let mut granted = 0;
        for minute in 0..59u64 {
            for _ in 0..8 {
                if take_budget(
                    &mut s,
                    key(1, 1),
                    SigningRoute::Primary,
                    t0 + secs(minute * 61),
                )
                .is_ok()
                {
                    granted += 1;
                }
            }
        }
        assert_eq!(granted, SIGNER_PIN_LONG_CAP, "the hourly pin cap holds");
        let wait =
            take_budget(&mut s, key(1, 1), SigningRoute::Primary, t0 + secs(59 * 61)).unwrap_err();
        assert!(wait > std::time::Duration::ZERO);
    }

    /// M1: the supported maximum (4 audio+video watches = 8 connections on 2 pins, one session)
    /// at the 15-minute default with 3 network blips per hour never hits the budget over 4 hours.
    #[tokio::test(start_paused = true)]
    async fn four_av_watches_with_three_blips_per_hour_never_exhaust_the_budget() {
        let mut s = fresh();
        let t0 = tokio::time::Instant::now();
        let mut events: Vec<(u64, u8)> = Vec::new(); // (second, pin)
        for conn in 0..8u64 {
            let pin = (conn % 2) as u8;
            // Connections start 10 s apart; a renewal every 630 s (70% of 900 s) signs once (the
            // long A/V renewal test measures exactly one signature per connection per cycle).
            let mut t = conn * 10;
            while t < 4 * 3600 {
                events.push((t, pin)); // one signature per connection per renewal cycle
                t += 630;
            }
        }
        // 3 blips per hour: every connection reconnects within the same few seconds (1 sign each).
        // A blip is placed where no renewal cycle falls within 70 s (a coincidence would merely
        // WAIT up to a minute, which is the designed behaviour, not what this test measures).
        let renewal_times: Vec<u64> = events.iter().map(|(t, _)| *t).collect();
        for h in 0..4u64 {
            for b in 0..3u64 {
                let mut t = h * 3600 + 500 + b * 1100;
                while renewal_times.iter().any(|r| r.abs_diff(t) < 70 + 8) {
                    t += 10;
                }
                for conn in 0..8u64 {
                    events.push((t + conn, (conn % 2) as u8));
                }
            }
        }
        events.sort();
        for (t, pin) in events {
            let now = t0 + secs(t);
            tokio::time::advance(now.saturating_duration_since(tokio::time::Instant::now())).await;
            take_budget(&mut s, key(pin, 1), SigningRoute::Primary, now)
                .unwrap_or_else(|w| panic!("legitimate use throttled at t={t}s (wait {w:?})"));
        }
    }

    /// M3: the production minimum age (300 s) with the jitter extremes (renewal cycle 0.65 and
    /// 0.75 x age = 195 s and 225 s): 8 connections on 2 pins and 3 blips per hour, over 4 hours,
    /// never hit the budget.
    #[tokio::test(start_paused = true)]
    async fn four_av_watches_at_the_five_minute_minimum_age_fit_at_both_jitter_extremes() {
        for cycle in [195u64, 225] {
            let mut s = fresh();
            let t0 = tokio::time::Instant::now();
            let mut events: Vec<(u64, u8)> = Vec::new();
            for conn in 0..8u64 {
                let mut t = conn * 8; // the 8 connections renew within 56 s of each other
                while t < 4 * 3600 {
                    events.push((t, (conn % 2) as u8));
                    t += cycle;
                }
            }
            let renewals: Vec<u64> = events.iter().map(|(t, _)| *t).collect();
            for h in 0..4u64 {
                for b in 0..3u64 {
                    let mut t = h * 3600 + 500 + b * 1100;
                    // A blip (8 signatures within 7 s) must not share a 60 s window with a renewal
                    // (the per-minute cap is 8): a coincidence would only WAIT, which is designed.
                    while renewals.iter().any(|r| *r + 60 > t && *r < t + 7 + 60) {
                        t += 10;
                    }
                    for conn in 0..8u64 {
                        events.push((t + conn, (conn % 2) as u8));
                    }
                }
            }
            events.sort();
            let mut per_hour = [0usize; 5];
            for (t, pin) in events {
                per_hour[(t / 3600) as usize] += 1;
                let now = t0 + secs(t);
                tokio::time::advance(now.saturating_duration_since(tokio::time::Instant::now()))
                    .await;
                take_budget(&mut s, key(pin, 1), SigningRoute::Primary, now)
                    .unwrap_or_else(|w| panic!("cycle {cycle}: throttled at t={t}s (wait {w:?})"));
            }
            // The worst hour stays well inside the caps (session 240, pin 120).
            assert!(
                per_hour
                    .iter()
                    .all(|n| *n <= SIGNER_SESSION_LONG_CAP * 3 / 4),
                "{per_hour:?}"
            );
        }
    }

    /// L3: the process-wide hourly cap (960) with injected history: 960 grants half an hour ago
    /// fill it; one fewer leaves room. (The per-minute global window is empty.)
    #[tokio::test(start_paused = true)]
    async fn the_global_hourly_cap_holds_with_injected_history() {
        let t0 = tokio::time::Instant::now();
        tokio::time::advance(secs(1800)).await;
        let now = tokio::time::Instant::now();
        let mut s = fresh();
        for _ in 0..SIGNER_GLOBAL_LONG_CAP - 1 {
            s.global.push_back((t0, [7; 16]));
        }
        take_budget(&mut s, key(1, 1), SigningRoute::Primary, now)
            .expect("one below the cap still fits");
        let wait = take_budget(&mut s, key(2, 2), SigningRoute::Primary, now).unwrap_err();
        assert!(wait > secs(1790) && wait <= secs(1801), "{wait:?}");
    }

    // --- fairness (M1, M2). `now` is a parameter, so these are deterministic and do not sleep. ---

    fn take(
        s: &mut Slots,
        pin: u8,
        session: u8,
        now: tokio::time::Instant,
    ) -> Result<(), std::time::Duration> {
        take_budget(s, key(pin, session), SigningRoute::Primary, now)
    }

    /// Hostile sessions sign as fast as they are let, session `10 + i` from second `starts[i]` on,
    /// while session 1 asks for one signature every `victim_every_secs`. Returns how often session 1
    /// was refused.
    fn contend(starts: &[u64], victim_every_secs: u64) -> usize {
        let mut s = fresh();
        let t0 = tokio::time::Instant::now();
        let mut refused = 0;
        // Three hours: the later ones start with the hostile sessions holding all they can get.
        for sec in (0..3 * 3600u64).step_by(2) {
            let now = t0 + std::time::Duration::from_secs(sec);
            for (h, _) in (10u8..).zip(starts).filter(|(_, start)| sec >= **start) {
                // Two pins, so the hourly pin cap does not hold a session below its session cap.
                for pin in 0..2 {
                    let _ = take(&mut s, pin, h, now);
                }
            }
            if sec % victim_every_secs == 0 {
                refused += usize::from(take(&mut s, 0, 1, now).is_err());
            }
            assert!(s.global.len() <= SIGNER_GLOBAL_LONG_CAP);
        }
        refused
    }

    /// M1: hostile private sessions flooding the process-wide window cannot take the guarantee of a
    /// legitimate one, however their starts are staggered. 60 s apart is 60 signatures an hour, the
    /// whole guarantee.
    #[tokio::test]
    async fn hostile_sessions_cannot_starve_a_legitimate_one_of_the_process_wide_window() {
        for starts in [
            &[0][..],
            &[0; 4],
            &[0; 7],
            &[0, 0, 1800, 1800, 1800, 1800],
            &[0, 0, 0, 1440, 1440, 1440, 1440],
            &[0, 600, 1200, 1800, 2400, 3000, 3600],
        ] {
            let refused = contend(starts, 60);
            assert_eq!(refused, 0, "hostile starts {starts:?} starved the victim");
        }
    }

    /// Where the protection ends: it covers eight sessions, so a ninth can be starved by eight
    /// hostile ones. This records the limit the owner is asked to accept; it is not a goal.
    #[tokio::test]
    async fn more_than_eight_active_sessions_are_beyond_the_guarantee() {
        let refused = contend(&[0; 8], 60);
        assert!(
            refused > 0,
            "eight hostile sessions no longer starve a ninth"
        );
    }

    /// M1, joining late: a session that has never signed gets its guarantee although seven others
    /// have taken everything they are allowed to.
    #[tokio::test]
    async fn a_new_session_can_join_while_others_flood() {
        let mut s = fresh();
        let t0 = tokio::time::Instant::now();
        let mut now = t0;
        for sec in 0..3600u64 {
            now = t0 + std::time::Duration::from_secs(sec);
            for h in 10..17 {
                let _ = take(&mut s, 0, h, now);
                let _ = take(&mut s, 1, h, now);
            }
        }
        for _ in 0..SIGNER_GUARANTEED_SHORT {
            take(&mut s, 0, 1, now).expect("the newcomer's guarantee is free");
        }
    }

    /// The documented load is not reduced: a busy session (one signature every 21 s, about 172 per
    /// hour) is never refused because seven quieter sessions exist, four busy ones fit together, and
    /// eight sessions may reconnect all their connections in the same minute.
    #[tokio::test]
    async fn the_guarantees_do_not_reduce_the_documented_load() {
        for (busy, quiet) in [(1u8, 7u8), (4, 0)] {
            let mut s = fresh();
            let t0 = tokio::time::Instant::now();
            for sec in 0..3 * 3600u64 {
                let now = t0 + std::time::Duration::from_secs(sec);
                for b in 0..busy {
                    if sec % 21 == u64::from(b) {
                        take(&mut s, (sec / 21 % 2) as u8, b, now)
                            .unwrap_or_else(|w| panic!("busy {b} of {busy} at {sec}: {w:?}"));
                    }
                }
                for q in 0..quiet {
                    if sec % 600 == u64::from(q) {
                        take(&mut s, 0, 100 + q, now).expect("a quiet session");
                    }
                }
            }
        }
        let mut s = fresh();
        let t0 = tokio::time::Instant::now();
        for session in 0..SIGNER_FAIR_SESSIONS as u8 {
            for _ in 0..SIGNER_SESSION_SHORT_CAP {
                take(&mut s, 0, session, t0).expect("a whole blip");
            }
        }
    }

    /// The reported wait is exact: refused one millisecond earlier, granted at the end of it.
    #[tokio::test]
    async fn a_fair_share_refusal_names_the_moment_it_ends() {
        let mut s = fresh();
        let t0 = tokio::time::Instant::now();
        let ms = std::time::Duration::from_millis;
        let (now, wait) = 'refused: {
            for step in 0..3600u64 {
                let now = t0 + ms(step * 1000);
                for h in 10..15 {
                    for pin in 0..2 {
                        let _ = take(&mut s, pin, h, now);
                    }
                }
                // Only the process-wide rule is refusing session 10 here.
                if wait_for(
                    s.session.get_mut(&[10; 16]).unwrap(),
                    PRODUCTION_LIMITS.session,
                    now,
                )
                .is_none()
                {
                    if let Some(w) = global_budget_wait(&mut s, [10; 16], now) {
                        break 'refused (now, w);
                    }
                }
            }
            panic!("the flood never reached the fair-share rule");
        };
        assert!(global_budget_wait(&mut s, [10; 16], now + wait - ms(2)).is_some());
        assert!(global_budget_wait(&mut s, [10; 16], now + wait).is_none());
    }

    /// M2: a hostile relay standing in for a failed direct path cannot use up the session window.
    #[tokio::test]
    async fn a_hostile_fallback_relay_always_leaves_room_for_the_direct_path() {
        let mut s = fresh();
        let t0 = tokio::time::Instant::now();
        for sec in 0..2 * 3600u64 {
            let now = t0 + std::time::Duration::from_secs(sec);
            // Two advertised relay pins, so the per-pin hourly cap alone would not hold it.
            for pin in [8, 9] {
                let _ = take_budget(&mut s, key(pin, 1), SigningRoute::Fallback, now);
            }
            if sec % 60 == 0 {
                take(&mut s, 0, 1, now)
                    .unwrap_or_else(|w| panic!("direct refused at {sec}: {w:?}"));
            }
        }
        // A relay that is the ONLY path is not a fallback and keeps the whole session window.
        let mut s = fresh();
        for _ in 0..SIGNER_SESSION_SHORT_CAP {
            take(&mut s, 9, 2, t0).unwrap();
        }
    }

    #[test]
    fn an_exhausted_budget_is_a_typed_retryable_error_that_wraps_a_transport_loss() {
        let e = anyhow::Error::new(SignerBudgetExhausted::new(std::time::Duration::from_secs(
            7,
        )));
        assert_eq!(
            signer_budget_wait(&e),
            Some(std::time::Duration::from_secs(7))
        );
        assert!(
            crate::subscribe::is_transport_lost(&e),
            "the reconnect layer retries it"
        );
        assert!(!is_admission_refused(&e));
        assert!(
            admission_setup_error(&e).is_none(),
            "not a terminal setup error"
        );
    }
}
