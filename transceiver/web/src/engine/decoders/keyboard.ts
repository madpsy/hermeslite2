// What the keyboard modes' decoders (RTTY's, rtty.ts; PSK's, psk.ts) have in common: the conversation, kept as lines,
// each an over (what was read: a new one for each frequency listened to, after our sending, or when a station is
// read after a silence; and what we sent, as it went out); and our sending, to the server's encoder as it's typed
// (engine/datatx.ts, streamed): it keys when there's text, and ends when all of it has gone (unless held: it idles
// until ended).

import { Decimate4, mono } from './decimate';
import * as datatx from '../datatx';
import type { DataTxState } from '../../wire/gen/control_pb';
import { DataTxState_State as St } from '../../wire/gen/control_pb';

export interface TextLine {
  /** The receiver's dial when it started, Hz. */
  freqHz: number;
  atMs: number;
  text: string;
  /** A digit a character, how sure ('0'..'9'). */
  sure: string;
  /** Read: the reading it came from (a retune starts another). */
  gen?: number;
  /** Read: the signal to noise (dB) and the signal's frequency (Hz in the audio; RTTY: the higher tone) as its text
   * last came. */
  snr?: number;
  hz?: number;
  /** Sent by us: how many characters have gone out (the rest queued); stopped: cut short. */
  tx?: { sent: number; stopped?: boolean; done?: boolean };
}

export interface TextState<R> {
  status: 'loading' | 'ready' | 'error';
  error?: string;
  lines: TextLine[];
  rx: R;
  /** Our over: none, starting, on the air (sending what's typed), ending (the rest, then off). */
  tx: 'idle' | 'starting' | 'on' | 'ending';
  /** Why the last over didn't go, or stopped. */
  txError?: string;
}

/** What an over is sent as: the page's (its source, the level). */
export interface TextEnv {
  source: () => string;
  levelDb: () => number;
}

const MAX_LINES = 300;
export const MAX_LINE_CHARS = 6000;
/** A lock after this long without one starts a new line (another over). */
const NEW_OVER_MS = 5000;
/** With all that was typed gone and nothing more within this long, the over ends (unless held). */
const END_AFTER_MS = 600;
/** Text sent reads back for this long after our over (the receiver is a little behind): kept off our line. */
const AFTER_TX_MS = 1500;

/** What was read joined to a line: a backspace (typed live, it comes over the air) takes back the character before. */
export function joined(l: { text: string; sure: string }, text: string, sure: string): { text: string; sure: string } {
  let t = l.text;
  let s = l.sure;
  if (!text.includes('\b')) {
    t += text;
    s += sure;
  } else {
    [...text].forEach((c, i) => {
      if (c === '\b') {
        if (!t.endsWith('\n')) [t, s] = [t.slice(0, -1), s.slice(0, -1)];
      } else [t, s] = [t + c, s + (sure[i] ?? '9')];
    });
  }
  if (t.length > MAX_LINE_CHARS) {
    const cut = t.indexOf(' ', t.length - MAX_LINE_CHARS) + 1;
    t = t.slice(cut);
    s = s.slice(cut);
  }
  return { text: t, sure: s };
}

export abstract class TextInstance<R extends { state: number; snrDb: number }, S extends TextState<R> = TextState<R>> {
  protected dec = new Decimate4();
  protected dial: number;
  protected gen = 0;
  protected st: S;
  protected stopped = false;
  private subs = new Set<() => void>();
  private audio = new Set<(x: Float32Array, utcMs: number) => void>();
  private lostAt = 0;
  /** Our over: its id with the server, and when it ended. */
  private txId: number | null = null;
  private txEndAt = 0;
  private endTimer: ReturnType<typeof setTimeout> | null = null;
  hold = false;

  constructor(
    readonly rx: number,
    st: S,
    /** A retune by more than this (Hz) starts a new line, and the reading afresh. */
    private readonly sameHz: number,
    protected readonly dialNow: () => number,
    private readonly env: TextEnv,
    protected readonly now: () => number,
  ) {
    this.dial = dialNow();
    this.st = { ...st, lines: [{ freqHz: this.dial, atMs: this.now(), text: '', sure: '', gen: 0 }] };
  }

  /** The audio (12 kHz, mono) to its receiver. */
  protected abstract toRx(x: Float32Array): void;
  /** The dial moved: what it knew of the signal forgotten. */
  protected abstract forget(): void;
  /** The signal's frequency, for the line its text is on. */
  protected abstract hzNow(): number;
  /** An over's encoder, frequency and options (`at`: the frequency asked for). */
  protected abstract over(at?: number): { encoder: string; audioHz: number; options: Record<string, string> };

  feed(data: Float32Array, channels: number, utcMs: number, discontinuity: boolean): void {
    if (this.stopped) return;
    const d = this.dialNow();
    if (Math.abs(d - this.dial) > this.sameHz) {
      this.dial = d;
      this.gen++;
      this.lostAt = 0;
      this.newLine();
      this.forget();
    } else if (d !== this.dial) this.dial = d;
    if (discontinuity) this.dec.reset();
    const x = this.dec.process(mono(data, channels));
    this.toRx(x);
    for (const f of this.audio) f(x, Number.isFinite(utcMs) ? utcMs : Date.now());
  }

  /** A new read line (an empty one at the end is reused). */
  protected newLine(lines = this.st.lines.slice()): TextLine[] {
    const last = lines[lines.length - 1];
    if (last && !last.tx && last.text === '') lines[lines.length - 1] = { ...last, freqHz: this.dial, atMs: this.now(), gen: this.gen };
    else lines.push({ freqHz: this.dial, atMs: this.now(), text: '', sure: '', gen: this.gen });
    while (lines.length > MAX_LINES) lines.shift();
    this.put({ lines } as Partial<S>);
    return lines;
  }

  protected locked(on: boolean): void {
    if (on) {
      // (a lock after a silence: another over, on a line of its own)
      const quiet = this.lostAt > 0 && this.now() - this.lostAt > NEW_OVER_MS;
      if (quiet && this.st.lines.at(-1)?.text) this.newLine();
    } else this.lostAt = this.now();
  }

  /** Text: on the newest read line; after our over (and what of it reads back), a new one. */
  protected read(text: string, sure: string): void {
    let lines = this.st.lines.slice();
    let i = lines.length - 1;
    if (lines[i]?.tx) {
      if (this.sending()) return;
      lines = this.newLine(lines);
      i = lines.length - 1;
    }
    const l = lines[i]!;
    lines[i] = { ...l, ...joined(l, text, sure), snr: this.st.rx.snrDb, hz: this.hzNow() };
    this.put({ lines } as Partial<S>);
  }

  // ---- sending ----

  /** Our over is on the air, or may still read back. */
  protected sending(): boolean {
    return this.st.tx !== 'idle' || this.now() < this.txEndAt + AFTER_TX_MS;
  }

  /** Text to send (a newline: CR LF): the over starts if it isn't on; more on the one on the air. `at`: the
   * frequency, Hz (else its receiver's). Null, or why not. */
  send(text: string, at?: number): string | null {
    if (!text) return null;
    if (this.endTimer) clearTimeout(this.endTimer);
    this.endTimer = null;
    if (this.txId !== null && (this.st.tx === 'on' || this.st.tx === 'starting')) {
      datatx.append(this.txId, text);
      return null;
    }
    if (!datatx.ready()) return 'the transmitter isn’t ready (no radio, or not connected)';
    if (this.st.tx === 'ending' && this.txId !== null) return 'the over is ending: a moment';
    const id = datatx.start(
      {
        ...this.over(at),
        dialHz: this.dialNow(),
        receiverId: this.rx,
        // (every over starts on a new line at the other end)
        text: `\n${text}`,
        levelDb: this.env.levelDb(),
        source: this.env.source(),
      },
      (s) => this.txState(id!, s),
    );
    if (id === null) return 'not connected';
    this.txId = id;
    const lines = this.st.lines.filter((l, i) => i < this.st.lines.length - 1 || l.tx || l.text !== '');
    lines.push({ freqHz: this.dial, atMs: this.now(), text: '', sure: '', tx: { sent: 0 } });
    while (lines.length > MAX_LINES) lines.shift();
    this.put({ lines, tx: 'starting', txError: undefined } as Partial<S>);
    return null;
  }

  /** End the over: what's queued goes, then off. */
  end(): void {
    if (this.txId === null || this.st.tx === 'ending' || this.st.tx === 'idle') return;
    datatx.append(this.txId, '', true);
    this.put({ tx: 'ending' } as Partial<S>);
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
      // (the text as the server took it: what the mode can't send is gone; the first newline is the over's own)
      const text = s.sent.replace(/^\n/, '');
      const lead = s.sent.length - text.length;
      // (nothing said of it, the connection gone: what had gone out by then)
      const sent = s.sent ? Math.max(0, Math.min(text.length, s.sentChars - lead)) : l.tx!.sent;
      lines[i] = { ...l, text: text || l.text, tx: { sent: s.state === St.DONE ? text.length : sent, stopped: s.state === St.CANCELLED || s.state === St.FAILED, done: finished } };
    }
    if (finished) {
      this.txId = null;
      this.txEndAt = this.now();
      if (this.endTimer) clearTimeout(this.endTimer);
      this.endTimer = null;
      const err = s.state === St.REFUSED || s.state === St.FAILED ? s.reason || 'refused' : undefined;
      if (i >= 0 && s.state === St.REFUSED && !lines[i]!.text) lines.splice(i, 1);
      this.put({ lines, tx: 'idle', txError: err } as Partial<S>);
      return;
    }
    const tx = this.st.tx === 'ending' ? 'ending' : s.state === St.ON_AIR ? 'on' : this.st.tx;
    this.put({ lines, tx } as Partial<S>);
    // All that was typed has gone: the over ends shortly, unless held or more comes.
    if (tx === 'on' && s.pending === 0 && s.sentChars > 0 && !this.hold && !this.endTimer) {
      this.endTimer = setTimeout(() => {
        this.endTimer = null;
        if (!this.hold) this.end();
      }, END_AFTER_MS);
    }
  }

  // ---- the rest ----

  clear(): void {
    this.put({ lines: [{ freqHz: this.dial, atMs: this.now(), text: '', sure: '', gen: this.gen }] } as unknown as Partial<S>);
  }

  stop(): void {
    this.halt();
    this.stopped = true;
    if (this.endTimer) clearTimeout(this.endTimer);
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

  get = (): S => this.st;

  protected poolIs(s: { state: string; error?: string }): void {
    if (s.state === 'error') this.put({ status: 'error', error: s.error } as Partial<S>);
    else if (s.state === 'ready' && this.st.status === 'loading') this.put({ status: 'ready' } as Partial<S>);
  }

  protected put(p: Partial<S>): void {
    this.st = { ...this.st, ...p };
    for (const f of this.subs) f();
  }
}
