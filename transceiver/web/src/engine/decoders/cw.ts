// A receiver's CW decoder: its audio (to 12 kHz) read by the CW neural network (cwpool.ts) as it comes, the text kept
// as a line for each frequency listened to (a retune starts a new one), the newest still being read: its settled text,
// and after it what it reads as now (which may change), with how sure the network was of each character. Also the note
// heard and the speed, while text is being read. The reader hears a note 400–1200 Hz in the audio: in CW mode, the
// pitch; any other mode, wherever the signal falls.

import { Decimate4, mono } from './decimate';
import * as pool from './cwpool';
import * as sent from '../cwsent';
import { CwSpeed } from './cwspeed';
import { CwOver } from '../cwturn';
import type { CwSpec } from './spec';

export interface CwLine {
  /** The frequency it was read on (the receiver's dial), Hz. */
  freqHz: number;
  /** When it started. */
  atMs: number;
  /** Settled. */
  text: string;
  /** A digit a character, '0' (under 10% sure) to '9' (90% or more). */
  sure: string;
  /** Read: the reading it came from (a retune starts another). */
  gen?: number;
  /** Sent by us: the speed, each character's end (ms, as atMs), and how many have gone out (the rest queued). */
  tx?: { wpm: number; ends: number[]; sent: number; stopped?: boolean };
}

export interface CwState {
  status: 'loading' | 'ready' | 'error';
  error?: string;
  lines: CwLine[];
  pending: string;
  pendingSure: string;
  /** The note heard, Hz in the audio (0: not told). */
  pitch: number;
  /** Its speed, WPM, from the keying at the note heard (cwspeed.ts; 0 until there's enough of it). */
  wpm: number;
  /** Text read in the last few seconds (the note and speed are of it; with none, they may be of noise). */
  reading: boolean;
}

/** A retune by more than this starts a new line (and the reading afresh). */
export const SAME_HZ = 50;
const MAX_LINES = 200;
const MAX_LINE_CHARS = 4000;
/** Text read within this long: the note and speed are shown. */
export const READING_MS = 8000;
/** Text sent starts about this long after it's given to the transmitter (the server's lead and the network). */
export const SEND_LEAD_MS = 100;
/** Text read up to this long after our sending ends is of what was heard before it (the reader is behind the audio);
 * after it, a new line. */
export const BEHIND_MS = 4000;
/** Sending that follows its line within this long goes on the same line. */
const SAME_OVER_MS = 3000;

/** A line's text with more settled on, cut from the front (at a word) past MAX_LINE_CHARS. */
export function grow(text: string, sure: string, settled: string, more: string): [string, string] {
  let t = text + settled;
  let s = sure + more.padEnd(settled.length, '9').slice(0, settled.length);
  if (t.length > MAX_LINE_CHARS) {
    const cut = t.indexOf(' ', t.length - MAX_LINE_CHARS) + 1;
    t = t.slice(cut);
    s = s.slice(cut);
  }
  return [t, s];
}

/** When a line ends: a sent one's last character (queued ones included); a read one, now. */
export function lineEnd(l: CwLine): number {
  return l.tx ? (l.tx.ends[l.tx.ends.length - 1] ?? l.atMs) : Infinity;
}

let keys = 0;

export class CwInstance {
  private spec: CwSpec;
  private dec = new Decimate4();
  private dial: number;
  private gen = 0;
  private readonly key = `cw${++keys}`;
  private st: CwState = { status: 'loading', lines: [], pending: '', pendingSure: '', pitch: 0, wpm: 0, reading: false };
  private subs = new Set<() => void>();
  private audio = new Set<(x: Float32Array, utcMs: number) => void>();
  private speed = new CwSpeed(12000);
  private readAt = 0;
  /** Whose turn it is, from what's read (the window's lamp asks it). */
  readonly over: CwOver;
  private offPool: () => void;
  private offSent: () => void;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private stopped = false;
  /** When all we've been given to send will have gone. */
  private ownEnd = 0;

  constructor(
    readonly rx: number,
    spec: CwSpec,
    private readonly dialNow: () => number,
    private readonly now: () => number = () => Date.now(),
  ) {
    this.spec = spec;
    this.dial = dialNow();
    this.over = new CwOver(now);
    this.st.lines = [{ freqHz: this.dial, atMs: this.now(), text: '', sure: '', gen: 0 }];
    pool.open(this.key, (m) => this.take(m));
    this.offSent = sent.on((e) => this.sentEvent(e));
    this.offPool = pool.onPoolState(() => this.poolChanged());
    this.poolChanged();
  }

  feed(data: Float32Array, channels: number, utcMs: number, discontinuity: boolean): void {
    if (this.stopped) return;
    const d = this.dialNow();
    if (Math.abs(d - this.dial) > SAME_HZ) this.retuned(d);
    else if (d !== this.dial) {
      // (a small retune: the same line, its frequency followed)
      this.dial = d;
      const lines = this.st.lines.slice();
      lines[lines.length - 1] = { ...lines[lines.length - 1]!, freqHz: d };
      this.put({ lines });
    }
    if (discontinuity) this.dec.reset();
    const x = this.dec.process(mono(data, channels));
    pool.audio(this.key, this.gen, 12000, x);
    this.speed.push(x, this.st.pitch);
    this.over.keying(this.speed.quietMs(), this.speed.ditMs());
    for (const f of this.audio) f(x, Number.isFinite(utcMs) ? utcMs : Date.now());
  }

  private retuned(d: number): void {
    this.dial = d;
    this.gen++;
    this.speed.reset();
    this.over.reset();
    this.readAt = 0;
    const lines = this.st.lines.filter((l) => l.text !== '').slice(-(MAX_LINES - 1));
    lines.push({ freqHz: d, atMs: this.now(), text: '', sure: '', gen: this.gen });
    this.put({ lines, pending: '', pendingSure: '', pitch: 0, wpm: 0, reading: false });
  }

  /** The worker's text or signal for this decoder. A previous gen's settled text (a retune's leftovers) goes on the
   * line before the newest. */
  take(m: pool.FromReader): void {
    if (this.stopped) return;
    if (m.type === 'failed') {
      this.put({ status: 'error', error: m.message });
      return;
    }
    if (m.type === 'text') {
      const lines = this.st.lines.slice();
      const at = m.settled ? this.lineFor(lines, m.gen) : -1;
      if (at >= 0) {
        const l = lines[at]!;
        const [text, sure] = grow(l.text, l.sure, m.settled, m.sure);
        lines[at] = { ...l, text, sure };
      }
      if (m.gen !== this.gen) {
        if (at >= 0) this.put({ lines });
        return;
      }
      this.over.take(m.settled, m.sure, m.pending, m.pendingSure);
      if (m.settled.trim() || m.pending.trim()) this.readAt = this.now();
      this.put({ lines, pending: m.pending, pendingSure: m.pendingSure, reading: this.reading() });
      return;
    }
    if (m.gen !== this.gen) return;
    // (the note moved: a different signal, its speed afresh)
    if (this.st.pitch > 0 && m.pitch > 0 && Math.abs(m.pitch - this.st.pitch) > 30) this.speed.reset();
    const wpm = this.speed.wpm();
    const reading = this.reading();
    if (m.pitch !== this.st.pitch || wpm !== this.st.wpm || reading !== this.st.reading) this.put({ pitch: m.pitch, wpm, reading });
  }

  /** The line a reading's settled text goes on: its own newest; after our sending, the line before it while the text
   * is of what was heard before (BEHIND_MS), then a new line (added to `lines`). -1: none (an old reading's). */
  private lineFor(lines: CwLine[], gen: number): number {
    if (gen !== this.gen && gen !== this.gen - 1) return -1;
    let i = lines.length - 1;
    while (i >= 0 && lines[i]!.gen !== gen) i--;
    if (i < 0 || gen !== this.gen || i === lines.length - 1) return i;
    const last = lines[lines.length - 1]!;
    if (last.tx && this.now() < lineEnd(last) + BEHIND_MS) return i;
    lines.push({ freqHz: this.dial, atMs: this.now(), text: '', sure: '', gen });
    if (lines.length > MAX_LINES) lines.shift();
    return lines.length - 1;
  }

  /** Our sending, on this receiver: a line of its own (or more on the one before, the same over), filled in as it goes
   * out; stopped, what hadn't gone is dropped. */
  private sentEvent(e: sent.SentEvent): void {
    if (this.stopped) return;
    if (e.type === 'stop') {
      this.over.stopped();
      this.ownEnd = 0;
      this.advance();
      const lines = this.st.lines.map((l) =>
        l.tx && !l.tx.stopped && l.tx.sent < l.text.length
          ? { ...l, text: l.text.slice(0, l.tx.sent), tx: { ...l.tx, ends: l.tx.ends.slice(0, l.tx.sent), stopped: true } }
          : l,
      );
      this.put({ lines: lines.filter((l) => !l.tx || l.text !== '') });
      return;
    }
    const s = e.sent;
    // (with a split the transmitter is on another receiver: our over all the same)
    if (s.text) {
      this.ownEnd = Math.max(s.atMs + SEND_LEAD_MS, this.ownEnd) + (sent.charEnds(s.text, s.wpm).at(-1) ?? 0);
      this.over.sent(s.text, this.ownEnd);
    }
    if (s.rx !== this.rx || !s.text) return;
    const lines = this.st.lines.slice();
    const last = lines[lines.length - 1]!;
    const start = Math.max(s.atMs + SEND_LEAD_MS, last.tx && !last.tx.stopped ? lineEnd(last) : 0);
    const ends = sent.charEnds(s.text, s.wpm).map((t) => start + t);
    if (last.tx && !last.tx.stopped && start < lineEnd(last) + SAME_OVER_MS) {
      lines[lines.length - 1] = { ...last, text: last.text + s.text, tx: { ...last.tx, ends: [...last.tx.ends, ...ends] } };
    } else {
      lines.push({ freqHz: this.dial, atMs: start, text: s.text, sure: '', tx: { wpm: s.wpm, ends, sent: 0 } });
      if (lines.length > MAX_LINES) lines.shift();
    }
    this.put({ lines });
    this.advance();
  }

  /** Our sending's characters that have gone out by now; the next check when the next one goes. */
  advance(): void {
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    const now = this.now();
    let next = Infinity;
    let changed = false;
    const lines = this.st.lines.map((l) => {
      if (!l.tx || l.tx.sent >= l.text.length) return l;
      let n = l.tx.sent;
      while (n < l.tx.ends.length && l.tx.ends[n]! <= now) n++;
      if (n < l.tx.ends.length) next = Math.min(next, l.tx.ends[n]!);
      if (n === l.tx.sent) return l;
      changed = true;
      return { ...l, tx: { ...l.tx, sent: n } };
    });
    if (changed) this.put({ lines });
    if (next < Infinity && !this.stopped) this.timer = setTimeout(() => this.advance(), Math.max(10, next - now));
  }

  private reading(): boolean {
    return this.readAt > 0 && this.now() - this.readAt < READING_MS;
  }

  setSpec(spec: CwSpec): void {
    this.spec = spec;
  }

  get specNow(): CwSpec {
    return this.spec;
  }

  /** Clear the text (the line being read starts empty). */
  clear(): void {
    this.over.reset();
    this.put({ lines: [{ freqHz: this.dial, atMs: this.now(), text: '', sure: '', gen: this.gen }], pending: '', pendingSure: '' });
  }

  stop(): void {
    this.stopped = true;
    this.offPool();
    this.offSent();
    if (this.timer) clearTimeout(this.timer);
    pool.close(this.key);
    this.subs.clear();
    this.audio.clear();
  }

  onAudio(fn: (x: Float32Array, utcMs: number) => void): () => void {
    this.audio.add(fn);
    return () => this.audio.delete(fn);
  }

  subscribe = (fn: () => void): (() => void) => {
    this.subs.add(fn);
    return () => this.subs.delete(fn);
  };

  get = (): CwState => this.st;

  private poolChanged(): void {
    const s = pool.poolState();
    if (s.state === 'error') this.put({ status: 'error', error: s.error });
    else if (s.state === 'ready' && this.st.status === 'loading') this.put({ status: 'ready' });
  }

  private put(p: Partial<CwState>): void {
    this.st = { ...this.st, ...p };
    for (const f of this.subs) f();
  }
}
