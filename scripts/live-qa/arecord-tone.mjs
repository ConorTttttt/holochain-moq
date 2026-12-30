#!/usr/bin/env node
// Stands in for `arecord` in the live QA: a constant tone at the pace of a real microphone.
// The rate and the channel count come from the arguments, as for the real program.
const option = name => Number(process.argv[process.argv.indexOf(name) + 1]);
const rate = option('-r');
const channels = option('-c');
const HZ = 440;
const LEVEL = 0.25;
const start = performance.now();
let sent = 0;
process.stdout.on('error', () => process.exit());
setInterval(() => {
  const due = Math.floor((performance.now() - start) * rate / 1000);
  const data = Buffer.alloc((due - sent) * channels * 2);
  for (let i = 0; sent < due; sent++) {
    const value = Math.round(LEVEL * 32767 * Math.sin(2 * Math.PI * HZ * sent / rate));
    for (let c = 0; c < channels; c++, i += 2) data.writeInt16LE(value, i);
  }
  process.stdout.write(data);
}, 10);
