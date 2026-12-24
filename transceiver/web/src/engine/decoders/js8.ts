// A receiver's JS8 decoder: its audio (to 12 kHz) to JS8Call's receiver (js8pool.ts, WebAssembly in a worker), what
// comes of it kept for its window (engine/js8.ts's Inbox: who's heard, each frequency's text, the messages), and the
// stations heard spotted to PSK Reporter (the server sends them). Sending is js8tx.ts's queue on the server's encoder,
// a frame a period; the automatic answers, off until they're turned on, js8auto.ts's. It all goes on with this
// receiver's window closed.

import { Decimate4, mono } from './decimate';
import * as pool from './js8pool';
import { serverNow } from '../clock';
import * as datatx from '../datatx';
import * as reporting from '../reporting';
import * as J from '../js8';
import { Js8Tx, type Line, type Plan } from '../js8tx';
import { Js8Auto, type AutoState } from '../js8auto';
import type { Js8Opts, Js8Spec } from './spec';
import * as LB from '../logbook';
import { adifBand } from '../qsolog';

/** A contact for the log dialog. */
export interface Js8LogAsk {
  call: string;
  grid: string;
  freqHz: number;
  timeOn: number;
  timeOff: number;
  sent: string;
  rcvd: string;
  myCall: string;
  myGrid: string;
  comment: string;
}

export interface Js8State {
  status: 'loading' | 'ready' | 'error';
  error?: string;
  /** A speed's decoder is being got ready; the computer is too slow for the speeds chosen. */
  making: boolean;
  behind: boolean;
  msgs: J.Msg[];
  /** The stations heard, the last heard first; each frequency's text, by frequency. */
  stations: J.Station[];
  rows: J.Row[];
  /** The lines going out or waiting, and what's holding them up. */
  lines: readonly Line[];
  note: string;
  auto: AutoState;
}

/** What it sends as, and what answers itself: the page's. */
export interface Js8Env {
  source(): string;
  levelDb(): number;
  me(): { call: string; grid: string };
  info(): string;
  status(): string;
  /** Why it can't transmit just now for the receiver's part ('': it can). */
  problem(): string;
  awayMs(): number;
  awayMaxMs(): number;
}

/** A retune by more than this is another band's (as FT8's). */
const SAME_HZ = 30;

/** A JS8 contact's ADIF fields. */
export function logFields(q: Js8LogAsk): Record<string, string> {
  const t = (ms: number) => new Date(ms).toISOString();
  const [on, off] = [t(q.timeOn), t(q.timeOff || q.timeOn)];
  const f: Record<string, string> = {
    CALL: q.call,
    GRIDSQUARE: q.grid,
    MODE: 'MFSK',
    SUBMODE: 'JS8',
    RST_SENT: q.sent,
    RST_RCVD: q.rcvd,
    QSO_DATE: on.slice(0, 10).replace(/-/g, ''),
    TIME_ON: on.slice(11, 19).replace(/:/g, ''),
    QSO_DATE_OFF: off.slice(0, 10).replace(/-/g, ''),
    TIME_OFF: off.slice(11, 19).replace(/:/g, ''),
    FREQ: q.freqHz > 0 ? (q.freqHz / 1e6).toFixed(6) : '',
    BAND: adifBand(q.freqHz),
    STATION_CALLSIGN: q.myCall,
    MY_GRIDSQUARE: q.myGrid,
    COMMENT: q.comment,
  };
  for (const k of Object.keys(f)) if (!f[k]) delete f[k];
  return f;
}

let keys = 0;

export class Js8Instance {
  private spec: Js8Spec;
  private readonly dec = new Decimate4();
  private readonly key = `js8${++keys}`;
  private readonly inbox = new J.Inbox();
  private dial: number;
  private readonly subs = new Set<() => void>();
  private readonly audio = new Set<(x: Float32Array, utcMs: number) => void>();
  private readonly told = new Set<(m: J.Msg) => void>();
  private readonly offPool: () => void;
  private readonly timer: ReturnType<typeof setInterval>;
  private stopped = false;
  private lookedMs = 0;
  private readonly tx: Js8Tx;
  readonly auto: Js8Auto;
  /** Each line's message, by the line's id. */
  private readonly lineMsg = new Map<number, number>();
  private spotted = new Set<number>();
  private st: Js8State;

  constructor(
    readonly rx: number,
    spec: Js8Spec,
    private readonly dialNow: () => number,
    private readonly env: Js8Env,
    private readonly psk: () => boolean = () => true,
  ) {
    this.spec = spec;
    this.dial = dialNow();
    this.tx = new Js8Tx({
      now: () => serverNow(),
      ready: datatx.ready,
      start: datatx.start,
      cancel: datatx.cancel,
      check: datatx.check,
      me: env.me,
      receiverId: rx,
      dialHz: () => this.dialNow(),
      audioHz: () => this.spec.opts.txHz,
      speed: () => this.spec.opts.speed,
      levelDb: env.levelDb,
      source: env.source,
      problem: env.problem,
      changed: (l) => this.line(l),
    });
    this.auto = new Js8Auto({
      now: () => serverNow(),
      me: env.me,
      info: env.info,
      status: env.status,
      stations: () => this.inbox.stations.values(),
      speed: () => this.spec.opts.speed,
      dialHz: () => this.dialNow(),
      awayMs: env.awayMs,
      awayMaxMs: env.awayMaxMs,
      busy: () => this.tx.busy || this.onMine() !== null,
      send: (text, to, by) => this.tx.send(text, to, { by }),
      drop: (why) => this.tx.dropAuto(why),
      changed: () => this.put({ auto: this.auto.get() }),
    });
    this.st = { status: 'loading', making: false, behind: false, msgs: [], stations: [], rows: [], lines: [], note: '', auto: this.auto.get() };
    pool.open(this.key, J.setOf(spec.opts.listen), env.me(), (m) => this.take(m));
    this.offPool = pool.onPoolState(() => this.poolChanged());
    this.poolChanged();
    this.timer = setInterval(() => this.tick(), 100);
  }

  // ---- receiving ----

  feed(data: Float32Array, channels: number, utcMs: number, discontinuity: boolean): void {
    if (this.stopped) return;
    if (discontinuity) this.dec.reset();
    const x = this.dec.process(mono(data, channels));
    // (when its first sample was at the antenna: the filter's delay out)
    const at = (Number.isFinite(utcMs) ? utcMs : serverNow() - (x.length * 1000) / 12000) - (this.dec.delay * 1000) / 12000;
    const d = this.dialNow();
    if (Math.abs(d - this.dial) > SAME_HZ) this.retuned(d);
    pool.audio(this.key, at, Math.round(this.dial), x);
    for (const f of this.audio) f(x, at);
  }

  private retuned(d: number): void {
    this.dial = d;
    this.inbox.retuned();
    this.relist();
  }

  private take(m: pool.FromRx): void {
    // (heard before a retune: nobody's on the new dial)
    if (this.stopped || Math.abs(m.dial - this.dial) > SAME_HZ) return;
    // (our own signal, heard on another receiver while we send: we aren't a station heard)
    const me = this.me().call;
    const others = <T extends { call: string }>(l: T[]) => l.filter((c) => c.call !== me);
    const got = this.inbox.take({ ...m.news, calls: others(m.news.calls) }, m.dial);
    const spots = others(m.news.spots);
    if (this.psk() && spots.length) this.spots(spots, m.dial);
    // (first: whether somebody's sending where we do goes by the rows)
    this.relist();
    for (const x of got) {
      this.auto.message(x);
      for (const f of this.told) f(x);
    }
  }

  /** Spots to the server. It takes a period once, and here one's come in several decodes and at several speeds: each
   * lot goes as its period and some ms, never the same twice. */
  private spots(l: J.News['spots'], dialHz: number): void {
    for (const utc of new Set(l.map((s) => s.utc))) {
      let periodMs = utc;
      while (this.spotted.has(periodMs)) periodMs++;
      this.spotted.add(periodMs);
      const ft = l.filter((s) => s.utc === utc).map((s) => ({ snr: s.snr, dt: 0, freq: s.freq, message: `${s.call}:${s.grid ? ` ${s.grid}` : ''}`, lowConfidence: false }));
      reporting.cycle({ mode: 'JS8', receiverId: this.rx, dialHz, periodMs, ft, wspr: [], psk: true, wsprnet: false });
    }
    if (this.spotted.size > 2000) this.spotted = new Set([...this.spotted].slice(-1000));
  }

  private relist(): void {
    this.put({
      msgs: this.inbox.msgs,
      stations: [...this.inbox.stations.values()].reverse(),
      rows: [...this.inbox.rows.values()].sort((a, b) => a.freq - b.freq),
    });
  }

  /** This station: its callsign and locator. */
  me(): { call: string; grid: string } {
    return this.env.me();
  }

  /** What's coming in where we'd send, if anything: its text, or null. */
  onMine(): J.Row | null {
    const { txHz, speed } = this.spec.opts;
    const now = serverNow();
    const width = J.SPEEDS[speed].widthHz;
    // (still being sent: its last frame hasn't come, and one came within two of its periods)
    return this.st.rows.find((r) => !r.end && Math.abs(r.freq - txHz) < width && now - r.utc < 2.5 * PERIOD[r.speed as keyof typeof PERIOD]) ?? null;
  }

  // ---- sending ----

  plan(text: string, to: string): Promise<Plan> {
    return this.tx.plan(text, to);
  }

  /** Send a line to `to` ('': to nobody by name): '' or why not. */
  send(text: string, to: string): Promise<string> {
    return this.tx.send(text, to);
  }

  /** Stop at once: what's on the air, all that's waiting, and the automatic answers. */
  halt(): void {
    this.auto.off('Automatic answers went off: you stopped the transmitter');
    this.tx.halt();
  }

  private line(l: Line): void {
    const tx = { sent: l.sent, frames: l.frames.length, auto: l.auto, state: l.state, why: l.why };
    const id = this.lineMsg.get(l.id);
    if (id === undefined) {
      const me = this.env.me();
      const m = this.inbox.sent({
        speed: l.speed,
        freq: this.spec.opts.txHz,
        dialHz: this.dialNow(),
        atMs: serverNow(),
        snr: 0,
        from: me.call,
        to: l.to,
        cmd: '',
        num: '',
        text: l.said,
        grid: '',
        toMe: false,
        sum: true,
        unsure: false,
        relay: '',
        missed: 0,
        cut: false,
        tx,
      });
      this.lineMsg.set(l.id, m.id);
    } else {
      this.inbox.update(id, { tx, ...(l.state === 'sending' && l.sent === 1 ? { atMs: serverNow() } : {}) });
      if (l.state === 'done' || l.state === 'stopped') this.lineMsg.delete(l.id);
    }
    this.put({ msgs: this.inbox.msgs, lines: [...this.tx.lines()], note: this.tx.note });
  }

  private tick(): void {
    pool.station(this.key, this.env.me());
    this.tx.tick();
    this.auto.tick();
    const now = serverNow();
    if (now - this.lookedMs >= 1000) {
      this.lookedMs = now;
      const cut = this.inbox.tick(now, this.env.me().call, Math.round(this.dial));
      for (const m of cut) for (const f of this.told) f(m);
      if (cut.length) this.relist();
    }
    if (this.tx.note !== this.st.note || this.tx.lines().length !== this.st.lines.length) this.put({ lines: [...this.tx.lines()], note: this.tx.note });
  }

  // ---- the log ----

  /** The contact with `call`, as the log dialog begins it: from the first message between us to the last. */
  qso(call: string): Js8LogAsk {
    const talk = this.st.msgs.filter((m) => J.inTalk(m, call) && (m.toMe || (m.tx && m.tx.sent > 0)));
    const s = this.inbox.stations.get(call);
    const me = this.env.me();
    // (the reports as they went and came; else as each was heard)
    const said = [...talk].reverse().flatMap((m) => (m.tx ? (/SNR ([+-]\d\d)/.exec(m.text)?.[1] ?? []) : []))[0];
    return {
      call,
      grid: s?.grid ?? '',
      freqHz: Math.round((talk.at(-1)?.dialHz ?? this.dialNow()) + this.spec.opts.txHz),
      timeOn: talk[0]?.atMs ?? serverNow(),
      timeOff: talk.at(-1)?.atMs ?? serverNow(),
      sent: said ?? (s ? J.report(s.snr) : ''),
      rcvd: s?.hearsMe ? J.report(s.hearsMe.snr) : '',
      myCall: me.call,
      myGrid: me.grid,
      comment: '',
    };
  }

  log(q: Js8LogAsk): Promise<boolean> {
    return LB.logQso(logFields(q));
  }

  // ---- the rest ----

  setSpec(spec: Js8Spec): void {
    this.spec = spec;
    pool.listen(this.key, J.setOf(spec.opts.listen));
    this.put({});
  }

  get opts(): Js8Opts {
    return this.spec.opts;
  }

  clear(): void {
    this.inbox.clear();
    this.relist();
  }

  stop(): void {
    this.auto.off('');
    this.tx.halt();
    this.stopped = true;
    clearInterval(this.timer);
    this.offPool();
    pool.close(this.key);
    this.subs.clear();
    this.audio.clear();
    this.told.clear();
  }

  /** Each message as it comes whole. */
  onMessage(fn: (m: J.Msg) => void): () => void {
    this.told.add(fn);
    return () => this.told.delete(fn);
  }

  onAudio(fn: (x: Float32Array, utcMs: number) => void): () => void {
    this.audio.add(fn);
    return () => this.audio.delete(fn);
  }

  subscribe = (fn: () => void): (() => void) => {
    this.subs.add(fn);
    return () => this.subs.delete(fn);
  };

  get = (): Js8State => this.st;

  private poolChanged(): void {
    const s = pool.poolState();
    const status = s.state === 'error' ? 'error' : s.state === 'ready' ? 'ready' : 'loading';
    this.put({ status, ...(s.error ? { error: s.error } : {}), making: s.making, behind: pool.behind(this.key) });
  }

  private put(p: Partial<Js8State>): void {
    this.st = { ...this.st, ...p };
    for (const f of this.subs) f();
  }
}

/** A row's speed letter's period, ms. */
const PERIOD = { N: 15_000, F: 10_000, T: 6_000, S: 30_000, U: 4_000 };
