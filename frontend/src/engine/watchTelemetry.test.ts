import assert from 'node:assert/strict';
import { test } from 'node:test';
import { WatchTelemetryCollector } from './watchTelemetry';

test('WatchTelemetryCollector separates received, decoder inputs, decoded, rendered, and dimensions', () => {
  let now = 1000;
  const collector = new WatchTelemetryCollector({ now: () => now, isRefreshRecovery: true });

  // Delta before first keyframe is received and discarded waiting for keyframe.
  now = 1040;
  collector.onChunkReceived(0);
  collector.onDiscardedWaitingForKeyframe();

  // Keyframe arrives, decodes, and renders.
  now = 1100;
  collector.onChunkReceived(66);
  collector.onDecoderInput(true);
  now = 1115;
  collector.onFrameDecoded(66_000, 1280, 720);
  now = 1125;
  collector.onFrameRendered(66_000, 1280, 720);

  // Second frame arrives, decodes, and is dropped before render (backlog replaced).
  now = 1200;
  collector.onChunkReceived(132);
  collector.onDecoderInput(false);
  now = 1210;
  collector.onFrameDecoded(132_000, 1280, 720);
  collector.onFrameDroppedBeforeRender();

  // Third frame decodes and renders.
  now = 1300;
  collector.onChunkReceived(198);
  collector.onDecoderInput(false);
  now = 1315;
  collector.onFrameDecoded(198_000, 1280, 720);
  now = 1325;
  collector.onFrameRendered(198_000, 1280, 720);

  const report = collector.buildReport(3);
  assert.equal(report.seq, 1);
  assert.equal(report.ws_generation, 3);
  assert.equal(report.chunks_received, 4);
  assert.equal(report.discarded_waiting_for_keyframe, 1);
  assert.equal(report.decoder_inputs, 3);
  assert.equal(report.frames_decoded, 3);
  assert.equal(report.frames_rendered, 2);
  assert.equal(report.dropped_before_render, 1);
  assert.equal(report.render_backlog, 0);
  assert.equal(report.width, 1280);
  assert.equal(report.height, 720);
  assert.equal(report.waiting_for_keyframe, false);
  assert.equal(report.first_decoded_ms, 115);
  assert.equal(report.first_rendered_ms, 125);
  assert.equal(report.refresh_recovery_ms, 125);
  assert.ok(report.decode_fps !== null && Math.abs(report.decode_fps - 10) < 0.01);
  assert.ok(report.render_fps !== null && Math.abs(report.render_fps - 5) < 0.01);

  const second = collector.buildReport(3);
  assert.equal(second.seq, 2, 'sequence numbers strictly increase');
});
