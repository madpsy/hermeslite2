// JS8's sending: a line is split into frames by the server (its encoder, engine/datatx.ts's check), and each frame goes
// in its own period, one after the other, asked for just before it's due. One line at a time, the rest waiting; Halt
// stops what's on the air and drops them all. The frequency is the operator's as the line begins, and stays: the dial
// moved under it stops it.

import type { DataTxChecked, DataTxState } from '../wire/gen/control_pb';
import { DataTxState_State as St } from '../wire/gen/control_pb';
import type { DataTxAsk } from './datatx';
import { SPEEDS, type Speed } from './js8';

/** A frame is asked for this long before its period. */
export const ASK_MS = 1500;
/** Another of the page's decoders transmitting: waited for so long. */
export const WAIT_MS = 60_000;

export interface TxFrame {
  frame: string;
  kind: number;
  /** As it's read at the other end. */
  text: string;
}

/** What a line would go out as. */
export interface Plan {
  frames: TxFrame[];
  /** Characters JS8 has no code for went to "#". */
  replaced: boolean;
  error: string;
}

/** A line to send, or on its way. */
export interface Line {
  id: number;
  to: string;
  /** What was typed. */
  said: string;
  speed: Speed;
  frames: TxFrame[];
  /** Frames on the air or gone. */
  sent: number;
  /** Sent by itself, not by the operator; dropped if it hasn't begun by `by` (UTC ms). */
  auto: boolean;
  by?: number;
  state: 'waiting' | 'sending' | 'done' | 'stopped';
  why: string;
}

export interface Env {
  now(): number;
  ready(): boolean;
  start(a: DataTxAsk, on: (s: DataTxState) => void): number | null;
  cancel(id: number, now: boolean): void;
  check(encoder: string, text: string, options: Record<string, string>): Promise<DataTxChecked>;
  me(): { call: string; grid: string };
  receiverId: number;
  dialHz(): number;
  audioHz(): number;
  speed(): Speed;
  levelDb(): number;
  source(): string;
  /** Why nothing can be sent now ('': it can). */
  problem(): string;
  /** A line changed (begun, a frame more, over). */
  changed(l: Line): void;
}

export class Js8Tx {
  private queue: Line[] = [];
  private ids = 0;
  /** The frame asked for or on the air: its transmission's id. */
  private cur: number | null = null;
  /** Where the line in hand goes: set as its first frame is asked for. */
  private at: { dialHz: number; audioHz: number } | null = null;
  /** No frame before this (UTC ms). */
  private notBefore = 0;
  private waitingSince = 0;
  /** What's holding it up, or ''. */
  note = '';

  constructor(private readonly env: Env) {}

  /** The lines not over yet, the one going first. */
  lines(): readonly Line[] {
    return this.queue;
  }

  get busy(): boolean {
    return this.queue.length > 0;
  }

  /** A line of the operator's is going or waiting. */
  get operators(): boolean {
    return this.queue.some((l) => !l.auto);
  }

  /** What `text` would go out as, at the speed set, without sending it. */
  async plan(text: string, to: string): Promise<Plan> {
    const me = this.env.me();
    const c = await this.env.check(`js8-${this.env.speed()}`, text, { call: me.call, grid: me.grid, ...(to ? { to } : {}), identify: '1' });
    if (!c.ok) return { frames: [], replaced: false, error: c.error || 'the server couldn’t make it' };
    try {
      return { frames: JSON.parse(c.sent) as TxFrame[], replaced: c.kind.includes('replaced'), error: '' };
    } catch {
      return { frames: [], replaced: false, error: 'the server couldn’t make it' };
    }
  }

  /** Send a line: '' (it's going, or waiting its turn), or why not. */
  async send(text: string, to: string, auto?: { by: number }): Promise<string> {
    const no = () => this.env.problem() || (this.env.ready() ? '' : 'The transmitter isn’t ready (no radio, or not connected)');
    if (no()) return no();
    const speed = this.env.speed();
    const p = await this.plan(text, to);
    if (p.error) return p.error[0]!.toUpperCase() + p.error.slice(1);
    // (changed while the server was asked)
    if (no()) return no();
    const l: Line = { id: ++this.ids, to, said: text.trim().toUpperCase(), speed, frames: p.frames, sent: 0, auto: !!auto, ...(auto ? { by: auto.by } : {}), state: 'waiting', why: '' };
    // (the operator's before any that would go by themselves, but never into the middle of one)
    const at = auto ? -1 : this.queue.findIndex((x) => x.auto && x.state === 'waiting');
    this.queue = at < 0 ? [...this.queue, l] : [...this.queue.slice(0, at), l, ...this.queue.slice(at)];
    this.env.changed(l);
    this.tick();
    return '';
  }

  /** Stop: what's on the air now, and everything waiting. */
  halt(why = 'Stopped'): void {
    if (this.cur !== null) this.env.cancel(this.cur, true);
    this.cur = null;
    const q = this.queue;
    this.queue = [];
    this.at = null;
    this.note = '';
    for (const l of q) this.over(l, 'stopped', why);
  }

  /** Drop the lines that would go by themselves (their switch went off); one already going, stopped. */
  dropAuto(why: string): void {
    const head = this.queue[0];
    if (head?.auto && head.state === 'sending') this.stopHead(why);
    const gone = this.queue.filter((l) => l.auto);
    this.queue = this.queue.filter((l) => !l.auto);
    for (const l of gone) this.over(l, 'stopped', why);
  }

  /** The clock (ten times a second). */
  tick(): void {
    const now = this.env.now();
    const late = this.queue.filter((l) => l.state === 'waiting' && l.by !== undefined && now > l.by);
    if (late.length) {
      this.queue = this.queue.filter((l) => !late.includes(l));
      for (const l of late) this.over(l, 'stopped', 'Too late to answer');
    }
    const l = this.queue[0];
    if (!l) return;
    if (this.at && Math.abs(this.env.dialHz() - this.at.dialHz) > 1) return this.stopHead('Stopped: the receiver was retuned');
    if (this.cur !== null) return;
    const P = SPEEDS[l.speed].periodMs;
    // (whole periods only: one already begun is left)
    const slot = Math.ceil(Math.max(now, this.notBefore) / P) * P;
    if (now < slot - ASK_MS) return;
    const problem = this.env.problem() || (this.env.ready() ? '' : 'Stopped: the transmitter isn’t ready');
    if (problem) return this.stopHead(problem);
    this.at ??= { dialHz: this.env.dialHz(), audioHz: this.env.audioHz() };
    const f = l.frames[l.sent]!;
    const id = this.env.start(
      {
        encoder: `js8-${l.speed}`,
        dialHz: this.at.dialHz,
        receiverId: this.env.receiverId,
        audioHz: this.at.audioHz,
        slotMs: slot,
        text: f.frame,
        levelDb: this.env.levelDb(),
        source: this.env.source(),
        options: { kind: String(f.kind) },
      },
      (s) => this.state(id!, l, s, slot),
    );
    if (id === null) return this.stopHead('Stopped: not connected');
    this.cur = id;
  }

  private state(id: number, l: Line, s: DataTxState, slot: number): void {
    if (id !== this.cur) return;
    if (s.state === St.ON_AIR) {
      if (l.state !== 'sending' || this.asked !== id) {
        this.asked = id;
        this.waitingSince = 0;
        this.note = '';
        l.sent += 1;
        l.state = 'sending';
        this.env.changed(l);
      }
      return;
    }
    if (s.state === St.DONE) {
      this.cur = null;
      this.notBefore = slot + SPEEDS[l.speed].periodMs;
      if (l.sent >= l.frames.length) {
        this.queue = this.queue.filter((x) => x !== l);
        this.at = null;
        this.over(l, 'done', '');
      }
      return;
    }
    if (s.state === St.REFUSED && /already has|too late/.test(s.reason)) {
      // (another of the page's decoders transmitting: the next period, for a while)
      this.cur = null;
      this.notBefore = slot + 1;
      this.waitingSince ||= this.env.now();
      if (this.env.now() - this.waitingSince > WAIT_MS) return this.stopHead('Stopped: something else of this session’s is transmitting');
      this.note = 'Waiting: something else of this session’s is transmitting';
      this.env.changed(l);
      return;
    }
    if (s.state === St.REFUSED || s.state === St.FAILED || s.state === St.CANCELLED) {
      this.cur = null;
      this.stopHead(s.reason ? `Stopped: ${s.reason}` : 'Stopped');
    }
  }
  /** The transmission last counted as on the air. */
  private asked = 0;

  private stopHead(why: string): void {
    if (this.cur !== null) this.env.cancel(this.cur, true);
    this.cur = null;
    this.at = null;
    this.waitingSince = 0;
    this.note = '';
    const [l, ...rest] = this.queue;
    this.queue = rest;
    if (l) this.over(l, 'stopped', why);
  }

  private over(l: Line, state: 'done' | 'stopped', why: string): void {
    l.state = state;
    l.why = why;
    this.env.changed(l);
  }
}
