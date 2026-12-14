// Receive audio: decode (Opus by WebCodecs, or PCM), bring to 48 kHz, and play through an AudioWorklet that keeps a
// jitter buffer per stream and mixes them. Upsampling from 12/24 kHz is by a Kaiser-windowed sinc interpolator, so
// the audio keeps its quality (no linear interpolation).

import { AudioSpectrum } from './fft';
import * as rxtap from './rxtap';

export const WORKLET = `
class Mixer extends AudioWorkletProcessor {
  constructor() {
    super();
    this.streams = new Map();
    // Gains are kept apart from the streams: a receiver's gain can come before its first audio.
    this.gains = new Map();
    this.port.onmessage = (e) => {
      const m = e.data;
      if (m.type === 'push') {
        let s = this.streams.get(m.id);
        if (!s) {
          const g = this.gains.get(m.id) || { gain: 1, pan: 0, host: false };
          const [l, r] = Mixer.lr(g);
          s = { q: [], qlen: 0, off: 0, playing: false, gain: g.gain, pan: g.pan, host: !!g.host, cl: l, cr: r, target: m.target, underruns: 0 };
          this.streams.set(m.id, s);
        }
        if (m.discontinuity && s.qlen > s.target * 2) { s.q = []; s.qlen = 0; s.off = 0; }
        // Each frame keeps its own channel count (binaural switches a stream between mono and stereo with frames of
        // the other still queued); lengths are in sample frames.
        const ch = m.channels === 2 ? 2 : 1;
        const n = Math.floor(m.data.length / ch);
        if (n > 0) { s.q.push({ d: m.data, ch, n }); s.qlen += n; }
        // Too far behind (a stall that recovered): drop to the target.
        while (s.qlen - s.off > s.target * 6 && s.q.length > 1) {
          s.qlen -= s.q.shift().n;
          s.off = 0;
        }
      } else if (m.type === 'gain') {
        this.gains.set(m.id, { gain: m.gain, pan: m.pan, host: !!m.host });
        const s = this.streams.get(m.id);
        if (s) { s.gain = m.gain; s.pan = m.pan; s.host = !!m.host; }
      } else if (m.type === 'remove') {
        this.streams.delete(m.id);
        this.gains.delete(m.id);
      }
    };
    this.tick = 0;
  }
  static lr(g) {
    return [g.gain * Math.min(1, 1 - g.pan), g.gain * Math.min(1, 1 + g.pan)];
  }
  // Two outputs: 0 the speaker (the receivers this page plays), 1 everything heard, wherever it plays (those played on
  // the server computer's own device too, at the gain and pan they play at there): for anti-VOX and recordings.
  process(_in, outputs) {
    const out = outputs[0];
    const L = out[0], R = out[1] || out[0];
    L.fill(0); if (R !== L) R.fill(0);
    const all = outputs[1] || [];
    const AL = all[0] || null, AR = all[1] || all[0] || null;
    if (AL) AL.fill(0); if (AR && AR !== AL) AR.fill(0);
    const n = L.length;
    for (const [id, s] of this.streams) {
      // (one stream's fault never stops the rest, or this mixer: an exception here would silence it for good)
      try {
        const avail = s.qlen - s.off;
        if (!s.playing) {
          if (avail >= s.target) s.playing = true; else continue;
        }
        if (avail < n) { s.playing = false; s.underruns++; continue; }
        // Pan (a balance, for stereo), and gain changes ramped across the block: no clicks on mute or solo.
        const [gl, gr] = Mixer.lr(s);
        const dl = (gl - s.cl) / n, dr = (gr - s.cr) / n;
        for (let i = 0; i < n; i++) {
          const f = s.q[0];
          if (!f) { s.qlen = 0; s.off = 0; s.playing = false; break; }
          const a = s.cl + dl * (i + 1), b = s.cr + dr * (i + 1);
          const l = f.ch === 2 ? f.d[2 * s.off] * a : f.d[s.off] * a;
          const r = f.ch === 2 ? f.d[2 * s.off + 1] * b : f.d[s.off] * b;
          if (!s.host) { L[i] += l; if (R !== L) R[i] += r; }
          if (AL) { AL[i] += l; if (AR !== AL) AR[i] += r; }
          s.off++;
          if (s.off >= f.n) { s.q.shift(); s.qlen -= f.n; s.off = 0; }
        }
        s.cl = gl; s.cr = gr;
      } catch (e) {
        s.q = []; s.qlen = 0; s.off = 0; s.playing = false;
      }
    }
    if (++this.tick % 100 === 0) {
      const st = [];
      for (const [id, s] of this.streams) st.push({ id, buffered: (s.qlen - s.off) / sampleRate, underruns: s.underruns });
      this.port.postMessage(st);
    }
    return true;
  }
}
registerProcessor('hl2trx-mixer', Mixer);
`;

/** Upsample by an integer factor with a Kaiser-windowed sinc (polyphase), keeping state across blocks. */
class Interpolator {
  private phases: Float32Array[];
  private hist: Float32Array;
  constructor(
    readonly factor: number,
    private taps = 32,
  ) {
    const beta = 8;
    const i0 = (x: number) => {
      let s = 1,
        t = 1;
      for (let k = 1; k < 40; k++) {
        t *= (x * x) / (4 * k * k);
        s += t;
      }
      return s;
    };
    const total = taps * factor;
    const h = new Float64Array(total);
    const mid = (total - 1) / 2;
    const fc = 0.5 / factor; // cut-off at the input's Nyquist, as a fraction of the output rate
    for (let i = 0; i < total; i++) {
      const t = i - mid;
      const sinc = t === 0 ? 2 * fc : Math.sin(2 * Math.PI * fc * t) / (Math.PI * t);
      const r = (2 * i) / (total - 1) - 1;
      h[i] = sinc * (i0(beta * Math.sqrt(Math.max(0, 1 - r * r))) / i0(beta)) * factor;
    }
    this.phases = [];
    for (let p = 0; p < factor; p++) {
      const ph = new Float32Array(taps);
      for (let k = 0; k < taps; k++) ph[k] = h[k * factor + p]!;
      this.phases.push(ph);
    }
    this.hist = new Float32Array(taps);
  }
  process(x: Float32Array): Float32Array {
    const { factor, taps } = this;
    const out = new Float32Array(x.length * factor);
    const buf = new Float32Array(taps - 1 + x.length);
    buf.set(this.hist.subarray(1), 0);
    buf.set(x, taps - 1);
    for (let n = 0; n < x.length; n++) {
      for (let p = 0; p < factor; p++) {
        const ph = this.phases[p]!;
        let acc = 0;
        for (let k = 0; k < taps; k++) acc += buf[n + taps - 1 - k]! * ph[k]!;
        out[n * factor + p] = acc;
      }
    }
    this.hist.set(buf.subarray(buf.length - taps));
    return out;
  }
}

interface Stream {
  rate: number;
  channels: number;
  interp: Interpolator[] | null;
  opus: AudioDecoder | null;
  opusChannels: number;
  ts: number;
}

export interface StreamStats {
  id: number;
  buffered: number;
  underruns: number;
}

export class AudioOut {
  ctx: AudioContext | null = null;
  private node: AudioWorkletNode | null = null;
  private meter: AnalyserNode | null = null;
  private meterBuf = new Float32Array(1024);
  private streams = new Map<number, Stream>();
  private starting: Promise<void> | null = null;
  /** Each receiver's gain as last set: audio starts only once the browser allows it (a click), after they're set. */
  private gains = new Map<number, { gain: number; pan: number; host: boolean }>();
  targetMs = 60;
  onStats: (s: StreamStats[]) => void = () => {};

  /** Start audio (needs a user gesture the first time). */
  start(): Promise<void> {
    if (this.ctx?.state === 'running') return Promise.resolve();
    if (this.starting) return this.starting;
    this.starting = (async () => {
      const ctx = (this.ctx ??= new AudioContext({ sampleRate: 48000, latencyHint: 'interactive' }));
      if (!this.node) {
        const url = URL.createObjectURL(new Blob([WORKLET], { type: 'text/javascript' }));
        await ctx.audioWorklet.addModule(url).finally(() => URL.revokeObjectURL(url));
        this.node = new AudioWorkletNode(ctx, 'hl2trx-mixer', { numberOfOutputs: 2, outputChannelCount: [2, 2] });
        this.node.port.onmessage = (e) => this.onStats(e.data as StreamStats[]);
        for (const [id, g] of this.gains) this.node.port.postMessage({ type: 'gain', id, ...g });
        this.node.connect(ctx.destination, 0);
        // What's heard (after the mix and the volume), here or on the server computer's own device: for anti-VOX.
        this.meter = new AnalyserNode(ctx, { fftSize: 1024 });
        this.node.connect(this.meter, 1);
        if (this.sink) await this.setSink(this.sink).catch(() => undefined);
      }
      await ctx.resume();
    })().finally(() => (this.starting = null));
    return this.starting;
  }

  /** The output device ('' the default): now if running, else when audio starts. Throws if the device can't be
   * used (gone, or not allowed). */
  private sink = '';
  async setSink(id: string): Promise<void> {
    this.sink = id;
    const c = this.ctx as (AudioContext & { setSinkId?: (id: string) => Promise<void> }) | null;
    if (c?.setSinkId) await c.setSinkId(id);
  }

  /** What's heard (after the mix and the volume; here, or on the server computer's own device), also into `to` (a
   * recorder) until the returned stop. */
  tap(to: AudioNode): () => void {
    const n = this.node;
    if (!n) return () => {};
    n.connect(to, 1);
    return () => {
      try {
        n.disconnect(to, 1);
      } catch {
        /* (gone already) */
      }
    };
  }

  get running(): boolean {
    return this.ctx?.state === 'running';
  }

  /** The peak of what's heard over the last 21 ms (here, or on the server computer's own device), dBFS (−120 when
   * silent or stopped). */
  outputDb(): number {
    if (!this.meter || !this.running) return -120;
    this.meter.getFloatTimeDomainData(this.meterBuf);
    let p = 0;
    for (const v of this.meterBuf) p = Math.max(p, Math.abs(v));
    return 20 * Math.log10(Math.max(p, 1e-6));
  }

  /** A receiver's gain and pan; `host`: it plays on the server computer's own device instead (not here, though it
   * still counts as heard: anti-VOX, recordings). */
  setGain(id: number, gain: number, pan = 0, host = false): void {
    this.gains.set(id, { gain, pan, host });
    this.node?.port.postMessage({ type: 'gain', id, gain, pan, host });
  }

  remove(id: number): void {
    const s = this.streams.get(id);
    if (s?.opus && s.opus.state !== 'closed') s.opus.close();
    this.streams.delete(id);
    this.gains.delete(id);
    this.node?.port.postMessage({ type: 'remove', id });
  }

  /** The receiver whose audio the spectrum shows (before the volume), and its analyser. */
  watch: number | null = null;
  readonly spectrum = new AudioSpectrum(4096, 48000);

  private play(id: number, data: Float32Array, channels: number, discontinuity: boolean, utcMs = NaN): void {
    rxtap.emit(id, data, channels, discontinuity, utcMs);
    if (!this.node || !this.running) return;
    if (id === this.watch) this.spectrum.push(data, channels, 0);
    const target = Math.round((this.targetMs / 1000) * 48000);
    this.node.port.postMessage({ type: 'push', id, data, channels, target, discontinuity }, [data.buffer]);
  }

  /** One audio message (0x20): header fields and payload. */
  push(id: number, codec: number, rate: number, channels: number, discontinuity: boolean, payload: Uint8Array, utcMs = NaN): void {
    // (decoded while it plays, or while something listens to this receiver: rxtap, speaker or not)
    if (!this.running && !rxtap.wanted(id)) return;
    let s = this.streams.get(id);
    if (!s || s.rate !== rate || s.channels !== channels) {
      if (s?.opus && s.opus.state !== 'closed') s.opus.close();
      const f = 48000 / rate;
      s = {
        rate,
        channels,
        interp: f > 1 ? Array.from({ length: channels }, () => new Interpolator(f)) : null,
        opus: null,
        opusChannels: 0,
        ts: 0,
      };
      this.streams.set(id, s);
    }
    if (codec === 1) {
      this.opus(id, s, channels, discontinuity, payload, utcMs);
      return;
    }
    // PCM s16le, interleaved.
    const n = payload.length >> 1;
    const dv = new DataView(payload.buffer, payload.byteOffset, payload.byteLength);
    const per = n / channels;
    if (!s.interp) {
      const out = new Float32Array(n);
      for (let i = 0; i < n; i++) out[i] = dv.getInt16(2 * i, true) / 32768;
      this.play(id, out, channels, discontinuity, utcMs);
      return;
    }
    const chans: Float32Array[] = [];
    for (let c = 0; c < channels; c++) {
      const x = new Float32Array(per);
      for (let i = 0; i < per; i++) x[i] = dv.getInt16(2 * (i * channels + c), true) / 32768;
      chans.push(s.interp[c]!.process(x));
    }
    const m = chans[0]!.length;
    const out = new Float32Array(m * channels);
    for (let i = 0; i < m; i++) for (let c = 0; c < channels; c++) out[i * channels + c] = chans[c]![i]!;
    this.play(id, out, channels, discontinuity, utcMs);
  }

  private opus(id: number, s: Stream, channels: number, discontinuity: boolean, payload: Uint8Array, utcMs: number): void {
    if (typeof AudioDecoder === 'undefined') return;
    if (!s.opus || s.opus.state === 'closed' || s.opusChannels !== channels) {
      if (s.opus && s.opus.state !== 'closed') s.opus.close();
      let disc = true;
      s.opus = new AudioDecoder({
        output: (a: AudioData) => {
          const n = a.numberOfFrames;
          const ch = a.numberOfChannels;
          const out = new Float32Array(n * ch);
          if (ch === 1) a.copyTo(out, { planeIndex: 0, format: 'f32-planar' });
          else {
            const planes = Array.from({ length: ch }, (_, p) => {
              const b = new Float32Array(n);
              a.copyTo(b, { planeIndex: p, format: 'f32-planar' });
              return b;
            });
            for (let i = 0; i < n; i++) for (let p = 0; p < ch; p++) out[i * ch + p] = planes[p]![i]!;
          }
          // (a stamped packet's timestamp is its UTC in µs; an unstamped one counts from 0)
          const utc = a.timestamp > 1e14 ? a.timestamp / 1000 : NaN;
          a.close();
          this.play(id, out, ch, disc, utc);
          disc = false;
        },
        error: (e) => console.warn('Opus decoder', e),
      });
      s.opus.configure({ codec: 'opus', sampleRate: 48000, numberOfChannels: channels });
      s.opusChannels = channels;
    }
    void discontinuity;
    const ts = Number.isFinite(utcMs) ? Math.round(utcMs * 1000) : s.ts;
    s.opus.decode(new EncodedAudioChunk({ type: 'key', timestamp: ts, data: payload }));
    s.ts += 20000;
  }
}
