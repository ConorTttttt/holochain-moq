/**
 * Pure wire-format encoders/decoders and deterministic synthetic video frame generator
 * modeled directly on holochain-moq Phase 6A (26-byte MediaObject header),
 * Phase 6B (32x32 drifting diagonal luma gradient), Phase 6D (10-byte reverse control packet),
 * and Phase 7+ (Opus 20ms audio framing & strict control-frame size guard).
 */

export const MEDIA_OBJECT_HEADER_BYTES = 26;
export const MEDIA_WIRE_VERSION = 1;
export const FLAG_RANDOM_ACCESS = 0x01;
export const FLAG_AUDIO_TRACK = 0x02;
export const FLAG_E2E_ENCRYPTED = 0x04;

export const CONTROL_PACKET_BYTES = 10;
export const MAX_CONTROL_OBJECT_BYTES = 10;
export const CONTROL_WIRE_VERSION = 1;
export const CONTROL_KIND_KEYFRAME_REQUEST = 1;

export const OPUS_FRAME_DURATION_MS = 20;
export const OPUS_SAMPLE_RATE_HZ = 48000;
export const QUIC_PRIORITY_AUDIO = 0; // Highest priority on shared QUIC session
export const QUIC_PRIORITY_VIDEO = 128; // Lower priority; shed before audio under congestion

export interface MediaObjectHeader {
  version: number;
  randomAccess: boolean;
  isAudio?: boolean;
  e2eEncrypted?: boolean;
  group: number;
  sequence: number;
  timestampMs: number;
}

export interface KeyframeRequestPacket {
  version: number;
  kind: number;
  requestId: number;
}

export interface OpusFrameHeader {
  version: number;
  group: number;
  sequence: number;
  timestampMs: number;
  durationMs: number;
  tocByte: number; // Opus TOC byte (0xFC = 20ms FB stereo CELT/SILK hybrid)
  quicPriority: number;
  e2eEncrypted: boolean;
}

/**
 * Encodes a 26-byte big-endian MediaObject header:
 * [0]      version (u8)
 * [1]      flags (u8: bit 0 = random_access, bit 1 = audio_track, bit 2 = e2e_encrypted)
 * [2..9]   group (u64 BE)
 * [10..17] sequence (u64 BE)
 * [18..25] timestamp_ms (u64 BE)
 */
export function encodeMediaObjectHeader(header: MediaObjectHeader): Uint8Array {
  if (header.group < 0 || header.sequence < 0 || header.timestampMs < 0) {
    throw new RangeError('Header numeric fields must be non-negative');
  }
  const bytes = new Uint8Array(MEDIA_OBJECT_HEADER_BYTES);
  const view = new DataView(bytes.buffer);
  let flags = 0;
  if (header.randomAccess) flags |= FLAG_RANDOM_ACCESS;
  if (header.isAudio) flags |= FLAG_AUDIO_TRACK;
  if (header.e2eEncrypted) flags |= FLAG_E2E_ENCRYPTED;

  view.setUint8(0, header.version & 0xff);
  view.setUint8(1, flags);
  view.setBigUint64(2, BigInt(Math.floor(header.group)), false);
  view.setBigUint64(10, BigInt(Math.floor(header.sequence)), false);
  view.setBigUint64(18, BigInt(Math.floor(header.timestampMs)), false);
  return bytes;
}

/**
 * Decodes a 26-byte big-endian MediaObject header.
 */
export function decodeMediaObjectHeader(bytes: Uint8Array): MediaObjectHeader {
  if (bytes.byteLength < MEDIA_OBJECT_HEADER_BYTES) {
    throw new RangeError(
      `MediaObject header requires ${MEDIA_OBJECT_HEADER_BYTES} bytes, got ${bytes.byteLength}`
    );
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const version = view.getUint8(0);
  if (version !== MEDIA_WIRE_VERSION) {
    throw new RangeError(`Unsupported MediaObject wire version: ${version}`);
  }
  const flags = view.getUint8(1);
  const group = Number(view.getBigUint64(2, false));
  const sequence = Number(view.getBigUint64(10, false));
  const timestampMs = Number(view.getBigUint64(18, false));

  return {
    version,
    randomAccess: (flags & FLAG_RANDOM_ACCESS) !== 0,
    isAudio: (flags & FLAG_AUDIO_TRACK) !== 0,
    e2eEncrypted: (flags & FLAG_E2E_ENCRYPTED) !== 0,
    group,
    sequence,
    timestampMs,
  };
}

/**
 * Encodes an Opus audio MediaObject header (26-byte standard header + 1-byte Opus TOC preview).
 * Every 20 ms Opus packet is independently decodable (randomAccess = true) and shares the
 * monotonic timestamp clock with video/av1 for A/V sync.
 */
export function encodeOpusAudioWireHeader(frame: {
  group: number;
  sequence: number;
  timestampMs: number;
  e2eEncrypted?: boolean;
  tocByte?: number;
}): Uint8Array {
  const base = encodeMediaObjectHeader({
    version: MEDIA_WIRE_VERSION,
    randomAccess: true,
    isAudio: true,
    e2eEncrypted: frame.e2eEncrypted ?? false,
    group: frame.group,
    sequence: frame.sequence,
    timestampMs: frame.timestampMs,
  });
  const full = new Uint8Array(MEDIA_OBJECT_HEADER_BYTES + 1);
  full.set(base, 0);
  full[MEDIA_OBJECT_HEADER_BYTES] = (frame.tocByte ?? 0xfc) & 0xff;
  return full;
}

/**
 * Decodes an Opus audio MediaObject header + TOC byte.
 */
export function decodeOpusAudioWireHeader(bytes: Uint8Array): OpusFrameHeader {
  if (bytes.byteLength < MEDIA_OBJECT_HEADER_BYTES + 1) {
    throw new RangeError(
      `Opus wire header requires at least ${MEDIA_OBJECT_HEADER_BYTES + 1} bytes`
    );
  }
  const base = decodeMediaObjectHeader(bytes.subarray(0, MEDIA_OBJECT_HEADER_BYTES));
  return {
    version: base.version,
    group: base.group,
    sequence: base.sequence,
    timestampMs: base.timestampMs,
    durationMs: OPUS_FRAME_DURATION_MS,
    tocByte: bytes[MEDIA_OBJECT_HEADER_BYTES],
    quicPriority: QUIC_PRIORITY_AUDIO,
    e2eEncrypted: Boolean(base.e2eEncrypted),
  };
}

/**
 * Encodes a 10-byte reverse control track packet (`moq-control/keyframe-request`):
 * [0]    version (u8)
 * [1]    kind (u8, 1 = KeyframeRequest)
 * [2..9] request_id (u64 BE)
 */
export function encodeKeyframeRequest(packet: KeyframeRequestPacket): Uint8Array {
  if (packet.requestId < 0) {
    throw new RangeError('requestId must be non-negative');
  }
  const bytes = new Uint8Array(CONTROL_PACKET_BYTES);
  const view = new DataView(bytes.buffer);
  view.setUint8(0, packet.version & 0xff);
  view.setUint8(1, packet.kind & 0xff);
  view.setBigUint64(2, BigInt(Math.floor(packet.requestId)), false);
  return bytes;
}

/**
 * Validates incoming control object byte length BEFORE buffering (Phase 7 Hardening).
 * Rejects any frame exceeding MAX_CONTROL_OBJECT_BYTES (10 bytes).
 */
export function validateControlObjectSize(byteLength: number): {
  valid: boolean;
  reason: string;
} {
  if (byteLength > MAX_CONTROL_OBJECT_BYTES) {
    return {
      valid: false,
      reason: `Control object size ${byteLength} B exceeds strict ${MAX_CONTROL_OBJECT_BYTES}-byte limit; dropped before buffering.`,
    };
  }
  if (byteLength < CONTROL_PACKET_BYTES) {
    return {
      valid: false,
      reason: `Control object size ${byteLength} B is shorter than required ${CONTROL_PACKET_BYTES} bytes.`,
    };
  }
  return {
    valid: true,
    reason: `Control object length (${byteLength} B) matches strict 10-byte specification.`,
  };
}

/**
 * Decodes a 10-byte reverse control track packet with strict Phase 7 size enforcement.
 */
export function decodeKeyframeRequest(bytes: Uint8Array): KeyframeRequestPacket {
  const sizeCheck = validateControlObjectSize(bytes.byteLength);
  if (!sizeCheck.valid) {
    throw new RangeError(sizeCheck.reason);
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const version = view.getUint8(0);
  if (version !== CONTROL_WIRE_VERSION) {
    throw new RangeError(`Unsupported control wire version: ${version}`);
  }
  const kind = view.getUint8(1);
  const requestId = Number(view.getBigUint64(2, false));
  return { version, kind, requestId };
}

/**
 * Formats bytes as uppercase two-digit hex strings.
 */
export function bytesToHexArray(bytes: Uint8Array): string[] {
  return Array.from(bytes, (b) => b.toString(16).padStart(2, '0').toUpperCase());
}

/**
 * Deterministic 32x32 8-bit luma plane (`synthetic_luma(n)` from Phase 6B):
 * Produces a drifting diagonal luma gradient with subtle structural banding
 * so frame motion, freezes during delta discard, and keyframe recovery are immediately visible.
 */
export function generateSyntheticLuma(
  frameIndex: number,
  width = 32,
  height = 32
): Uint8Array {
  const plane = new Uint8Array(width * height);
  const drift = (frameIndex * 7) % 256;
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const diag = (x * 5 + y * 5 + drift) % 256;
      const folded = diag < 128 ? diag * 2 : (255 - diag) * 2;
      const markerX = (frameIndex * 2) % width;
      const isMarker = Math.abs(x - markerX) <= 1 && y >= 4 && y < height - 4;
      const luma = isMarker
        ? 242
        : Math.max(24, Math.min(230, Math.round(folded * 0.78 + 28)));
      plane[y * width + x] = luma;
    }
  }
  return plane;
}
