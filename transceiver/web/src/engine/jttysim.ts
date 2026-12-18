// A model of the server's JTTY transmitter (crates/jtty/src/tx.rs and server/src/data.rs) for the Tx box's tests:
// requests queued and played in real time at 48 kHz, frames of 59 symbols, the engine pulling ahead of the air by
// a lag, an unfinished word (or the last of a slice of live typing) held back to the next request or sent when the
// queue runs dry, the filler never held, end() flushing what's held as the message's end, ten seconds dry ending
// it, DataTxState every tick (sent characters by whole frames past the air, pending, queued samples, text frames),
// Done once the audio has gone (everything taken counted sent), Cancelled at once. Commands arrive a step late, as
// over the websocket. Only tests use it.

import * as J from './jtty';
import { JttyLive, type Env, type OverState, type Transport } from './jttylive';

export const RATE = 48_000;
export const SPF = J.SAMPLES_PER_FRAME;
/** The audio between the transmitter and the air (the engine's FIFO and the radio's). */
export const LAG = 9_600;
/** The engine's lead before the first frame (DATA_LEAD). */
export const LEAD_MS = 210;
const DRY_SAMPLES = 10 * RATE;

/** Frames a request's text takes (five characters a frame, as TEXT5; a call or a number may pack tighter, never
 * looser, which doesn't matter here). */
export function framesOf(text: string): number {
  const n = text.replace(/\s+/g, ' ').trim().length;
  return n ? Math.ceil(n / 5) : 0;
}

interface Req {
  text: string;
  frames: number;
  /** First sample (in `out`), when it started playing; and its samples. */
  start: number | null;
  samples: number;
}

/** One over on the model server. */
export class SimOver {
  reqs: Req[] = [];
  carry = '';
  ended = false;
  /** The transmitter ran out after the end (it has stopped pulling). */
  drained = false;
  cancelled = false;
  cancelSent = false;
  /** Refused or failed: over, with this error. */
  error = '';
  done = false;
  /** Requests refused (the page said why; one not the last can't be reopened, as in WSJT-X). */
  refused: string[] = [];
  /** The text the page took out of the box when it heard this over had ended. */
  pageText: string | null = null;
  /** Requests that came after the end (the page must never send one: its text would be lost). */
  late = 0;
  /** The longest the transmitter has gone without anything to play since it last had something, samples. */
  longestDry = 0;
  rejected = '';
  out = 0;
  dry = 0;
  /** Everything taken, in order (as `sent` in DataTxState). */
  taken = '';
  /** The text queued for the air, in order: what receivers get. */
  queuedText = '';
  onAirAt: number;
  endedAt: number | null = null;
  /** The last word of each half-word request a pause sent (a later key can only continue it as a new word). */
  splitOk = new Set<string>();
  finishedAt: number | null = null;

  constructor(readonly startedAt: number) {
    this.onAirAt = startedAt + LEAD_MS;
  }

  private air(): number {
    return Math.max(0, this.out - LAG);
  }

  /** execute_jtty_tx, as Tx::push does it. */
  push(text: string, final: boolean): void {
    if (this.ended) {
      this.rejected = 'the transmission is ending';
      this.late++;
      return;
    }
    this.taken += text;
    const whole = this.carry + text;
    if (!/\s$/.test(whole) && !J.isFiller(text)) this.splitOk.add(whole.trim().split(/\s+/).at(-1)!);
    const hold = !final && !J.isFiller(text);
    if (!J.trimmed(whole)) {
      this.carry = hold ? whole : '';
      return;
    }
    this.dry = 0;
    const unfinished = !/\s$/.test(whole);
    if (hold && unfinished) {
      // (held from the last word; all of it if it's one word)
      const cut = whole.lastIndexOf(' ');
      if (cut > 0 && J.trimmed(whole.slice(0, cut))) {
        this.queue(whole.slice(0, cut + 1));
        this.carry = whole.slice(cut + 1);
      } else this.carry = whole;
      return;
    }
    this.carry = '';
    this.queue(whole);
  }

  private queue(text: string): void {
    const frames = J.isFiller(text) ? 1 : Math.max(1, framesOf(text));
    this.reqs.push({ text, frames, start: null, samples: frames * SPF });
    this.queuedText += text;
  }

  end(): void {
    if (!this.ended && J.trimmed(this.carry)) {
      const c = this.carry;
      this.carry = '';
      this.queue(c);
    }
    this.ended = true;
  }

  /** The engine pulls `n` samples (real time). */
  pull(n: number, now: number): void {
    if (this.cancelled || this.error || this.drained || now < this.onAirAt) return;
    let left = n;
    while (left > 0) {
      const r = this.reqs.find((q) => q.start === null || this.out < q.start + q.samples);
      if (r) {
        r.start ??= this.out;
        const k = Math.min(left, r.start + r.samples - this.out);
        this.out += k;
        left -= k;
        continue;
      }
      if (this.ended) {
        this.drained = true;
        break;
      }
      if (J.trimmed(this.carry)) {
        // (dry with text held back: it goes now)
        const c = this.carry;
        this.carry = '';
        this.queue(c);
        continue;
      }
      this.out += left;
      this.dry += left;
      left = 0;
      this.longestDry = Math.max(this.longestDry, this.dry);
      if (this.dry >= DRY_SAMPLES) this.end();
    }
  }

  /** The audio has all gone: the transmitter keys off (Done). */
  tick(now: number): void {
    if (this.drained && !this.done && !this.cancelled) {
      this.finishedAt ??= now + (LAG / RATE) * 1000;
      if (now >= this.finishedAt) this.done = true;
    }
  }

  private sentChars(): number {
    if (this.done) return this.taken.length;
    // (each queued request's share by its whole frames past the air; what's held isn't sent)
    const air = this.air();
    let n = 0;
    let taken = 0;
    for (const r of this.reqs) {
      taken += r.text.length;
      if (r.start === null) continue;
      const f = Math.min(r.frames, Math.floor(Math.max(0, air - r.start) / SPF));
      n += Math.round((r.text.length * f) / r.frames);
    }
    // (the carry's characters were taken before the queued text that follows them; count in taken order)
    return Math.min(n, this.taken.length);
  }

  private queued(): number {
    let n = 0;
    for (const r of this.reqs) n += r.start === null ? r.samples : Math.max(0, r.start + r.samples - this.out);
    return n;
  }

  private textFrames(): [number, number] {
    const air = this.air();
    let sent = 0;
    let total = 0;
    for (const r of this.reqs) {
      if (J.isFiller(r.text)) continue;
      total += r.frames;
      if (this.done) sent += r.frames;
      else if (r.start !== null) sent += Math.min(r.frames, Math.floor(Math.max(0, air - r.start) / SPF));
    }
    return [sent, total];
  }

  state(now: number): OverState {
    const sent = this.sentChars();
    const [framesSent, frames] = this.textFrames();
    if (this.error) {
      return { finished: true, onAir: false, error: this.error, sentChars: 0, pending: 0, queued: 0, framesSent: 0, frames: 0, rejected: '', sent: '' };
    }
    const s: OverState = {
      finished: this.done || this.cancelled,
      onAir: !this.done && !this.cancelled && now >= this.onAirAt,
      error: '',
      sentChars: sent,
      pending: this.taken.length - sent,
      queued: this.done || this.cancelled ? 0 : this.queued(),
      framesSent,
      frames,
      rejected: this.rejected,
      sent: this.taken,
    };
    // (said once, as the server does)
    this.rejected = '';
    return s;
  }
}

export interface SimLog {
  t: number;
  op: 'start' | 'append' | 'end' | 'cancel' | 'refused';
  text?: string;
  final?: boolean;
  /** The server refused it (it never went: no break in the filler on the air). */
  refused?: boolean;
}

/** The Tx box on the model server, on a simulated clock (ms). */
export class Sim {
  now = 0;
  over: SimOver | null = null;
  overs: SimOver[] = [];
  log: SimLog[] = [];
  said: string[] = [];
  logged: { call: string; sent: string; rcvd: string }[] = [];
  serial = 1;
  /** Requests the server refuses: a predicate on the text (to test refusals). */
  refuse: (text: string) => boolean = () => false;
  private inbox: (() => void)[] = [];
  /** Tx frequency changes the server heard. */
  freqs: number[] = [];
  private timers: { fn: () => void; at: number; id: number }[] = [];
  private tid = 0;
  private lastTick = 0;
  readonly live: JttyLive;
  readonly sets = J.defaultMacroSets();
  setName = 'Run';
  /** After a finished over has told the page, it's gone. */
  private told = false;

  /** The link: the server's state every `statusMs`, commands arriving `cmdDelayMs` late. */
  private statusMs: number;
  private cmdDelayMs: number;
  private due: { at: number; f: () => void }[] = [];

  constructor(opts: { prefix?: boolean; set?: string; statusMs?: number; cmdDelayMs?: number } = {}) {
    if (opts.set) this.setName = opts.set;
    this.statusMs = opts.statusMs ?? 100;
    this.cmdDelayMs = opts.cmdDelayMs ?? 0;
    const t: Transport = {
      start: (text, final) => {
        if (this.over && !this.over.done && !this.over.cancelled && !this.over.error) {
          this.log.push({ t: this.now, op: 'refused', text });
          return 'busy';
        }
        const e: SimLog = { t: this.now, op: 'start', text, final };
        this.log.push(e);
        const o = new SimOver(this.now);
        this.over = o;
        this.overs.push(o);
        this.told = false;
        this.inbox.push(() => this.take(o, text, final, e));
        return null;
      },
      append: (text, final, end) => {
        const o = this.over;
        // (after its cancel: the server drops it with the over)
        if (o?.cancelSent && text) o.late++;
        const e: SimLog = { t: this.now, op: end && !text ? 'end' : 'append', text, final };
        this.log.push(e);
        if (!o) return;
        this.inbox.push(() => {
          if (text) this.take(o, text, final, e);
          if (end) {
            o.end();
            o.endedAt ??= this.now;
          }
        });
      },
      cancel: () => {
        this.log.push({ t: this.now, op: 'cancel' });
        const o = this.over;
        if (o) o.cancelSent = true;
        if (o) this.inbox.push(() => (o.cancelled = true));
      },
      frequency: (hz) => this.inbox.push(() => this.freqs.push(hz)),
    };
    const env: Env = {
      myCall: () => 'M9PSY',
      myGrid: () => 'IO86',
      profile: () => 'none',
      exchange: () => '',
      serial: () => this.serial,
      setSerial: (n) => (this.serial = n),
      set: () => this.sets.find((s) => s.name === this.setName)!,
      prefixOn: () => opts.prefix ?? false,
      say: (m) => {
        this.said.push(m);
        if (/^PTT dropped/.test(m)) {
          // (the filler run the page had sent when it dropped PTT)
          let run = 0;
          for (let k = this.log.length - 1; k >= 0; k--) {
            const e = this.log[k]!;
            if (e.refused) continue;
            if (!J.isFiller(e.text ?? '')) break;
            run++;
            if (e.op === 'start') break;
          }
          this.dropRuns.push(run);
        }
      },
      log: (q) => this.logged.push(q),
      now: () => this.now,
      setTimer: (fn, ms) => (this.timers.push({ fn, at: this.now + ms, id: ++this.tid }), this.tid),
      clearTimer: (id) => {
        const i = this.timers.findIndex((x) => x.id === id);
        if (i >= 0) this.timers.splice(i, 1);
      },
    };
    this.live = new JttyLive(t, env, (text, done) => done(framesOf(text)));
  }

  /** The filler frames the page had sent in a row each time it dropped PTT for the filler. */
  dropRuns: number[] = [];
  /** When the page last heard of a refusal. */
  refusalToldAt = -1e9;
  /** When the server last refused a request. */
  refusedAt = -1e9;

  /** Requests the server loses without a word (nothing should hang on one). */
  lose: (text: string) => boolean = () => false;

  private take(o: SimOver, text: string, final: boolean, e: SimLog): void {
    if (this.lose(text)) return;
    if (this.refuse(text)) {
      e.refused = true;
      if (e.op === 'start') {
        // (as the server: a start whose text it won't take is refused whole, the over over)
        o.error = 'refused';
        return;
      }
      this.refusedAt = this.now;
      o.refused.push(text);
      o.rejected = 'JTTY text not sent: refused';
      return;
    }
    o.push(text, final);
  }

  /** The clock on by `ms`, in 20 ms steps: commands arrive, the engine pulls, timers fire, the server tells (100 ms). */
  run(ms: number): void {
    const end = this.now + ms;
    while (this.now < end) {
      this.now += 20;
      // (commands in order, each `cmdDelayMs` after it was sent)
      for (const f of this.inbox) this.due.push({ at: this.now + this.cmdDelayMs - 20, f });
      this.inbox = [];
      while (this.due.length && this.due[0]!.at <= this.now) this.due.shift()!.f();
      const o = this.over;
      if (o) {
        o.pull((RATE * 20) / 1000, this.now);
        o.tick(this.now);
      }
      for (const x of this.timers.filter((x) => x.at <= this.now)) {
        const i = this.timers.indexOf(x);
        if (i < 0) continue;
        this.timers.splice(i, 1);
        x.fn();
      }
      if (o && !this.told && this.now - this.lastTick >= this.statusMs) {
        this.lastTick = this.now;
        const s = o.state(this.now);
        if (s.rejected) this.refusalToldAt = this.now;
        if (s.finished) this.told = true;
        this.live.over(s);
        if (s.finished && (o.done || o.error)) o.pageText = this.live.overText;
      }
    }
  }

  /** Keys typed into the box, `gapMs` apart (the clock running between). */
  type(text: string, gapMs = 150): void {
    for (const ch of text) {
      this.live.appendText(ch);
      this.run(gapMs);
    }
  }

  /** Text pasted (or typed faster than a step). */
  paste(text: string): void {
    this.live.appendText(text);
  }

  /** Runs until no over is on (Done or Cancelled told to the page), at most `ms`. */
  settle(ms = 120_000): void {
    const end = this.now + ms;
    while (this.now < end && (this.live.get().phase !== 'idle' || (this.over && !this.told && !this.over.done && !this.over.cancelled))) this.run(100);
  }

  /** What receivers get of over `i`: its text with the filler out, spaces as one. */
  heard(i = this.overs.length - 1): string {
    return norm(J.stripFiller(this.overs[i]?.queuedText ?? ''));
  }

  /** Filler frames queued in over `i`. */
  fillers(i = this.overs.length - 1): number {
    return (this.overs[i]?.reqs ?? []).filter((r) => J.isFiller(r.text)).length;
  }

  /** How long over `i` was on the air, ms (from its first frame to keying off). */
  duration(i = this.overs.length - 1): number {
    const o = this.overs[i]!;
    return (o.finishedAt ?? this.now) - o.onAirAt;
  }
}

/** Spaces as one, trimmed. */
export function norm(t: string): string {
  return t.replace(/\s+/g, ' ').trim();
}

/** A frame's length, ms. */
export const FRAME_MS = (SPF / RATE) * 1000;
