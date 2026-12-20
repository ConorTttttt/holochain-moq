/**
 * Binary wire framing & clock arithmetic for `/api/watch/audio`.
 *
 * Implements `docs/sprint25/AUDIO-CONTRACT.md` Sections 4, 5, 6, and 7:
 * - `0x02` AudioConfig (fixed 39-byte big-endian)
 * - `0x01` AudioPacket (14-byte WS envelope + unchanged 21-byte native
 *   `crates/audio-transport` header + 1..=1276 byte raw Opus packet)
 * - Exact BigInt sample-position -> microsecond conversion matching
 *   `holochain_moq_audio::timestamp_us_for` and `MediaTimeline::aligned`.
 */

export const OP_AUDIO_PACKET = 0x01;
export const OP_AUDIO_CONFIG = 0x02;

export const FLAG_HAS_AV_ALIGNMENT = 0x01;

export const AUDIO_CONFIG_LEN = 39;
export const AUDIO_PACKET_ENVELOPE_LEN = 14;
export const NATIVE_AUDIO_HEADER_LEN = 21;
export const NATIVE_AUDIO_HEADER_VERSION = 1;
export const MAX_OPUS_PACKET_BYTES = 1276;
export const AUDIO_PACKET_MIN_LEN = AUDIO_PACKET_ENVELOPE_LEN + NATIVE_AUDIO_HEADER_LEN + 1; // 36
export const AUDIO_PACKET_MAX_LEN =
  AUDIO_PACKET_ENVELOPE_LEN + NATIVE_AUDIO_HEADER_LEN + MAX_OPUS_PACKET_BYTES; // 1311

export const VALID_OPUS_SAMPLE_RATES = new Set<number>([8000, 12000, 16000, 24000, 48000]);
export const VALID_OPUS_CHANNELS = new Set<number>([1, 2]);
export const VALID_OPUS_FRAME_DURATIONS_US = new Set<number>([
  2500, 5000, 10000, 20000, 40000, 60000,
]);

export type AudioWireErrorReason =
  | 'empty_message'
  | 'unknown_opcode'
  | 'invalid_config_length'
  | 'invalid_flags'
  | 'invalid_sample_rate'
  | 'invalid_channels'
  | 'invalid_frame_duration'
  | 'unexpected_alignment_fields'
  | 'empty_opus_payload'
  | 'opus_packet_too_large'
  | 'unsupported_native_version'
  | 'timestamp_mismatch'
  | 'invalid_samples_per_channel';

export interface AudioConfigMessage {
  type: 'config';
  epoch: number;
  audioGeneration: bigint;
  sampleRate: number;
  channels: number;
  frameDurationUs: number;
  hasAvAlignment: boolean;
  alignAudioStartSample: bigint;
  alignVideoTimestampMs: bigint;
}

export interface AudioPacketMessage {
  type: 'packet';
  epoch: number;
  sequence: bigint;
  nativeVersion: number;
  startSample: bigint;
  timestampUs: bigint;
  samplesPerChannel: number;
  /** View into the raw Opus packet bytes (unchanged native payload after the 21-byte header). */
  opusPacket: Uint8Array;
}

export type AudioWireMessage = AudioConfigMessage | AudioPacketMessage;

export type AudioWireParseResult =
  | { ok: true; message: AudioWireMessage }
  | { ok: false; reason: AudioWireErrorReason; detail: string };

/**
 * Exact non-accumulating integer conversion matching `holochain_moq_audio::timestamp_us_for`:
 * `floor(start_sample * 1_000_000 / sample_rate)`.
 */
export function audioTimestampUsFor(startSample: bigint, sampleRate: number): bigint {
  if (startSample < 0n) {
    throw new RangeError('startSample must be non-negative');
  }
  if (!Number.isInteger(sampleRate) || sampleRate <= 0) {
    throw new RangeError(`sampleRate must be a positive integer, got ${sampleRate}`);
  }
  return (startSample * 1_000_000n) / BigInt(sampleRate);
}

/**
 * Returns true if `samplesPerChannel` is one of the valid RFC 6716 Opus frame sizes
 * for `sampleRate`: {2.5, 5, 10, 20, 40, 60} ms = {r/400, r/200, r/100, r/50, r/25, r*3/50}.
 */
export function isValidOpusSamplesPerChannel(
  samplesPerChannel: number,
  sampleRate: number
): boolean {
  if (!VALID_OPUS_SAMPLE_RATES.has(sampleRate)) return false;
  return (
    samplesPerChannel === sampleRate / 400 ||
    samplesPerChannel === sampleRate / 200 ||
    samplesPerChannel === sampleRate / 100 ||
    samplesPerChannel === sampleRate / 50 ||
    samplesPerChannel === sampleRate / 25 ||
    samplesPerChannel === (sampleRate * 3) / 50
  );
}

/**
 * Computes `MediaTimeline::aligned`'s `video_offset_us` in microseconds (signed BigInt):
 * `audio_offset_us = 0`, `video_offset_us = floor(alignAudioStartSample * 1e6 / sampleRate) - alignVideoTimestampMs * 1000`.
 */
export function computeAlignedVideoOffsetUs(
  alignAudioStartSample: bigint,
  sampleRate: number,
  alignVideoTimestampMs: bigint
): bigint {
  const audioUs = audioTimestampUsFor(alignAudioStartSample, sampleRate);
  const videoUs = alignVideoTimestampMs * 1000n;
  return audioUs - videoUs;
}

function toUint8Array(input: ArrayBuffer | Uint8Array): Uint8Array {
  return input instanceof Uint8Array ? input : new Uint8Array(input);
}

/**
 * Parses and strictly validates one binary WebSocket message from `/api/watch/audio`.
 *
 * When `activeSampleRate` is supplied (from the current epoch's `0x02` `AudioConfig`),
 * `0x01` packets are additionally validated for exact `timestamp_us` consistency and
 * valid `samples_per_channel` for that sample rate.
 */
export function parseAudioMessage(
  input: ArrayBuffer | Uint8Array,
  activeSampleRate: number | null = null
): AudioWireParseResult {
  const bytes = toUint8Array(input);
  if (bytes.byteLength === 0) {
    return { ok: false, reason: 'empty_message', detail: 'Empty binary WebSocket message' };
  }

  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const opcode = view.getUint8(0);

  if (opcode === OP_AUDIO_CONFIG) {
    if (bytes.byteLength !== AUDIO_CONFIG_LEN) {
      return {
        ok: false,
        reason: 'invalid_config_length',
        detail: `AudioConfig must be exactly ${AUDIO_CONFIG_LEN} bytes, got ${bytes.byteLength}`,
      };
    }
    const flags = view.getUint8(1);
    if ((flags & ~FLAG_HAS_AV_ALIGNMENT) !== 0) {
      return {
        ok: false,
        reason: 'invalid_flags',
        detail: `AudioConfig reserved flag bits must be 0, got 0x${flags.toString(16)}`,
      };
    }
    const hasAvAlignment = (flags & FLAG_HAS_AV_ALIGNMENT) !== 0;
    const epoch = view.getUint32(2, false);
    const audioGeneration = view.getBigUint64(6, false);
    const sampleRate = view.getUint32(14, false);
    const channels = view.getUint8(18);
    const frameDurationUs = view.getUint32(19, false);
    const alignAudioStartSample = view.getBigUint64(23, false);
    const alignVideoTimestampMs = view.getBigUint64(31, false);

    if (!VALID_OPUS_SAMPLE_RATES.has(sampleRate)) {
      return {
        ok: false,
        reason: 'invalid_sample_rate',
        detail: `Unsupported Opus sample rate ${sampleRate}`,
      };
    }
    if (!VALID_OPUS_CHANNELS.has(channels)) {
      return {
        ok: false,
        reason: 'invalid_channels',
        detail: `Unsupported Opus channel count ${channels}`,
      };
    }
    if (!VALID_OPUS_FRAME_DURATIONS_US.has(frameDurationUs)) {
      return {
        ok: false,
        reason: 'invalid_frame_duration',
        detail: `Unsupported Opus frame duration ${frameDurationUs} us`,
      };
    }
    if (!hasAvAlignment && (alignAudioStartSample !== 0n || alignVideoTimestampMs !== 0n)) {
      return {
        ok: false,
        reason: 'unexpected_alignment_fields',
        detail: 'Alignment fields must be 0 when has_av_alignment flag is clear',
      };
    }

    return {
      ok: true,
      message: {
        type: 'config',
        epoch,
        audioGeneration,
        sampleRate,
        channels,
        frameDurationUs,
        hasAvAlignment,
        alignAudioStartSample,
        alignVideoTimestampMs,
      },
    };
  }

  if (opcode === OP_AUDIO_PACKET) {
    if (bytes.byteLength < AUDIO_PACKET_MIN_LEN) {
      return {
        ok: false,
        reason: 'empty_opus_payload',
        detail: `AudioPacket requires at least ${AUDIO_PACKET_MIN_LEN} bytes, got ${bytes.byteLength}`,
      };
    }
    if (bytes.byteLength > AUDIO_PACKET_MAX_LEN) {
      return {
        ok: false,
        reason: 'opus_packet_too_large',
        detail: `AudioPacket exceeds max ${AUDIO_PACKET_MAX_LEN} bytes, got ${bytes.byteLength}`,
      };
    }
    const flags = view.getUint8(1);
    if (flags !== 0) {
      return {
        ok: false,
        reason: 'invalid_flags',
        detail: `AudioPacket reserved flags must be 0, got 0x${flags.toString(16)}`,
      };
    }
    const epoch = view.getUint32(2, false);
    const sequence = view.getBigUint64(6, false);
    const nativeVersion = view.getUint8(14);
    if (nativeVersion !== NATIVE_AUDIO_HEADER_VERSION) {
      return {
        ok: false,
        reason: 'unsupported_native_version',
        detail: `Unsupported native audio header version ${nativeVersion}`,
      };
    }
    const startSample = view.getBigUint64(15, false);
    const timestampUs = view.getBigUint64(23, false);
    const samplesPerChannel = view.getUint32(31, false);
    const opusPacket = bytes.subarray(AUDIO_PACKET_ENVELOPE_LEN + NATIVE_AUDIO_HEADER_LEN);

    if (activeSampleRate !== null) {
      if (!isValidOpusSamplesPerChannel(samplesPerChannel, activeSampleRate)) {
        return {
          ok: false,
          reason: 'invalid_samples_per_channel',
          detail: `Invalid samples_per_channel=${samplesPerChannel} for sampleRate=${activeSampleRate}`,
        };
      }
      const expectedTs = audioTimestampUsFor(startSample, activeSampleRate);
      if (timestampUs !== expectedTs) {
        return {
          ok: false,
          reason: 'timestamp_mismatch',
          detail: `timestamp_us=${timestampUs} disagrees with start_sample=${startSample} (expected ${expectedTs})`,
        };
      }
    }

    return {
      ok: true,
      message: {
        type: 'packet',
        epoch,
        sequence,
        nativeVersion,
        startSample,
        timestampUs,
        samplesPerChannel,
        opusPacket,
      },
    };
  }

  return {
    ok: false,
    reason: 'unknown_opcode',
    detail: `Unknown audio wire opcode 0x${opcode.toString(16)}`,
  };
}

/** Encodes a 39-byte big-endian `0x02` AudioConfig frame (used by tests and fixtures). */
export function encodeAudioConfig(config: Omit<AudioConfigMessage, 'type'>): Uint8Array {
  const out = new Uint8Array(AUDIO_CONFIG_LEN);
  const view = new DataView(out.buffer);
  view.setUint8(0, OP_AUDIO_CONFIG);
  view.setUint8(1, config.hasAvAlignment ? FLAG_HAS_AV_ALIGNMENT : 0);
  view.setUint32(2, config.epoch >>> 0, false);
  view.setBigUint64(6, config.audioGeneration, false);
  view.setUint32(14, config.sampleRate >>> 0, false);
  view.setUint8(18, config.channels & 0xff);
  view.setUint32(19, config.frameDurationUs >>> 0, false);
  view.setBigUint64(23, config.alignAudioStartSample, false);
  view.setBigUint64(31, config.alignVideoTimestampMs, false);
  return out;
}

/** Encodes a `0x01` AudioPacket frame (used by tests and fixtures). */
export function encodeAudioPacket(
  packet: Omit<AudioPacketMessage, 'type' | 'nativeVersion'> & { nativeVersion?: number }
): Uint8Array {
  const out = new Uint8Array(
    AUDIO_PACKET_ENVELOPE_LEN + NATIVE_AUDIO_HEADER_LEN + packet.opusPacket.byteLength
  );
  const view = new DataView(out.buffer);
  view.setUint8(0, OP_AUDIO_PACKET);
  view.setUint8(1, 0);
  view.setUint32(2, packet.epoch >>> 0, false);
  view.setBigUint64(6, packet.sequence, false);
  view.setUint8(14, (packet.nativeVersion ?? NATIVE_AUDIO_HEADER_VERSION) & 0xff);
  view.setBigUint64(15, packet.startSample, false);
  view.setBigUint64(23, packet.timestampUs, false);
  view.setUint32(31, packet.samplesPerChannel >>> 0, false);
  out.set(packet.opusPacket, AUDIO_PACKET_ENVELOPE_LEN + NATIVE_AUDIO_HEADER_LEN);
  return out;
}

/** Converts a lowercase/uppercase hex string into a Uint8Array (for binary test vectors). */
export function hexToBytes(hex: string): Uint8Array {
  const clean = hex.replace(/\s+/g, '');
  if (clean.length % 2 !== 0) {
    throw new RangeError(`Hex string length must be even, got ${clean.length}`);
  }
  const out = new Uint8Array(clean.length / 2);
  for (let i = 0; i < out.length; i++) {
    out[i] = parseInt(clean.slice(i * 2, i * 2 + 2), 16);
  }
  return out;
}

/** Converts bytes to lowercase hex string (for binary test vector assertions). */
export function bytesToHex(bytes: Uint8Array): string {
  return Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
}
