// The TX monitor: the server's processed transmit audio (0x22 frames on /ws/tx, Opus or PCM, 48 kHz mono) played
// with a short jitter buffer, and an analyser for its spectrum.

import { Decimate4 } from './decoders/decimate';
import { sinkTo } from './devices';
import { AudioSpectrum } from './fft';

type TapFn = (x: Float32Array, utcMs: number) => void;
const tapFns = new Set<TapFn>();
const tapSubs = new Set<() => void>();
const tapDec = new Decimate4();
const tapChanged = () => tapSubs.forEach((f) => f());

/** The transmitted audio at 12 kHz, for a decoder window's waterfall to show its own transmission (the receiver is
 * muted while keyed). While anyone listens, the Transmit panel asks the server for the monitor's audio. */
export const txTap = {
  on(fn: TapFn): () => void {
    tapFns.add(fn);
    if (tapFns.size === 1) tapChanged();
    return () => {
      if (tapFns.delete(fn) && tapFns.size === 0) tapChanged();
    };
  },
  wanted: (): boolean => tapFns.size > 0,
  onChange(f: () => void): () => void {
    tapSubs.add(f);
    return () => tapSubs.delete(f);
  },
  /** (the monitor's audio, 48 kHz, as it comes) */
  push(x: Float32Array): void {
    if (tapFns.size === 0 || x.length === 0) return;
    const y = tapDec.process(x);
    const utc = Date.now() - (x.length / 48000) * 1000;
    for (const f of tapFns) f(y, utc);
  },
};

type HeardFn = (x: Float32Array) => void;
const heardFns = new Set<HeardFn>();

/** The transmitted audio as the monitor hears it (48 kHz: the I/Q as sent while on the air, else the chain's output),
 * for a recording's operator side. While anyone listens, the Transmit panel asks the server for the monitor's audio
 * (with the as-sent stream). */
export const txHeard = {
  on(fn: HeardFn): () => void {
    heardFns.add(fn);
    if (heardFns.size === 1) tapChanged();
    return () => {
      if (heardFns.delete(fn) && heardFns.size === 0) tapChanged();
    };
  },
  wanted: (): boolean => heardFns.size > 0,
  onChange: txTap.onChange,
  push(x: Float32Array): void {
    if (heardFns.size === 0 || x.length === 0) return;
    for (const f of heardFns) f(x);
  },
};

export const MONITOR_LEAD_S = 0.08;

export class MonitorOut {
  private ctx: AudioContext | null = null;
  private gain: GainNode | null = null;
  analyser: AnalyserNode | null = null;
  /** The two streams' decoders: 0 the chain's output, 1 the I/Q as sent. */
  private dec: (AudioDecoder | null)[] = [null, null];
  private ts = [0, 0];
  /** When the next block starts, on the context's clock. */
  private at = 0;
  private vol = 0.5;

  private sink = '';
  /** The output device ('' the default), as the receivers'. */
  async setSink(id: string): Promise<void> {
    this.sink = id;
    await sinkTo(this.ctx, id);
  }

  /** Start (needs a user gesture the first time). */
  async start(): Promise<void> {
    if (!this.ctx) {
      this.ctx = new AudioContext({ sampleRate: 48000, latencyHint: 'interactive' });
      this.gain = this.ctx.createGain();
      this.gain.gain.value = this.vol;
      this.analyser = this.ctx.createAnalyser();
      this.analyser.fftSize = 4096;
      this.analyser.smoothingTimeConstant = 0.6;
      this.analyser.minDecibels = -100;
      this.analyser.maxDecibels = 0;
      // The analyser sees the audio before the volume: the spectrum doesn't move with it.
      this.analyser.connect(this.gain);
      this.gain.connect(this.ctx.destination);
      if (this.sink) void sinkTo(this.ctx, this.sink).catch(() => undefined);
    }
    await this.ctx.resume();
  }

  set volume(v: number) {
    this.vol = v;
    if (this.gain) this.gain.gain.value = v;
  }

  /** One frame's payload (`stream` 0: the chain's output; 1: the I/Q as sent): decoded always (for the spectra),
   * played only while started. */
  push(codec: number, payload: Uint8Array, stream = 0): void {
    const s = stream === 1 ? 1 : 0;
    const got = (x: Float32Array) => (s === 1 ? this.sent(x) : this.play(x));
    if (codec === 1) {
      if (typeof AudioDecoder === 'undefined') return;
      let d = this.dec[s];
      if (!d || d.state === 'closed') {
        d = new AudioDecoder({
          output: (a: AudioData) => {
            const x = new Float32Array(a.numberOfFrames);
            a.copyTo(x, { planeIndex: 0, format: 'f32-planar' });
            a.close();
            got(x);
          },
          error: (e) => console.warn('monitor Opus decoder', e),
        });
        d.configure({ codec: 'opus', sampleRate: 48000, numberOfChannels: 1 });
        this.dec[s] = d;
      }
      d.decode(new EncodedAudioChunk({ type: 'key', timestamp: this.ts[s]!, data: payload }));
      this.ts[s]! += 20000;
      return;
    }
    const n = payload.length >> 1;
    const dv = new DataView(payload.buffer, payload.byteOffset, payload.byteLength);
    const x = new Float32Array(n);
    for (let i = 0; i < n; i++) x[i] = dv.getInt16(2 * i, true) / 32768;
    got(x);
  }

  /** The processed TX audio's spectrum (what goes to the modulator). */
  readonly audioSpectrum = new AudioSpectrum(4096, 48000);
  /** When audio last came (the spectrum is stale after). */
  lastAudio = 0;
  /** The I/Q as sent (after Level, the back-off and PureSignal), demodulated: its spectrum, and when it last came
   * (only while on the air). */
  readonly sentSpectrum = new AudioSpectrum(4096, 48000);
  lastSent = 0;

  /** The as-sent stream is flowing (on the air): it's what's heard. */
  get sentFlowing(): boolean {
    return performance.now() - this.lastSent < 150;
  }

  private sent(x: Float32Array): void {
    this.sentSpectrum.push(x);
    this.lastSent = performance.now();
    this.heard(x);
  }

  /** What's heard (the as-sent audio while it flows, else the chain's): to the recording, and played if started. */
  private heard(x: Float32Array): void {
    txHeard.push(x);
    this.out(x);
  }
  /** Heard: off, the audio only feeds the spectrum (the Transmit audio window asks for it to show the output). */
  playing = false;

  private play(x: Float32Array): void {
    this.audioSpectrum.push(x);
    this.lastAudio = performance.now();
    txTap.push(x);
    // (heard: the I/Q as sent while it flows, the last there is of the signal; else, rehearsing, the chain's)
    if (!this.sentFlowing) this.heard(x);
  }

  private out(x: Float32Array): void {
    const ctx = this.ctx;
    if (!this.playing || !ctx || ctx.state !== 'running' || !this.analyser || x.length === 0) return;
    const now = ctx.currentTime;
    // Late (a gap, or the first block): start again a jitter buffer ahead; too far ahead (a burst): catch up.
    if (this.at < now + 0.005 || this.at > now + 4 * MONITOR_LEAD_S) this.at = now + MONITOR_LEAD_S;
    const b = ctx.createBuffer(1, x.length, 48000);
    b.copyToChannel(x as Float32Array<ArrayBuffer>, 0);
    const s = ctx.createBufferSource();
    s.buffer = b;
    s.connect(this.analyser);
    s.start(this.at);
    this.at += x.length / 48000;
  }

  /** The spectrum now, dB per bin (fftSize / 2 bins over 0–24 kHz), or null when not running. */
  spectrum(out: Float32Array<ArrayBuffer>): boolean {
    if (!this.analyser || this.ctx?.state !== 'running') return false;
    this.analyser.getFloatFrequencyData(out);
    return true;
  }

  stop(): void {
    for (const d of this.dec) if (d && d.state !== 'closed') d.close();
    this.dec = [null, null];
    void this.ctx?.close();
    this.ctx = null;
    this.analyser = null;
    this.gain = null;
  }
}
