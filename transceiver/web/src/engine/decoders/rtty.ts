// A receiver's RTTY decoder: its audio (to 12 kHz) read by the RTTY receiver (rttypool.ts, WebAssembly in a worker) as
// it comes, and the conversation kept as lines, each an over: what was read (a new one for each frequency listened to,
// after our sending, or when a station locks after a silence) and what we sent (as it went out). Our sending goes to
// the server's encoder as it's typed (engine/datatx.ts, streamed): it keys when there's text, and ends when all of it
// has gone (unless held, sending diddles until ended). Also the receiver's state: the tones as tuned (the AFC), signal
// to noise, polarity, lock.

import { Decimate4, mono } from './decimate';
import * as pool from './rttypool';
import * as datatx from '../datatx';
import type { DataTxState } from '../../wire/gen/control_pb';
import { DataTxState_State as St } from '../../wire/gen/control_pb';
import type { RttyOpts, RttySpec } from './spec';

export interface RttyLine {
  /** The receiver's dial when it started, Hz. */
  freqHz: number;
  atMs: number;
  text: string;
  /** A digit a character, how sure ('0'..'9'). */
  sure: string;
  /** Read: the reading it came from (a retune starts another). */
  gen?: number;
  /** Read: the signal to noise (dB) and the higher tone (Hz in the audio) as its text last came. */
  snr?: number;
  hz?: number;
  /** Sent by us: how many characters have gone out (the rest queued); stopped: cut short. */
  tx?: { sent: number; stopped?: boolean; done?: boolean };
}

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

export interface RttyState {
  status: 'loading' | 'ready' | 'error';
  error?: string;
  lines: RttyLine[];
  rx: RttyRx;
  /** Our over: none, starting, on the air (sending what's typed), ending (the rest, then off). */
  tx: 'idle' | 'starting' | 'on' | 'ending';
  /** Why the last over didn't go, or stopped. */
  txError?: string;
}

/** A retune by more than this starts a new line (and the reading afresh). */
export const SAME_HZ = 30;
const MAX_LINES = 300;
const MAX_LINE_CHARS = 6000;
/** A lock after this long without one starts a new line (another over). */
const NEW_OVER_MS = 5000;
/** With all that was typed gone and nothing more within this long, the over ends (unless held). */
const END_AFTER_MS = 600;
/** Text sent reads back for this long after our over (the receiver is a little behind): kept off our line. */
const AFTER_TX_MS = 1500;

const RX0: RttyRx = { state: 0, hiHz: 0, snrDb: 0, reverse: false, quality: 0, afcHz: 0 };

let keys = 0;

export class RttyInstance {
  private spec: RttySpec;
  private dec = new Decimate4();
  private dial: number;
  private gen = 0;
  private readonly key = `rtty${++keys}`;
  private st: RttyState = { status: 'loading', lines: [], rx: RX0, tx: 'idle' };
  private subs = new Set<() => void>();
  private audio = new Set<(x: Float32Array, utcMs: number) => void>();
  private offPool: () => void;
  private stopped = false;
  private lockedAt = 0;
  private lostAt = 0;
  /** Our over: its id with the server, and when it ended. */
  private txId: number | null = null;
  private txEndAt = 0;
  private endTimer: ReturnType<typeof setTimeout> | null = null;
  hold = false;

  constructor(
    readonly rx: number,
    spec: RttySpec,
    private readonly dialNow: () => number,
    private readonly env: { source: () => string; levelDb: () => number } = { source: () => 'RTTY', levelDb: () => 0 },
    private readonly now: () => number = () => Date.now(),
  ) {
    this.spec = spec;
    this.dial = dialNow();
    this.st.lines = [{ freqHz: this.dial, atMs: this.now(), text: '', sure: '', gen: 0 }];
    pool.open(this.key, 12000, spec.opts, (m) => this.take(m));
    this.offPool = pool.onPoolState(() => this.poolChanged());
    this.poolChanged();
  }

  feed(data: Float32Array, channels: number, utcMs: number, discontinuity: boolean): void {
    if (this.stopped) return;
    const d = this.dialNow();
    if (Math.abs(d - this.dial) > SAME_HZ) this.retuned(d);
    else if (d !== this.dial) this.dial = d;
    if (discontinuity) this.dec.reset();
    const x = this.dec.process(mono(data, channels));
    pool.audio(this.key, this.gen, x);
    for (const f of this.audio) f(x, Number.isFinite(utcMs) ? utcMs : Date.now());
  }

  private retuned(d: number): void {
    this.dial = d;
    this.gen++;
    this.lockedAt = this.lostAt = 0;
    this.newLine();
    this.put({ rx: { ...RX0, hiHz: this.spec.opts.markHz } });
  }

  /** A new read line (an empty one at the end is reused). */
  private newLine(lines = this.st.lines.slice()): RttyLine[] {
    const last = lines[lines.length - 1];
    if (last && !last.tx && last.text === '') lines[lines.length - 1] = { ...last, freqHz: this.dial, atMs: this.now(), gen: this.gen };
    else lines.push({ freqHz: this.dial, atMs: this.now(), text: '', sure: '', gen: this.gen });
    while (lines.length > MAX_LINES) lines.shift();
    this.put({ lines });
    return lines;
  }

  take(m: pool.FromRx): void {
    if (this.stopped || m.type === 'found' || m.gen !== this.gen) return;
    if (m.type === 'status') {
      const rx: RttyRx = { state: m.state, hiHz: m.hiHz, snrDb: m.snrDb, reverse: m.reverse, quality: m.quality, afcHz: m.afcHz };
      const o = this.st.rx;
      if (rx.state !== o.state || Math.abs(rx.hiHz - o.hiHz) > 0.2 || Math.abs(rx.snrDb - o.snrDb) > 0.5 || rx.reverse !== o.reverse || Math.abs(rx.quality - o.quality) > 0.02) this.put({ rx });
      return;
    }
    if (m.type === 'lock') {
      if (m.locked) {
        // (a lock after a silence: another over, on a line of its own)
        const quiet = this.lostAt > 0 && this.now() - this.lostAt > NEW_OVER_MS;
        if (quiet && this.st.lines.at(-1)?.text) this.newLine();
        this.lockedAt = this.now();
      } else this.lostAt = this.now();
      return;
    }
    // Text: on the newest read line; after our over (and what of it reads back), a new one.
    let lines = this.st.lines.slice();
    let i = lines.length - 1;
    if (lines[i]?.tx) {
      if (this.now() < this.txEndAt + AFTER_TX_MS || this.st.tx !== 'idle') return;
      lines = this.newLine(lines);
      i = lines.length - 1;
    }
    const l = lines[i]!;
    let text = l.text + m.text;
    let sure = l.sure + m.sure;
    if (text.length > MAX_LINE_CHARS) {
      const cut = text.indexOf(' ', text.length - MAX_LINE_CHARS) + 1;
      text = text.slice(cut);
      sure = sure.slice(cut);
    }
    lines[i] = { ...l, text, sure, snr: this.st.rx.snrDb, hz: this.st.rx.hiHz };
    this.put({ lines });
  }

  // ---- sending ----

  /** The tone pair as sent: where it reads (the AFC's) when locked, else as set; and whether reversed. */
  txTones(): { markHz: number; reverse: boolean } {
    const o = this.spec.opts;
    const hi = this.st.rx.state === 2 && this.st.rx.hiHz > 0 ? Math.round(this.st.rx.hiHz) : o.markHz;
    const reverse = o.polarity === 'reverse';
    return { markHz: reverse ? hi - o.shift : hi, reverse };
  }

  /** Text to send (a newline: CR LF): the over starts if it isn't on; more on the one on the air. Null, or why not. */
  send(text: string): string | null {
    if (!text) return null;
    if (this.endTimer) clearTimeout(this.endTimer);
    this.endTimer = null;
    if (this.txId !== null && (this.st.tx === 'on' || this.st.tx === 'starting')) {
      datatx.append(this.txId, text);
      return null;
    }
    if (!datatx.ready()) return 'the transmitter isn’t ready (no radio, or not connected)';
    if (this.st.tx === 'ending' && this.txId !== null) return 'the over is ending: a moment';
    const o = this.spec.opts;
    const t = this.txTones();
    const id = datatx.start(
      {
        encoder: 'rtty',
        dialHz: this.dialNow(),
        receiverId: this.rx,
        audioHz: t.markHz,
        // (every over starts on a new line at the other end)
        text: `\n${text}`,
        levelDb: this.env.levelDb(),
        source: this.env.source(),
        options: { baud: String(o.baud), shift: String(o.shift), ...(t.reverse ? { reverse: '1' } : {}) },
      },
      (s) => this.txState(id!, s),
    );
    if (id === null) return 'not connected';
    this.txId = id;
    const lines = this.st.lines.filter((l, i) => i < this.st.lines.length - 1 || l.tx || l.text !== '');
    lines.push({ freqHz: this.dial, atMs: this.now(), text: '', sure: '', tx: { sent: 0 } });
    while (lines.length > MAX_LINES) lines.shift();
    this.put({ lines, tx: 'starting', txError: undefined });
    return null;
  }

  /** End the over: what's queued goes, then off. */
  end(): void {
    if (this.txId === null || this.st.tx === 'ending' || this.st.tx === 'idle') return;
    datatx.append(this.txId, '', true);
    this.put({ tx: 'ending' });
  }

  /** Stop now: what's still to go is dropped. */
  halt(): void {
    if (this.txId !== null) datatx.cancel(this.txId, true);
  }

  private txState(id: number, s: DataTxState): void {
    if (id !== this.txId || this.stopped) return;
    const lines = this.st.lines.slice();
    let i = lines.length - 1;
    while (i >= 0 && !lines[i]!.tx) i--;
    const finished = s.state === St.DONE || s.state === St.CANCELLED || s.state === St.REFUSED || s.state === St.FAILED;
    if (i >= 0) {
      const l = lines[i]!;
      // (the text as the server took it: what Baudot can't send is gone; the first newline is the over's own)
      const text = s.sent.replace(/^\n/, '');
      const lead = s.sent.length - text.length;
      const sent = Math.max(0, Math.min(text.length, s.sentChars - lead));
      lines[i] = { ...l, text: text || l.text, tx: { sent: s.state === St.DONE ? text.length : sent, stopped: s.state === St.CANCELLED || s.state === St.FAILED, done: finished } };
    }
    if (finished) {
      this.txId = null;
      this.txEndAt = this.now();
      if (this.endTimer) clearTimeout(this.endTimer);
      this.endTimer = null;
      const err = s.state === St.REFUSED || s.state === St.FAILED ? s.reason || 'refused' : undefined;
      if (i >= 0 && s.state === St.REFUSED && !lines[i]!.text) lines.splice(i, 1);
      this.put({ lines, tx: 'idle', txError: err });
      return;
    }
    const tx = this.st.tx === 'ending' ? 'ending' : s.state === St.ON_AIR ? 'on' : this.st.tx;
    this.put({ lines, tx });
    // All that was typed has gone: the over ends shortly, unless held or more comes.
    if (tx === 'on' && s.pending === 0 && s.sentChars > 0 && !this.hold && !this.endTimer) {
      this.endTimer = setTimeout(() => {
        this.endTimer = null;
        if (!this.hold) this.end();
      }, END_AFTER_MS);
    }
  }

  // ---- the rest ----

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

  clear(): void {
    this.put({ lines: [{ freqHz: this.dial, atMs: this.now(), text: '', sure: '', gen: this.gen }] });
  }

  stop(): void {
    this.halt();
    this.stopped = true;
    this.offPool();
    if (this.endTimer) clearTimeout(this.endTimer);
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

  get = (): RttyState => this.st;

  private poolChanged(): void {
    const s = pool.poolState();
    if (s.state === 'error') this.put({ status: 'error', error: s.error });
    else if (s.state === 'ready' && this.st.status === 'loading') this.put({ status: 'ready' });
  }

  private put(p: Partial<RttyState>): void {
    this.st = { ...this.st, ...p };
    for (const f of this.subs) f();
  }
}
