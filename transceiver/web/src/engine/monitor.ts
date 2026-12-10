// The TX monitor: the server's processed transmit audio (0x22 frames on /ws/tx, Opus or PCM, 48 kHz mono) played
// with a short jitter buffer, and an analyser for its spectrum.

import { sinkTo } from './devices';
import { AudioSpectrum } from './fft';

export const MONITOR_LEAD_S = 0.08;

export class MonitorOut {
  private ctx: AudioContext | null = null;
  private gain: GainNode | null = null;
  analyser: AnalyserNode | null = null;
  private dec: AudioDecoder | null = null;
  private ts = 0;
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

  /** One frame's payload: decoded always (for the spectrum), played only while started. */
  push(codec: number, payload: Uint8Array): void {
    if (codec === 1) {
      if (typeof AudioDecoder === 'undefined') return;
      if (!this.dec || this.dec.state === 'closed') {
        this.dec = new AudioDecoder({
          output: (a: AudioData) => {
            const x = new Float32Array(a.numberOfFrames);
            a.copyTo(x, { planeIndex: 0, format: 'f32-planar' });
            a.close();
            this.play(x);
          },
          error: (e) => console.warn('monitor Opus decoder', e),
        });
        this.dec.configure({ codec: 'opus', sampleRate: 48000, numberOfChannels: 1 });
      }
      this.dec.decode(new EncodedAudioChunk({ type: 'key', timestamp: this.ts, data: payload }));
      this.ts += 20000;
      return;
    }
    const n = payload.length >> 1;
    const dv = new DataView(payload.buffer, payload.byteOffset, payload.byteLength);
    const x = new Float32Array(n);
    for (let i = 0; i < n; i++) x[i] = dv.getInt16(2 * i, true) / 32768;
    this.play(x);
  }

  /** The processed TX audio's spectrum (what goes to the modulator). */
  readonly audioSpectrum = new AudioSpectrum(4096, 48000);
  /** When audio last came (the spectrum is stale after). */
  lastAudio = 0;
  /** Heard: off, the audio only feeds the spectrum (the Transmit audio window asks for it to show the output). */
  playing = false;

  private play(x: Float32Array): void {
    const ctx = this.ctx;
    this.audioSpectrum.push(x);
    this.lastAudio = performance.now();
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
    if (this.dec && this.dec.state !== 'closed') this.dec.close();
    this.dec = null;
    void this.ctx?.close();
    this.ctx = null;
    this.analyser = null;
    this.gain = null;
  }
}
