// A receiver's PSK decoder: its audio (to 12 kHz) read by the PSK receivers (pskpool.ts, WebAssembly in a worker) as it
// comes; the conversation and our sending as every keyboard mode's (keyboard.ts). Besides the signal being worked,
// every other in the passband is read too: `signals`, each with its text so far. One picked from them goes on in the
// conversation from what it had said already, not a character missed.

import * as pool from './pskpool';
import { TextInstance, joined, type TextEnv, type TextState } from './keyboard';
import { oversWith } from '../pskband';
import type { FtDecode } from './ft';
import type { PskMode, PskOpts, PskSpec } from './spec';

export interface PskRx {
  /** 0 nothing heard, 1 a steady signal (a carrier, an over's end), 2 reading. */
  state: number;
  /** The signal's middle as tuned now (the AFC's), Hz in the audio. */
  hz: number;
  snrDb: number;
  reverse: boolean;
  quality: number;
  imd: pool.Imd | null;
  /** The mode it's plainly in, when that's not the one set. */
  really: PskMode | null;
}

/** A signal in the passband and what it has said. */
export interface PskSignal extends pool.Heard {
  text: string;
  sure: string;
  /** When its text last came. */
  textMs: number;
  /** When it was found. */
  firstMs: number;
}

export interface PskState extends TextState<PskRx> {
  /** By frequency. */
  signals: PskSignal[];
  /** Every over heard in the passband that names its stations, in FT's shape (for the QSO window). */
  overs: readonly FtDecode[];
}

/** A retune by more than this starts a new line, and the reading afresh. */
export const SAME_HZ = 5;
/** Clicked somewhere, what's this near is meant, Hz. */
export const CLICK_HZ = 45;
/** Another frequency or mode: what was heard there over this long is read first, seconds. */
export const BACK_S = 10;
/** A signal's text in the list is kept to this. */
const SIGNAL_CHARS = 600;
/** A signal quiet this long starts its next text on a new line. */
const NEW_LINE_MS = 4000;
/** What's this near our own over is it, Hz. */
const OWN_HZ = 20;

export const RX0: PskRx = { state: 0, hz: 0, snrDb: 0, reverse: false, quality: 0, imd: null, really: null };

let keys = 0;

export class PskInstance extends TextInstance<PskRx, PskState> {
  private spec: PskSpec;
  private readonly key = `psk${++keys}`;
  private offPool: () => void;
  /** The reading that began with the dial where it is; the last frequency set and mode. */
  private dialGen = 0;
  /** A signal picked: the options it will bring, already read. */
  private picked: PskOpts | null = null;
  /** The signal just picked, till its own reading begins: what it says meanwhile is the conversation's too. */
  private picking: number | null = null;
  /** Where our last over went, and its sense: the QSO stays there (each following the other would walk off). */
  private sentAt: number | null = null;
  private sense = false;
  /** Each signal's newest over. */
  private newest = new Map<number, FtDecode>();

  constructor(rx: number, spec: PskSpec, dialNow: () => number, env: TextEnv = { source: () => 'PSK', levelDb: () => 0 }, now: () => number = () => Date.now()) {
    super(rx, { status: 'loading', lines: [], rx: { ...RX0, hz: spec.opts.hz }, tx: 'idle', signals: [], overs: [] }, SAME_HZ, dialNow, env, now);
    this.spec = spec;
    pool.open(this.key, 12000, spec.opts, (m) => this.take(m));
    const poolChanged = () => {
      const s = pool.poolState();
      // (settings and readings since it was opened)
      if (s.state === 'ready') pool.set(this.key, this.spec.opts, this.gen, 0);
      this.poolIs(s);
    };
    this.offPool = pool.onPoolState(poolChanged);
    poolChanged();
  }

  protected toRx(x: Float32Array): void {
    pool.audio(this.key, this.dialGen, x);
  }

  protected forget(): void {
    this.dialGen = this.gen;
    this.picking = null;
    this.sentAt = null;
    this.newest.clear();
    this.put({ rx: { ...RX0, hz: this.spec.opts.hz }, signals: [] });
  }

  protected hzNow(): number {
    return this.st.rx.hz;
  }

  take(m: pool.FromPsk): void {
    if (this.stopped || m.type === 'found') return;
    if (m.type === 'band') {
      if (m.dial === this.dialGen) this.band(m);
      return;
    }
    if (m.gen !== this.gen) return;
    this.picking = null;
    if (m.type === 'status') {
      const rx: PskRx = { state: m.state, hz: m.hz, snrDb: m.snrDb, reverse: m.reverse, quality: m.quality, imd: m.imd, really: m.really };
      const o = this.st.rx;
      if (rx.state === 2) this.sense = rx.reverse;
      if (
        rx.state !== o.state ||
        Math.abs(rx.hz - o.hz) > 0.2 ||
        Math.abs(rx.snrDb - o.snrDb) > 0.5 ||
        rx.reverse !== o.reverse ||
        Math.abs(rx.quality - o.quality) > 0.02 ||
        rx.imd?.db !== o.imd?.db ||
        rx.really !== o.really
      )
        this.put({ rx });
    } else if (m.type === 'lock') this.locked(m.locked);
    else this.read(m.text, m.sure);
  }

  private band(m: Extract<pool.FromPsk, { type: 'band' }>): void {
    // (nothing on the band, still: nothing to redraw)
    if (m.heard.length === 0 && this.st.signals.length === 0) return;
    const now = this.now();
    const had = new Map(this.st.signals.map((s) => [s.id, s]));
    // (our own over, heard here: not a station's)
    const ours = (id: number) => this.sentAt !== null && this.sending() && Math.abs((m.heard.find((h) => h.id === id)?.hz ?? 0) - this.sentAt) < OWN_HZ;
    const said = new Map(m.said.filter((s) => !ours(s.id)).map((s) => [s.id, s]));
    const signals = m.heard
      .map((h): PskSignal => {
        const was = had.get(h.id) ?? { text: '', sure: '', textMs: 0, firstMs: now };
        const s = said.get(h.id);
        let { text, sure } = s?.fresh ? { text: '', sure: '' } : was;
        if (s?.text) {
          if (text && was.textMs && now - was.textMs > NEW_LINE_MS && !text.endsWith('\n')) [text, sure] = [`${text}\n`, `${sure}9`];
          ({ text, sure } = joined({ text, sure }, s.text, s.sure));
          if (text.length > SIGNAL_CHARS) [text, sure] = [text.slice(-SIGNAL_CHARS), sure.slice(-SIGNAL_CHARS)];
        }
        return { ...h, text, sure, textMs: s?.text ? now : was.textMs, firstMs: was.firstMs };
      })
      .sort((a, b) => a.hz - b.hz);
    let overs = this.st.overs;
    for (const s of signals) if (said.get(s.id)?.text) overs = oversWith(overs, s, this.dial, now, this.newest);
    for (const id of this.newest.keys()) if (!signals.some((s) => s.id === id)) this.newest.delete(id);
    this.put({ signals, overs });
    const more = this.picking !== null && said.get(this.picking);
    if (more && more.text) this.read(more.text, more.sure);
  }

  // ---- where it listens ----

  /** The PSK signal near `hz` (Hz in the audio): one being read already (its id), or found there; null: none. */
  async near(hz: number): Promise<{ id?: number; hz: number; mode: PskMode | null } | null> {
    const away = (s: PskSignal) => Math.abs(s.hz - hz);
    const s = this.st.signals.filter((x) => away(x) <= CLICK_HZ).sort((a, b) => away(a) - away(b))[0];
    return s ? { id: s.id, hz: s.hz, mode: s.mode } : pool.find(this.key, hz, CLICK_HZ);
  }

  /** Whether a signal of the passband's is the one being worked. */
  reads(s: PskSignal): boolean {
    return s.mode === this.spec.opts.mode && Math.abs(s.hz - this.st.rx.hz) < 6;
  }

  /** To a signal of the passband's: the options for it (for the spec, by the caller), its text so far a line of the
   * conversation, and the reading going on from there. Null: it has gone. */
  pick(id: number): PskOpts | null {
    const s = this.st.signals.find((x) => x.id === id);
    if (!s) return null;
    if (this.reads(s)) return this.spec.opts;
    const opts: PskOpts = { ...this.spec.opts, mode: s.mode, hz: Math.round(s.hz * 10) / 10 };
    this.picked = opts;
    this.picking = id;
    this.gen++;
    this.sentAt = null;
    this.sense = s.reverse;
    pool.pick(this.key, id, opts, this.gen);
    const lines = this.newLine();
    lines[lines.length - 1] = { ...lines[lines.length - 1]!, text: s.text.replace(/^\n+/, ''), sure: s.sure.slice(s.text.length - s.text.replace(/^\n+/, '').length), snr: s.snrDb, hz: s.hz };
    this.put({ lines: lines.slice(), rx: { state: s.state, hz: s.hz, snrDb: s.snrDb, reverse: s.reverse, quality: 1, imd: s.imd, really: null } });
    return opts;
  }

  setSpec(spec: PskSpec): void {
    const was = this.picked ?? this.spec.opts;
    const o = spec.opts;
    this.picked = null;
    this.spec = spec;
    const moved = Math.abs(o.hz - was.hz) > 1 || o.mode !== was.mode;
    if (moved) {
      this.gen++;
      this.sentAt = null;
      this.newLine();
    }
    pool.set(this.key, o, this.gen, moved ? BACK_S : 0);
    if (moved) this.put({ rx: { ...RX0, hz: o.hz } });
  }

  // ---- sending ----

  /** Where an over goes: `at` if given; where the last of this QSO went; the station's own frequency while it's read;
   * else as set. And QPSK's sense: as set, or as the station is read. */
  txAs(at?: number): { hz: number; reverse: boolean } {
    const o = this.spec.opts;
    const hz = at ?? this.sentAt ?? (this.st.rx.state === 2 ? this.st.rx.hz : o.hz);
    return { hz: Math.round(hz * 10) / 10, reverse: o.mode === 'qpsk31' && (o.sense === 'auto' ? this.sense : o.sense === 'reverse') };
  }

  protected over(at?: number): { encoder: string; audioHz: number; options: Record<string, string> } {
    const t = this.txAs(at);
    this.sentAt = t.hz;
    return { encoder: 'psk', audioHz: t.hz, options: { mode: this.spec.opts.mode, ...(t.reverse ? { reverse: '1' } : {}) } };
  }

  get opts(): PskOpts {
    return this.spec.opts;
  }

  override stop(): void {
    super.stop();
    this.offPool();
    pool.close(this.key);
  }
}
