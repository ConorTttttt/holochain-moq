import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
  audioTimestampUsFor,
  bytesToHex,
  computeAlignedVideoOffsetUs,
  encodeAudioConfig,
  encodeAudioPacket,
  hexToBytes,
  isValidOpusSamplesPerChannel,
  parseAudioMessage,
} from './wire';

describe('AUDIO-CONTRACT.md deterministic shared Rust/TS binary test vectors', () => {
  it('Vector 1: valid 0x02 AudioConfig (aligned, 48 kHz stereo, 20 ms)', () => {
    const hex =
      '02010000000100000000000000020000bb800200004e20000000000001770000000000000005dc';
    const bytes = hexToBytes(hex);
    assert.equal(bytes.byteLength, 39);

    const parsed = parseAudioMessage(bytes);
    assert.equal(parsed.ok, true);
    if (!parsed.ok || parsed.message.type !== 'config') throw new Error('expected config');

    assert.equal(parsed.message.epoch, 1);
    assert.equal(parsed.message.audioGeneration, 2n);
    assert.equal(parsed.message.sampleRate, 48000);
    assert.equal(parsed.message.channels, 2);
    assert.equal(parsed.message.frameDurationUs, 20000);
    assert.equal(parsed.message.hasAvAlignment, true);
    assert.equal(parsed.message.alignAudioStartSample, 96000n);
    assert.equal(parsed.message.alignVideoTimestampMs, 1500n);

    // Derived MediaTimeline::aligned video_offset_us = +500_000 us (+500 ms)
    const videoOffsetUs = computeAlignedVideoOffsetUs(
      parsed.message.alignAudioStartSample,
      parsed.message.sampleRate,
      parsed.message.alignVideoTimestampMs
    );
    assert.equal(videoOffsetUs, 500_000n);

    // Exact byte-for-byte round-trip
    const reencoded = encodeAudioConfig(parsed.message);
    assert.equal(bytesToHex(reencoded), hex);
  });

  it('Vector 2: valid 0x02 AudioConfig (unaligned, 48 kHz mono, 10 ms)', () => {
    const hex =
      '02000000000000000000000000010000bb80010000271000000000000000000000000000000000';
    const bytes = hexToBytes(hex);
    assert.equal(bytes.byteLength, 39);

    const parsed = parseAudioMessage(bytes);
    assert.equal(parsed.ok, true);
    if (!parsed.ok || parsed.message.type !== 'config') throw new Error('expected config');

    assert.equal(parsed.message.epoch, 0);
    assert.equal(parsed.message.audioGeneration, 1n);
    assert.equal(parsed.message.sampleRate, 48000);
    assert.equal(parsed.message.channels, 1);
    assert.equal(parsed.message.frameDurationUs, 10000);
    assert.equal(parsed.message.hasAvAlignment, false);
    assert.equal(parsed.message.alignAudioStartSample, 0n);
    assert.equal(parsed.message.alignVideoTimestampMs, 0n);

    assert.equal(bytesToHex(encodeAudioConfig(parsed.message)), hex);
  });

  it('Vector 3: valid 0x01 AudioPacket (matches crates/audio-transport golden test)', () => {
    const hex =
      '01000000000100000000000000290100000000000099c000000000000c8320000003c0fc010203';
    const bytes = hexToBytes(hex);
    assert.equal(bytes.byteLength, 39);

    const parsed = parseAudioMessage(bytes, 48000);
    assert.equal(parsed.ok, true);
    if (!parsed.ok || parsed.message.type !== 'packet') throw new Error('expected packet');

    assert.equal(parsed.message.epoch, 1);
    assert.equal(parsed.message.sequence, 41n);
    assert.equal(parsed.message.nativeVersion, 1);
    assert.equal(parsed.message.startSample, 39360n);
    assert.equal(parsed.message.timestampUs, 820000n);
    assert.equal(parsed.message.samplesPerChannel, 960);
    assert.deepEqual(Array.from(parsed.message.opusPacket), [0xfc, 0x01, 0x02, 0x03]);
    assert.equal(audioTimestampUsFor(39360n, 48000), 820000n);

    assert.equal(bytesToHex(encodeAudioPacket(parsed.message)), hex);
  });

  it('Vector 4: invalid 0x01 AudioPacket (timestamp_mismatch)', () => {
    const hex =
      '01000000000100000000000000290100000000000099c000000000000c8321000003c0fc010203';
    const parsed = parseAudioMessage(hexToBytes(hex), 48000);
    assert.equal(parsed.ok, false);
    if (parsed.ok) throw new Error('expected failure');
    assert.equal(parsed.reason, 'timestamp_mismatch');
  });

  it('Vector 5: invalid 0x01 AudioPacket (empty_opus_payload at 35 bytes)', () => {
    const hex = '01000000000100000000000000290100000000000099c000000000000c8320000003c0';
    const parsed = parseAudioMessage(hexToBytes(hex), 48000);
    assert.equal(parsed.ok, false);
    if (parsed.ok) throw new Error('expected failure');
    assert.equal(parsed.reason, 'empty_opus_payload');
  });

  it('Vector 6: invalid 0x01 AudioPacket (unsupported_native_version 0x02)', () => {
    const hex =
      '01000000000100000000000000290200000000000099c000000000000c8320000003c0fc010203';
    const parsed = parseAudioMessage(hexToBytes(hex), 48000);
    assert.equal(parsed.ok, false);
    if (parsed.ok) throw new Error('expected failure');
    assert.equal(parsed.reason, 'unsupported_native_version');
  });

  it('Vector 7: invalid 0x02 AudioConfig (invalid_sample_rate 44100)', () => {
    const hex =
      '02000000000000000000000000010000ac440200004e2000000000000000000000000000000000';
    const parsed = parseAudioMessage(hexToBytes(hex));
    assert.equal(parsed.ok, false);
    if (parsed.ok) throw new Error('expected failure');
    assert.equal(parsed.reason, 'invalid_sample_rate');
  });

  it('Vector 8: invalid 0x02 AudioConfig (unexpected_alignment_fields when flag clear)', () => {
    const hex =
      '02000000000000000000000000010000bb800200004e2000000000000177000000000000000000';
    const parsed = parseAudioMessage(hexToBytes(hex));
    assert.equal(parsed.ok, false);
    if (parsed.ok) throw new Error('expected failure');
    assert.equal(parsed.reason, 'unexpected_alignment_fields');
  });
});

describe('Opus sample clock and validation helpers', () => {
  it('computes exact non-accumulating BigInt floor(start_sample * 1e6 / sample_rate)', () => {
    assert.equal(audioTimestampUsFor(0n, 48000), 0n);
    assert.equal(audioTimestampUsFor(48000n, 48000), 1_000_000n);
    assert.equal(audioTimestampUsFor(7n, 16000), 437n); // floor(437.5)
    assert.equal(audioTimestampUsFor(1_000_000_000_000n, 48000), 20_833_333_333_333n);
  });

  it('validates RFC 6716 Opus frame sizes per sample rate', () => {
    for (const spc of [120, 240, 480, 960, 1920, 2880]) {
      assert.equal(isValidOpusSamplesPerChannel(spc, 48000), true);
    }
    assert.equal(isValidOpusSamplesPerChannel(1024, 48000), false);
    assert.equal(isValidOpusSamplesPerChannel(960, 44100), false);
  });

  it('rejects oversized Opus packet > 1276 bytes and non-zero reserved flags', () => {
    const huge = encodeAudioPacket({
      epoch: 0,
      sequence: 1n,
      startSample: 0n,
      timestampUs: 0n,
      samplesPerChannel: 960,
      opusPacket: new Uint8Array(1277),
    });
    const r1 = parseAudioMessage(huge, 48000);
    assert.equal(r1.ok, false);
    if (!r1.ok) assert.equal(r1.reason, 'opus_packet_too_large');

    const badFlags = encodeAudioConfig({
      epoch: 0,
      audioGeneration: 1n,
      sampleRate: 48000,
      channels: 2,
      frameDurationUs: 20000,
      hasAvAlignment: false,
      alignAudioStartSample: 0n,
      alignVideoTimestampMs: 0n,
    });
    badFlags[1] = 0x02; // reserved bit set
    const r2 = parseAudioMessage(badFlags);
    assert.equal(r2.ok, false);
    if (!r2.ok) assert.equal(r2.reason, 'invalid_flags');
  });
});
