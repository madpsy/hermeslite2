// JS8's automatic answers: a heartbeat acknowledged with its report, a station's SNR?, GRID?, INFO?, STATUS? or
// HEARING? answered, a message (MSG) to us acknowledged. They key the transmitter by themselves, so: off until the
// operator turns them on, each time the page is loaded; off again after an hour, on another dial, or by Halt; nothing
// while the operator has been away longer than FT8's Tx watchdog allows; so many an hour, and a station's same question
// not again for a while; only on the operator's own Tx frequency, and not over a message coming in there.

import { hasHeartbeat, isCall, isHeartbeat, report, SPEEDS, type Msg, type Speed, type Station } from './js8';

/** On for so long, then off. */
export const ON_MS = 60 * 60_000;
/** At most so many answers an hour. */
export const PER_HOUR = 20;
/** The same question (or a heartbeat) of a station's isn't answered again for so long. */
export const AGAIN_MS = 5 * 60_000;
export const HB_AGAIN_MS = 15 * 60_000;
/** An answer that hasn't begun within so many periods isn't sent. */
const PERIODS = 4;

export interface Env {
  now(): number;
  me(): { call: string; grid: string };
  /** What INFO? and STATUS? are answered with ('': they aren't). */
  info(): string;
  status(): string;
  stations(): Iterable<Station>;
  speed(): Speed;
  dialHz(): number;
  /** How long since the operator's last key or click, and how long that may be, ms. */
  awayMs(): number;
  awayMaxMs(): number;
  /** Something is coming in on our Tx frequency, or the operator's own text is going. */
  busy(): boolean;
  send(text: string, to: string, by: number): Promise<string>;
  /** The answers not begun yet, dropped. */
  drop(why: string): void;
  changed(): void;
}

export interface AutoState {
  on: boolean;
  /** When it goes off, UTC ms. */
  untilMs: number;
  /** Answers in the last hour. */
  sent: number;
  /** Why it's on and not answering, or ''. */
  paused: string;
  /** Why it last went off by itself, or ''. */
  note: string;
}

/** The answer to a message, if it's one to answer: its text, without who it's to. */
export function answerTo(m: Msg, x: { me: string; grid: string; info: string; status: string; stations: Iterable<Station> }): string | null {
  // (certain, first-hand, and from a station that said who it is)
  if (m.tx || m.unsure || m.missed || m.relay || !m.sum || !isCall(m.from) || !x.me || m.from === x.me) return null;
  if (isHeartbeat(m)) return hasHeartbeat(m.speed) ? `HEARTBEAT SNR ${report(m.snr)}` : null;
  if (!m.toMe) return null;
  switch (m.cmd) {
    case 'SNR?':
    case '?':
      return `SNR ${report(m.snr)}`;
    case 'GRID?':
      return x.grid ? `GRID ${x.grid}` : null;
    case 'INFO?':
      return x.info ? `INFO ${x.info}` : null;
    case 'STATUS?':
      return x.status ? `STATUS ${x.status}` : null;
    case 'HEARING?': {
      const l = [...x.stations].filter((s) => s.call !== m.from && s.call !== x.me).sort((a, b) => b.lastMs - a.lastMs).slice(0, 4);
      return l.length ? `HEARING ${l.map((s) => s.call).join(' ')}` : null;
    }
    case 'MSG':
      return 'ACK';
    default:
      return null;
  }
}

export class Js8Auto {
  private st: AutoState = { on: false, untilMs: 0, sent: 0, paused: '', note: '' };
  private dial = 0;
  /** The answers sent: when. */
  private times: number[] = [];
  /** A station's question last answered: when. */
  private last = new Map<string, number>();
  /** One is being handed over. */
  private asking = false;
  private waiting: { to: string; text: string; key: string; by: number }[] = [];

  constructor(private readonly env: Env) {}

  get = (): AutoState => this.st;

  /** The operator's switch. */
  set(on: boolean): void {
    if (on === this.st.on) return;
    if (!on) return this.off('');
    this.dial = this.env.dialHz();
    this.put({ on: true, untilMs: this.env.now() + ON_MS, note: '', paused: '' });
  }

  /** Off, and nothing it had waiting sent; `note`: why, if not by the operator. */
  off(note: string): void {
    this.waiting = [];
    if (!this.st.on) return;
    this.put({ on: false, untilMs: 0, paused: '', note });
    this.env.drop(note || 'Automatic answers were turned off');
  }

  /** A message came. */
  message(m: Msg): void {
    if (!this.st.on || this.away()) return;
    const e = this.env;
    const me = e.me();
    const text = answerTo(m, { me: me.call, grid: me.grid, info: e.info(), status: e.status(), stations: e.stations() });
    if (!text) return;
    const hb = isHeartbeat(m);
    // (a heartbeat is answered at the speeds that have them)
    if (hb && !hasHeartbeat(e.speed())) return;
    const key = `${m.from}|${hb ? 'HB' : m.cmd}`;
    const now = e.now();
    if (now - (this.last.get(key) ?? -Infinity) < (hb ? HB_AGAIN_MS : AGAIN_MS) || this.waiting.some((w) => w.key === key)) return;
    this.waiting.push({ to: m.from, text, key, by: now + PERIODS * SPEEDS[e.speed()].periodMs });
  }

  private away = (): boolean => this.env.awayMs() > this.env.awayMaxMs();

  /** The clock (ten times a second). */
  tick(): void {
    if (!this.st.on) return;
    const e = this.env;
    const now = e.now();
    if (now >= this.st.untilMs) return this.off('Automatic answers went off after an hour');
    if (Math.abs(e.dialHz() - this.dial) > 1) return this.off('Automatic answers went off: the receiver was retuned');
    this.times = this.times.filter((t) => now - t < 3600_000);
    if (this.away()) {
      this.waiting = [];
      if (!this.st.paused) e.drop('The operator is away');
      return this.put({ sent: this.times.length, paused: `Nobody here for ${Math.round(e.awayMaxMs() / 60_000)} min: a key or click goes on` });
    }
    const full = this.times.length >= PER_HOUR;
    this.put({ sent: this.times.length, paused: full ? `${PER_HOUR} answers in the last hour: no more for now` : '' });
    this.waiting = this.waiting.filter((w) => now < w.by);
    if (full || !this.waiting.length || this.asking || e.busy()) return;
    // (the shortest first: more of them get theirs in time)
    const w = this.waiting.reduce((a, b) => (b.text.length < a.text.length ? b : a));
    this.waiting = this.waiting.filter((x) => x !== w);
    this.last.set(w.key, now);
    this.times.push(now);
    this.put({ sent: this.times.length });
    this.asking = true;
    void e.send(w.text, w.to, w.by).then((why) => {
      this.asking = false;
      if (why) this.off(`Automatic answers went off: ${why}`);
    });
  }

  private put(p: Partial<AutoState>): void {
    const n = { ...this.st, ...p };
    if ((Object.keys(n) as (keyof AutoState)[]).every((k) => n[k] === this.st[k])) return;
    this.st = n;
    this.env.changed();
  }
}
