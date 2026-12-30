/**
 * Runs in the page before its own scripts. Everything a page sends to an audio output also goes to
 * a recorder, `window.qaSound`; the sound itself is not changed.
 */
export function recordSound() {
  const worklet = URL.createObjectURL(new Blob([`
    registerProcessor('qa-tap', class extends AudioWorkletProcessor {
      constructor() { super(); this.block = new Float32Array(2048); this.filled = 0; }
      process([input]) {
        const channel = input[0];
        if (this.filled === 0) this.frame = currentFrame;
        if (channel) this.block.set(channel, this.filled);
        this.filled += 128;
        if (this.filled === this.block.length) {
          this.port.postMessage({ frame: this.frame, samples: this.block });
          this.block = new Float32Array(2048);
          this.filled = 0;
        }
        return true;
      }
    });`], { type: 'text/javascript' }));
  let blocks = [];
  let clock = [];
  let context = null;
  let tapped = null;
  const connect = AudioNode.prototype.connect;
  async function tap(current) {
    await current.audioWorklet.addModule(worklet);
    const node = new AudioWorkletNode(current, 'qa-tap', { numberOfInputs: 1, numberOfOutputs: 1 });
    node.port.onmessage = ({ data }) => {
      if (current !== context) return;
      blocks.push(data);
      if (blocks.length > 1000) blocks.shift();
    };
    connect.call(node, current.destination); // Silent; a node without an output may not be run.
    return node;
  }
  AudioNode.prototype.connect = function (target, ...rest) {
    const result = connect.call(this, target, ...rest);
    if (target instanceof AudioDestinationNode) {
      const current = this.context;
      if (context !== current) {
        context = current;
        blocks = [];
        clock = [];
        tapped = tap(current);
        const timer = setInterval(() => {
          if (current !== context || current.state === 'closed') return clearInterval(timer);
          const { contextTime, performanceTime } = current.getOutputTimestamp();
          if (performanceTime > 0) clock.push(performanceTime - contextTime * 1000);
          if (clock.length > 1000) clock.shift();
        }, 50);
      }
      void tapped.then(node => connect.call(this, node));
    }
    return result;
  };
  // Why sound went missing: what the page told its player to do, and the player's own counters.
  const events = [];
  const note = (what, detail) => events.push({ at: Math.round(performance.now()), what, ...detail });
  const post = MessagePort.prototype.postMessage;
  MessagePort.prototype.postMessage = function (message, ...rest) {
    if (message?.type === 'prebuffer') note('wait before playing', { ms: message.prebufferMs });
    return post.call(this, message, ...rest);
  };
  const PageWorkletNode = window.AudioWorkletNode;
  window.AudioWorkletNode = class extends PageWorkletNode {
    constructor(...args) {
      super(...args);
      let last = '';
      this.port.addEventListener('message', ({ data }) => {
        if (data?.type !== 'anchor') return;
        const { playing, underrunCount = 0, rebufferCount = 0 } = data;
        const next = JSON.stringify({ playing, underrunCount, rebufferCount });
        if (next !== last) note('player', { ...JSON.parse(next), bufferMs: Math.round(data.bufferFillMs) });
        last = next;
      });
    }
  };
  window.qaSound = {
    events,
    /** Forget what was recorded; the recording goes on. */
    clear() { blocks = []; },
    /** The recording since then: samples without a break, and the page time at which the first was heard. */
    take() {
      if (blocks.length === 0) return null;
      const sampleRate = context.sampleRate;
      const first = blocks[0].frame;
      const samples = new Float32Array(blocks.at(-1).frame + 2048 - first);
      for (const { frame, samples: part } of blocks) samples.set(part, frame - first);
      const offset = clock.toSorted((a, b) => a - b)[clock.length >> 1];
      const codes = Uint16Array.from(samples, s => Math.round(Math.max(-1, Math.min(1, s)) * 32767));
      let text = '';
      for (let i = 0; i < codes.length; i += 8192) text += String.fromCharCode(...codes.subarray(i, i + 8192));
      return { sampleRate, startMs: first / sampleRate * 1000 + offset, text };
    },
  };
}
