// A receiver's RTTY decoder: its audio (to 12 kHz) read by the RTTY receiver (rttypool.ts, WebAssembly in a worker) as
// it comes; the conversation and our sending as every keyboard mode's (keyboard.ts). Also the receiver's state: the
// tones as tuned (the AFC), signal to noise, polarity, lock. Our over, held, sends diddles until ended.

import * as pool from './rttypool';
import { TextInstance, type TextEnv, type TextLine, type TextState } from './keyboard';
import type { RttyOpts, RttySpec } from './spec';

export type RttyLine = TextLine;

export interface RttyRx {
  /** 0 nothing heard, 1 a signal (not framed), 2 locked. */
  state: number;
  /** The higher tone as tuned now (the AFC's), Hz in the audio. */
  hiHz: number;
  snrDb: number;
  reverse: boolean;
  quality: number;
  afcHz: number;
}

export type RttyState = TextState<RttyRx>;

/** A retune by more than this starts a new line (and the reading afresh). */
export const SAME_HZ = 30;

const RX0: RttyRx = { state: 0, hiHz: 0, snrDb: 0, reverse: false, quality: 0, afcHz: 0 };

let keys = 0;

export class RttyInstance extends TextInstance<RttyRx> {
  private spec: RttySpec;
  private readonly key = `rtty${++keys}`;
  private offPool: () => void;

  constructor(rx: number, spec: RttySpec, dialNow: () => number, env: TextEnv = { source: () => 'RTTY', levelDb: () => 0 }, now: () => number = () => Date.now()) {
    super(rx, { status: 'loading', lines: [], rx: RX0, tx: 'idle' }, SAME_HZ, dialNow, env, now);
    this.spec = spec;
    pool.open(this.key, 12000, spec.opts, (m) => this.take(m));
    this.offPool = pool.onPoolState(() => this.poolIs(pool.poolState()));
    this.poolIs(pool.poolState());
  }

  protected toRx(x: Float32Array): void {
    pool.audio(this.key, this.gen, x);
  }

  protected forget(): void {
    this.put({ rx: { ...RX0, hiHz: this.spec.opts.markHz } });
  }

  protected hzNow(): number {
    return this.st.rx.hiHz;
  }

  take(m: pool.FromRx): void {
    if (this.stopped || m.type === 'found' || m.gen !== this.gen) return;
    if (m.type === 'status') {
      const rx: RttyRx = { state: m.state, hiHz: m.hiHz, snrDb: m.snrDb, reverse: m.reverse, quality: m.quality, afcHz: m.afcHz };
      const o = this.st.rx;
      if (rx.state !== o.state || Math.abs(rx.hiHz - o.hiHz) > 0.2 || Math.abs(rx.snrDb - o.snrDb) > 0.5 || rx.reverse !== o.reverse || Math.abs(rx.quality - o.quality) > 0.02) this.put({ rx });
    } else if (m.type === 'lock') this.locked(m.locked);
    else this.read(m.text, m.sure);
  }

  /** The tone pair as sent: the higher tone at `at` if given, else where it reads (the AFC's) when locked, else as
   * set; and whether reversed. */
  txTones(at?: number): { markHz: number; reverse: boolean } {
    const o = this.spec.opts;
    const hi = at !== undefined ? Math.round(at) : this.st.rx.state === 2 && this.st.rx.hiHz > 0 ? Math.round(this.st.rx.hiHz) : o.markHz;
    const reverse = o.polarity === 'reverse';
    return { markHz: reverse ? hi - o.shift : hi, reverse };
  }

  protected over(at?: number): { encoder: string; audioHz: number; options: Record<string, string> } {
    const o = this.spec.opts;
    const t = this.txTones(at);
    return { encoder: 'rtty', audioHz: t.markHz, options: { baud: String(o.baud), shift: String(o.shift), ...(t.reverse ? { reverse: '1' } : {}) } };
  }

  /** The tones of a pair near `hz` (Hz in the audio, the higher one), from the spectrum: null, none found. */
  find(hz: number, range = 100): Promise<number | null> {
    return pool.find(this.key, hz, range);
  }

  setSpec(spec: RttySpec): void {
    this.spec = spec;
    pool.set(this.key, spec.opts);
    if (this.st.rx.state !== 2) this.put({ rx: { ...this.st.rx, hiHz: spec.opts.markHz } });
  }

  get specNow(): RttySpec {
    return this.spec;
  }

  get opts(): RttyOpts {
    return this.spec.opts;
  }

  override stop(): void {
    super.stop();
    this.offPool();
    pool.close(this.key);
  }
}
