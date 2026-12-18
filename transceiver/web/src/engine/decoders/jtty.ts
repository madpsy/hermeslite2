// A receiver's JTTY decoder: its audio (to 12 kHz) read by WSJT-X's JTTY receiver (jttypool.ts, WebAssembly in a
// worker), each message's updates folded into it as WSJT-X's result controller does (JttyReceiveResultController):
// its filler taken out for display, the QSO frequency pane's once within the Rx frequency's tolerance (and kept
// there however it drifts), and a message ended complete spotted to PSK Reporter by WSJT-X's rule (the server
// sends it). A retune or a new Rx frequency or tolerance ends the reception and starts another (the decoder takes
// them when it's made). Our sending is the Tx box (engine/jttylive.ts) on the server's encoder (engine/datatx.ts,
// streamed): the box goes on with this receiver's window closed.

import { Decimate4, mono } from './decimate';
import * as pool from './jttypool';
import * as datatx from '../datatx';
import * as reporting from '../reporting';
import * as J from '../jtty';
import { JttyLive, type Env } from '../jttylive';
import type { DataTxState } from '../../wire/gen/control_pb';
import { DataTxState_State as St } from '../../wire/gen/control_pb';
import type { JttyOpts, JttySpec } from './spec';
import * as LB from '../logbook';
import { adifBand } from '../qsolog';

export interface JttyMsg {
  /** The reception's and the decoder's id: "gen:id". */
  key: string;
  /** The receiver's dial when it was heard, Hz. */
  dialHz: number;
  /** Its first frame's start, UTC ms. */
  startMs: number;
  /** Tone 0 of its latest frame, Hz in the audio. */
  freq: number;
  snr: number;
  state: pool.JttyUpdate['state'];
  /** As shown: its filler out. */
  text: string;
  /** In the QSO frequency pane. */
  qso: boolean;
  /** Ours: an over we sent (WSJT-X's Tx line in the QSO frequency pane), its frequency the Tx frequency. */
  tx?: boolean;
}

/** A QSO %L logged, for the log dialog (WSJT-X's Log QSO). */
export interface JttyLogAsk {
  call: string;
  grid: string;
  /** The transmitted frequency (dial + Tx), Hz. */
  freqHz: number;
  timeOn: number;
  timeOff: number;
  /** The exchanges as logged ("599 " in front but for Field Day). */
  sent: string;
  rcvd: string;
  profile: J.Profile;
  myCall: string;
  myGrid: string;
  comment: string;
}

export interface JttyState {
  status: 'loading' | 'ready' | 'error';
  error?: string;
  /** Every message heard, by start (the oldest first). */
  msgs: JttyMsg[];
  /** QSOs waiting for the log dialog, the oldest first. */
  logAsks: JttyLogAsk[];
}

/** A JTTY QSO's ADIF fields as WSJT-X writes them (logbook/AdifQso.cpp): MFSK / JTTY; 599 as the reports when the
 * exchanges carry it; a two-word exchange ending in a serial as STX / SRX, Field Day's received as its class and
 * section (and the contest's id), RTTY Roundup's received state, any other as STX_STRING / SRX_STRING. */
export function logFields(q: JttyLogAsk): Record<string, string> {
  const t = (ms: number) => new Date(ms).toISOString();
  const on = t(q.timeOn);
  const off = t(q.timeOff || q.timeOn);
  const f: Record<string, string> = {
    CALL: q.call,
    GRIDSQUARE: q.grid,
    MODE: 'MFSK',
    SUBMODE: 'JTTY',
    RST_SENT: q.sent.startsWith('599 ') ? '599' : '',
    RST_RCVD: q.rcvd.startsWith('599 ') ? '599' : '',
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
  const serial = (w: string) => /^\d+$/.test(w) && Number(w) > 0;
  const xs = q.sent.split(' ').filter(Boolean);
  if (xs.length > 1) {
    if (xs.length === 2 && serial(xs[1]!)) f.STX = xs[1]!;
    else if (xs.length === 2 && serial(xs[0]!) && xs[0]!.length > 3) f.STX = xs[0]!.slice(2);
    else f.STX_STRING = q.sent;
  }
  const xr = q.rcvd.split(' ').filter(Boolean);
  if (xr.length > 1) {
    if (xr.length === 2 && serial(xr[1]!)) f.SRX = xr[1]!;
    else if (xr.length === 2 && serial(xr[0]!) && xr[0]!.length > 3) f.SRX = xr[0]!.slice(2);
    else if (xr.length === 2 && q.profile === 'fd') Object.assign(f, { CONTEST_ID: 'ARRL-FIELD-DAY', SRX_STRING: q.rcvd, CLASS: xr[0]!, ARRL_SECT: xr[1]! });
    else if (xr.length === 2 && q.profile === 'rtty') f.STATE = xr[1]!;
    else f.SRX_STRING = q.rcvd;
  }
  for (const k of Object.keys(f)) if (!f[k]) delete f[k];
  return f;
}

/** A retune by more than this ends the reception. */
const SAME_HZ = 30;
const MAX_MSGS = 1000;
/** A new Rx frequency or tolerance waits this long for the next (a spin box held) before the reception restarts. */
const RESTART_MS = 700;

export interface JttyEnv {
  source: () => string;
  levelDb: () => number;
  /** The box's own context (call, locator, profile, exchange, serial, macro set, prefix). */
  box: Omit<Env, 'now' | 'setTimer' | 'clearTimer' | 'log'>;
}

let keys = 0;

export class JttyInstance {
  private spec: JttySpec;
  private dec = new Decimate4();
  private dial: number;
  private gen = 0;
  private f0: number;
  private ftol: number;
  private restart: ReturnType<typeof setTimeout> | null = null;
  private readonly key = `jtty${++keys}`;
  /** Each reception's first sample, UTC ms. */
  private anchors = new Map<number, number>();
  private known = new Map<string, JttyMsg>();
  private st: JttyState = { status: 'loading', msgs: [], logAsks: [] };
  private subs = new Set<() => void>();
  private audio = new Set<(x: Float32Array, utcMs: number) => void>();
  private offPool: () => void;
  private stopped = false;
  private txId: number | null = null;
  readonly live: JttyLive;

  constructor(
    readonly rx: number,
    spec: JttySpec,
    private readonly dialNow: () => number,
    private readonly env: JttyEnv,
    private readonly psk: () => boolean = () => true,
  ) {
    this.spec = spec;
    this.dial = dialNow();
    this.f0 = spec.opts.rxHz;
    this.ftol = spec.opts.ftol;
    pool.open(this.key, (m) => this.take(m));
    this.offPool = pool.onPoolState(() => this.poolChanged());
    this.poolChanged();
    this.live = new JttyLive(
      {
        start: (text, final) => this.start(text, final),
        append: (text, final, end) => {
          if (this.txId !== null) datatx.append(this.txId, text, end, final);
        },
        cancel: () => {
          if (this.txId !== null) datatx.cancel(this.txId, true);
        },
        frequency: (hz) => {
          if (this.txId !== null) datatx.append(this.txId, '', false, false, hz);
        },
      },
      {
        ...env.box,
        log: (q) => this.logAsk(q),
        now: () => Date.now(),
        setTimer: (fn, ms) => setTimeout(fn, ms),
        clearTimer: (t) => clearTimeout(t as ReturnType<typeof setTimeout>),
      },
      (text, done) => {
        void datatx.check('jtty', text, this.options()).then((c) => {
          const n = /^(\d+) frame/.exec(c.kind);
          done(c.ok && n ? Number(n[1]) : 0);
        });
      },
    );
    // An over ended: its text stays in the QSO frequency pane, as WSJT-X's Tx line does.
    let phase = this.live.get().phase;
    this.live.subscribe(() => {
      const l = this.live.get();
      if (phase !== 'idle' && l.phase === 'idle' && l.echo) this.addTx(l.echo, l.echoAt);
      phase = l.phase;
    });
  }

  private txLines = 0;
  private addTx(text: string, at: number): void {
    const key = `tx:${++this.txLines}`;
    this.known.set(key, { key, dialHz: this.dialNow(), startMs: at, freq: this.spec.opts.txHz, snr: 0, state: 'complete', text, qso: true, tx: true });
    this.relist();
  }

  // ---- receiving ----

  feed(data: Float32Array, channels: number, utcMs: number, discontinuity: boolean): void {
    if (this.stopped) return;
    const d = this.dialNow();
    if (Math.abs(d - this.dial) > SAME_HZ) {
      this.dial = d;
      this.gen++;
    } else if (d !== this.dial) this.dial = d;
    if (discontinuity) this.dec.reset();
    const x = this.dec.process(mono(data, channels));
    const at = Number.isFinite(utcMs) ? utcMs : Date.now();
    if (!this.anchors.has(this.gen)) {
      this.anchors.set(this.gen, at);
      for (const g of [...this.anchors.keys()]) if (g < this.gen - 4) this.anchors.delete(g);
    }
    pool.audio(this.key, this.gen, this.f0, this.ftol, x);
    for (const f of this.audio) f(x, at);
  }

  take(m: pool.FromRx): void {
    if (this.stopped) return;
    const anchor = this.anchors.get(m.gen) ?? Date.now();
    const o = this.spec.opts;
    let changed = false;
    for (const u of m.list) {
      if (!u.text) continue;
      const key = `${m.gen}:${u.id}`;
      const text = J.stripFiller(u.text);
      let msg = this.known.get(key);
      if (!msg) {
        msg = { key, dialHz: this.dial, startMs: anchor + u.start * 1000, freq: u.freq, snr: u.snr, state: u.state, text, qso: false };
        this.known.set(key, msg);
      }
      const qso = J.onQsoFrequency(msg.qso, u.freq, o.rxHz, o.ftol);
      const next: JttyMsg = { ...msg, freq: u.freq, state: u.state, text: text || msg.text, qso: text ? qso : msg.qso };
      this.known.set(key, next);
      changed = true;
      // (a message ended complete: to PSK Reporter, by WSJT-X's rule, through the server)
      if (text && u.state === 'complete' && this.psk() && J.spotOf(text, this.env.box.myCall())) {
        reporting.cycle({ mode: 'JTTY', receiverId: this.rx, dialHz: next.dialHz, periodMs: Math.round(next.startMs), ft: [{ snr: u.snr, dt: 0, freq: u.freq, message: text, lowConfidence: false }], wspr: [], psk: true, wsprnet: false });
      }
    }
    if (changed) this.relist();
  }

  private relist(): void {
    // (by start, then id: mergeMessageUpdates' order)
    let msgs = [...this.known.values()].filter((x) => x.text).sort((a, b) => a.startMs - b.startMs || (a.key < b.key ? -1 : 1));
    if (msgs.length > MAX_MSGS) {
      for (const x of msgs.slice(0, msgs.length - MAX_MSGS)) this.known.delete(x.key);
      msgs = msgs.slice(msgs.length - MAX_MSGS);
    }
    this.put({ msgs });
  }

  /** The SNR of the newest message with this word in it (the QSO pane's only, if asked): -10 none. */
  snrOf(word: string, qsoOnly: boolean): number {
    const w = J.trimChatPunctuation(word);
    if (!w) return -10;
    for (let i = this.st.msgs.length - 1; i >= 0; i--) {
      const m = this.st.msgs[i]!;
      if (m.tx || (qsoOnly && !m.qso)) continue;
      if (m.text.split(' ').some((t) => J.trimChatPunctuation(t) === w)) return m.snr;
    }
    return -10;
  }

  // ---- sending ----

  private options(): Record<string, string> {
    const p = this.env.box.profile();
    return { profile: p === 'none' ? '' : p };
  }

  private start(text: string, final: boolean): string | null {
    if (!datatx.ready()) return 'the transmitter isn’t ready (no radio, or not connected)';
    const id = datatx.start(
      { encoder: 'jtty', dialHz: this.dialNow(), receiverId: this.rx, audioHz: this.spec.opts.txHz, text, final, levelDb: this.env.levelDb(), source: this.env.source(), options: this.options() },
      (s) => this.txState(id!, s),
    );
    if (id === null) return 'not connected';
    this.txId = id;
    return null;
  }

  private txState(id: number, s: DataTxState): void {
    if (id !== this.txId || this.stopped) return;
    const finished = s.state === St.DONE || s.state === St.CANCELLED || s.state === St.REFUSED || s.state === St.FAILED;
    if (finished) this.txId = null;
    this.live.over({
      finished,
      onAir: s.state === St.ON_AIR,
      error: s.state === St.REFUSED || s.state === St.FAILED ? s.reason || 'refused' : '',
      sentChars: s.sentChars,
      pending: s.pending,
      queued: s.queuedSamples,
      framesSent: s.framesSent,
      frames: s.frames,
      rejected: s.rejected,
      sent: s.sent,
    });
  }

  // ---- the log ----

  private logAsk(q: { call: string; sent: string; rcvd: string; timeOn: number }): void {
    const e = this.env.box;
    const ask: JttyLogAsk = { ...q, grid: '', freqHz: Math.round(this.dialNow() + this.spec.opts.txHz), timeOff: Date.now(), profile: e.profile(), myCall: e.myCall(), myGrid: e.myGrid(), comment: '' };
    this.put({ logAsks: [...this.st.logAsks, ask] });
  }

  /** The log dialog answered (null: not logged): the next waiting one shown. */
  logAnswer(q: JttyLogAsk | null): Promise<boolean> {
    this.put({ logAsks: this.st.logAsks.slice(1) });
    return q ? LB.logQso(logFields(q)) : Promise.resolve(false);
  }

  // ---- the rest ----

  setSpec(spec: JttySpec): void {
    const was = this.spec.opts;
    this.spec = spec;
    const o = spec.opts;
    if (o.txHz !== was.txHz) this.live.frequency(o.txHz);
    if (o.rxHz !== was.rxHz || o.ftol !== was.ftol) {
      // (the decoder takes them when it's made: a new reception once they've settled)
      if (this.restart) clearTimeout(this.restart);
      this.restart = setTimeout(() => {
        this.restart = null;
        this.f0 = this.spec.opts.rxHz;
        this.ftol = this.spec.opts.ftol;
        this.gen++;
      }, RESTART_MS);
    }
  }

  get specNow(): JttySpec {
    return this.spec;
  }

  get opts(): JttyOpts {
    return this.spec.opts;
  }

  clear(): void {
    this.known.clear();
    this.put({ msgs: [] });
  }

  stop(): void {
    this.live.abort(false);
    this.live.stop();
    this.stopped = true;
    this.offPool();
    if (this.restart) clearTimeout(this.restart);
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

  get = (): JttyState => this.st;

  private poolChanged(): void {
    const s = pool.poolState();
    if (s.state === 'error') this.put({ status: 'error', error: s.error });
    else if (s.state === 'ready' && this.st.status === 'loading') this.put({ status: 'ready' });
  }

  private put(p: Partial<JttyState>): void {
    this.st = { ...this.st, ...p };
    for (const f of this.subs) f();
  }
}
