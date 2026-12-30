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
  /** A context time, and the page time at which it is heard. */
  function heardAt(current) {
    const { contextTime, performanceTime } = current.getOutputTimestamp();
    // Firefox takes the output latency off both times (AudioContext::GetOutputTimestamp in Gecko),
    // so its pair would put the sound that much too early. Its context time is what is heard now.
    const firefox = navigator.userAgent.includes('Firefox');
    return { contextTime, performanceTime: firefox && performanceTime > 0 ? performance.now() : performanceTime };
  }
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
          const { contextTime, performanceTime } = heardAt(current);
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
  // How far each painted picture is from the sound heard at that moment, by the media positions and
  // the relation between them that the page receives, but without the page's own calculation.
  let heard = null;
  let relation = null;
  let offsets = [];
  const PageSocket = window.WebSocket;
  window.WebSocket = class extends PageSocket {
    constructor(...args) {
      super(...args);
      this.addEventListener('message', ({ data }) => {
        if (!(data instanceof ArrayBuffer) || data.byteLength !== 39) return;
        const view = new DataView(data);
        if (view.getUint8(0) !== 2 || view.getUint8(1) !== 1) return;
        window.qaSound.relate({ rate: view.getUint32(14), sample: Number(view.getBigUint64(23)), videoMs: Number(view.getBigUint64(31)) });
      });
    }
  };
  const drawImage = CanvasRenderingContext2D.prototype.drawImage;
  CanvasRenderingContext2D.prototype.drawImage = function (source, ...args) {
    // The page also decodes demo video, on canvases that are not shown.
    if (relation && heard && this.canvas.isConnected && typeof VideoFrame !== 'undefined' && source instanceof VideoFrame) {
      const now = performance.now();
      const { contextTime, performanceTime } = heardAt(heard.context);
      const sinceAnchor = contextTime * 1000 + now - performanceTime - heard.contextFrameIndex * 1000 / heard.outputSampleRate;
      const soundMs = (heard.sourceSamplePos - relation.sample) * 1000 / relation.rate + sinceAnchor;
      offsets.push({ at: now, timestampMs: source.timestamp / 1000, ms: soundMs - (source.timestamp / 1000 - relation.videoMs) });
      if (offsets.length > 2000) offsets.shift();
    }
    return drawImage.call(this, source, ...args);
  };
  const PageWorkletNode = window.AudioWorkletNode;
  window.AudioWorkletNode = class extends PageWorkletNode {
    constructor(...args) {
      super(...args);
      let last = '';
      this.port.addEventListener('message', ({ data }) => {
        if (data?.type !== 'anchor') return;
        heard = data.playing ? { ...data, context: this.context } : null;
        const { playing, underrunCount = 0, rebufferCount = 0 } = data;
        const next = JSON.stringify({ playing, underrunCount, rebufferCount });
        if (next !== last) note('player', { ...JSON.parse(next), bufferMs: Math.round(data.bufferFillMs) });
        last = next;
      });
    }
  };
  window.qaSound = {
    events,
    /** This sample and this picture belong to one moment. */
    relate(moment) {
      relation = moment;
      note('relation to the picture known');
    },
    /** The newest painted pictures: when, which one, and how late. */
    lastPictures() {
      return offsets.slice(-40).map(({ at, timestampMs, ms }) => [at, timestampMs, ms].map(Math.round));
    },
    /** `lateMs` of `picture` for every second so far. */
    history() {
      const seconds = [];
      for (let at = 0; at < performance.now(); at += 1_000) seconds.push(this.picture(at, at + 1_000).lateMs);
      return seconds;
    },
    /** The pictures painted between two page times, and how much later than their sound (median). */
    picture(fromMs, toMs) {
      const found = offsets.filter(({ at }) => at >= fromMs && at < toMs).map(({ ms }) => ms).sort((a, b) => a - b);
      return { fps: found.length * 1000 / (toMs - fromMs), lateMs: found.length ? Math.round(found[found.length >> 1]) : null };
    },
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
      return { sampleRate, startMs: first / sampleRate * 1000 + offset, latencyMs: context.outputLatency * 1000, text };
    },
  };
}
