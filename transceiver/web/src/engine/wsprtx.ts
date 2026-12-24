// A WSPR decoder's transmissions, as WSJT-X makes them (widgets/mainwindow.cpp: WSPR_scheduling, WSPR_message and
// the period's Tx/Rx decision): at the end of each period (once its audio has gone to the decoder) the next is
// chosen, transmit or receive: Tx Next overrides everything; otherwise, with Band Hopping on, the band too
// (wsprhop.ts: the coordinated schedule, the time of day, a short tune-up where asked), else the scheduler alone
// (wsprsched.ts: the Tx percentage). A transmission goes only with Enable Tx on. Its message is this station's call,
// locator and power: type 1, or for a compound call or a 6-character locator (unless type 1 is preferred) types 2
// or 1 and 3 in turn, so the hash a type 3 carries is learnt first.
//
// The power: WSJT-X sends whatever is chosen. Here the transmitter's forward power is measured through each
// transmission and kept for the band, with the drive it had (the Transmit panel's level and 4-bit drive, and the
// data's level). The message is fixed before a transmission starts (the power is coded into all 162 symbols), so
// with Auto on it reports an estimate: the band's last measurement, scaled by how the drive has changed since; else
// the nearest band's, the same way (the PA's gain differs a little from band to band); the choice until there is
// one; with no measurement anywhere, the HL2's rated 5 W at full drive, scaled the same way. A transmission that
// reported something other than it measured says so. (An amplifier after the radio isn't seen: Auto off then.)
//
// One driver per decoder (receiver), in the main window beside the decoder, so it goes on with the window closed.
// The server makes the signal and keys it at the slot, 1 s in.

import * as datatx from './datatx';
import { DataState } from './datatx';
import { WsprScheduler, type Rand } from './wsprsched';
import { bandOf, WSPR_DIALS, WSPR_PERIOD_MS } from './decoders/spec';
import { loadStation, onStation } from './station';
import * as host from './decoders/host';
import { BANDS, emptyTable, Hopper, PERIODS, type Table } from './wsprhop';
import type { DataTxState } from '../wire/gen/control_pb';
import * as ticker from './ticker';

// ---------------------------------------------------------------------------------------------------- settings

/** The power levels WSPR carries, dBm, and WSJT-X's names for them. */
export const POWERS: [number, string][] = (
  ['1 mW', '2 mW', '5 mW', '10 mW', '20 mW', '50 mW', '100 mW', '200 mW', '500 mW', '1 W', '2 W', '5 W', '10 W', '20 W', '50 W', '100 W', '200 W', '500 W', '1 kW'] as const
).map((w, i) => [Math.trunc((10 * i) / 3 + 0.5), w]);

/** The WSPR level nearest a power (W). */
export function nearestLevel(w: number): number {
  const dbm = 10 * Math.log10(w * 1000);
  let best = POWERS[0]![0];
  for (const [l] of POWERS) if (Math.abs(l - dbm) < Math.abs(best - dbm)) best = l;
  return best;
}

/** The radio's 4-bit drive's step, dB: the AD9866's TX gain register (0 to −7.5 dB). */
export const DRIVE4_DB = 0.5;

/** The HL2's output at full drive, W: the estimate before anything is measured. */
export const RATED_W = 5;

/** A power for people: "0.99 W", "250 mW". */
export function watts(w: number): string {
  return w >= 0.1 ? `${w.toFixed(w >= 10 ? 0 : 2)} W` : `${Math.round(w * 1000)} mW`;
}

export interface WsprTxSettings {
  /** The share of periods to transmit in, % (WSJT-X's Tx Pct). */
  txPct: number;
  /** The Tx frequency: the middle of the signal, Hz above the dial (1400–1600). */
  txFreq: number;
  /** The power the message reports, dBm (one of POWERS): always, or with Auto until a band has a measurement. */
  dbm: number;
  /** Report the power measured on the band (the nearest level). */
  autoPower: boolean;
  /** The forward power measured through the last transmission on each band ("20 m"), W, when, and the drive then
   * (dB: the level, the 4-bit drive and the data's level together; absent: not known). */
  measured: Record<string, Measured>;
  /** A compound call or 6-character locator sent as type 1 when it can be (the locator's first four). */
  preferType1: boolean;
  /** The data's level, dB (≤ 0) under the transmitter's drive. */
  levelDb: number;
  /** Band Hopping (WSJT-X's group box). */
  hopping: boolean;
  /** Its table: for each time of day, Tune and Rx only, which coordinated bands. */
  hopTable: Table;
  /** The grayline's width, minutes (1–120). */
  grayMin: number;
}

export interface Measured {
  w: number;
  at: number;
  db?: number;
}

/** What a message on a band would report, and why: measured there, estimated from another band, or the choice. */
export interface Report {
  dbm: number;
  /** The estimate (W), and the band measured ('drive': from the drive alone; null: the choice). */
  w: number | null;
  from: string | null;
}

export const DEFAULTS: WsprTxSettings = {
  txPct: 20,
  txFreq: 1500,
  dbm: 37,
  autoPower: true,
  measured: {},
  preferType1: true,
  levelDb: 0,
  hopping: false,
  hopTable: emptyTable(),
  grayMin: 60,
};
const KEY = 'hl2trx.wsprTx';

function cleanTable(v: unknown): Table {
  const t = emptyTable();
  if (!Array.isArray(v)) return t;
  return t.map((row, i) => row.map((_, j) => (Array.isArray(v[i]) ? v[i][j] === true : false)));
}

function cleanMeasured(v: unknown): WsprTxSettings['measured'] {
  const out: WsprTxSettings['measured'] = {};
  if (!v || typeof v !== 'object') return out;
  for (const [k, x] of Object.entries(v as Record<string, { w?: unknown; at?: unknown; db?: unknown }>)) {
    if ((BANDS as readonly string[]).includes(k) && typeof x?.w === 'number' && x.w > 0 && Number.isFinite(x.w) && typeof x.at === 'number') {
      out[k] = { w: x.w, at: x.at, ...(typeof x.db === 'number' && Number.isFinite(x.db) ? { db: x.db } : {}) };
    }
  }
  return out;
}

export function loadSettings(): WsprTxSettings {
  try {
    const o = JSON.parse(localStorage.getItem(KEY) ?? 'null') as Record<string, unknown> | null;
    if (!o || typeof o !== 'object') return structuredClone(DEFAULTS);
    const num = (v: unknown, lo: number, hi: number, d: number) => (typeof v === 'number' && Number.isFinite(v) ? Math.max(lo, Math.min(hi, Math.round(v))) : d);
    const dbm = num(o.dbm, 0, 60, DEFAULTS.dbm);
    return {
      txPct: num(o.txPct, 0, 100, DEFAULTS.txPct),
      txFreq: num(o.txFreq, 1400, 1600, DEFAULTS.txFreq),
      dbm: POWERS.some(([d]) => d === dbm) ? dbm : DEFAULTS.dbm,
      autoPower: o.autoPower !== false,
      measured: cleanMeasured(o.measured),
      preferType1: o.preferType1 !== false,
      levelDb: typeof o.levelDb === 'number' && Number.isFinite(o.levelDb) ? Math.max(-30, Math.min(0, o.levelDb)) : 0,
      hopping: o.hopping === true,
      hopTable: cleanTable(o.hopTable),
      grayMin: num(o.grayMin, 1, 120, DEFAULTS.grayMin),
    };
  } catch {
    return structuredClone(DEFAULTS);
  }
}

export function saveSettings(s: WsprTxSettings): void {
  try {
    localStorage.setItem(KEY, JSON.stringify(s));
  } catch {
    /* (storage blocked: kept for the page) */
  }
}

// ---------------------------------------------------------------------------------------------------- messages

/** WSPR_message: the message for this transmission. `alt` is WSJT-X's m_tx (flipped each time): for a compound call
 * or a 6-character locator (not preferring type 1), the first goes as type 2 (compound) or 1 (the locator's first
 * four), the next as type 3 (the call's hash, the whole locator), and so on in turn. */
export function wsprMessage(call: string, grid: string, dbm: number, preferType1: boolean, alt: 0 | 1): string {
  const p = ` ${dbm}`;
  const compound = call.includes('/');
  if (compound || (grid.length === 6 && !preferType1)) {
    const msg1 = compound ? call + p : `${call} ${grid.slice(0, 4)}${p}`;
    const msg0 = `<${call}> ${grid}${p}`;
    return alt === 0 ? msg0 : msg1;
  }
  return `${call} ${grid.slice(0, 4)}${p}`;
}

// ---------------------------------------------------------------------------------------------------- the driver

/** What this station sent, shown among the decodes. */
export interface WsprTxLine {
  periodMs: number;
  /** The signal's frequency, MHz (the dial and the Tx frequency). */
  freqMhz: number;
  message: string;
  /** The forward power measured through it, W (once it's over). */
  measuredW?: number;
}

export interface Env {
  /** The receiver's dial (USB), Hz. */
  dialHz(): number;
  /** "WSPR on B": what every page shows while it's on the air. */
  source(): string;
  /** The receiver to a band's WSPR dial (a hop). */
  setDial?(hz: number): void;
  /** The transmitter's forward power now, W (NaN: unknown). */
  powerW?(): number;
  /** The transmitter's drive now, dB from full (the level and the 4-bit drive; NaN: unknown). */
  driveDb?(): number;
  /** The tune carrier on or off: null if done, else why not. */
  tune?(on: boolean): string | null;
}

interface Cur {
  id: number;
  slotMs: number;
  state: 'queued' | 'armed' | 'onair';
  text: string;
  band: string;
  dbm: number;
  dialHz: number;
  /** The drive it went with, dB (NaN: unknown). */
  db: number;
  onAirAt: number;
  sum: number;
  n: number;
  line: WsprTxLine | null;
}

/** When in a period the next one is chosen: once the period has gone to the decoder (WSJT-X's decode point,
 * 114.05 s: a hop retunes the receiver after it), or at the latest LAST_DECIDE_MS. The decoder prompts it; the
 * tick (from a worker: a hidden page's own timers may run once a minute) is the fallback. */
export const DECIDE_AT_MS = 114_000;
const LAST_DECIDE_MS = 116_000;
/** How long into its period a transmission may still be asked for (the server allows 2 s). */
const LATE_MS = 1_000;
/** WSJT-X's tune-up before a hop to a band that asks for one. */
export const TUNE_MS = 2_500;
/** The wait between a hop's retune and its tune-up. */
export const RETUNE_MS = 400;
/** Forward power counts from this long into a transmission (the level settled). */
const SETTLE_MS = 2_000;

export class WsprTx {
  /** Enable Tx (WSJT-X's m_auto). */
  auto = false;
  /** Tx Next: transmit in the next period that's chosen. */
  txNext = false;
  cur: Cur | null = null;
  note = '';
  lines: WsprTxLine[] = [];
  /** The choice made for a period (its start): transmit or not, on which dial. */
  decision: { slotMs: number; tx: boolean; dialHz: number } | null = null;
  /** The last hop: the time of day it was for, and the band (null: hopping off). */
  hop: { period: string; band: string | null } | null = null;
  private settings: WsprTxSettings;
  private sched: WsprScheduler;
  private hopper: Hopper;
  /** WSJT-X's m_tx: which of a pair of messages went last. */
  private alt: 0 | 1 = 0;
  /** Periods this station asked to transmit in. */
  private txPeriods = new Set<number>();
  /** The tune-up's end (0: none). */
  private tuneUntil = 0;
  /** A tune-up to start once a hop's retune has reached the transmitter (0: none). */
  private tuneAt = 0;
  private stopTick: () => void;
  private offStation: () => void;
  private offHost: () => void = () => {};
  private offInst: () => void = () => {};
  private subs = new Set<() => void>();
  private version = 0;
  private live: boolean;

  constructor(
    readonly rx: number,
    private readonly env: Env,
    opts: { rand?: Rand; random?: () => number; now?: () => number; noTimer?: boolean } = {},
  ) {
    this.settings = loadSettings();
    this.sched = new WsprScheduler(opts.rand);
    this.hopper = new Hopper(opts.random);
    if (opts.now) this.now = opts.now;
    this.live = !opts.noTimer;
    this.stopTick = this.live ? ticker.every(250, () => this.tick()) : () => {};
    this.offStation = onStation(() => this.changed());
    if (this.live) {
      // (the decoder's state: a period cut, decodes in: the decision then, not at the timer's next turn)
      const follow = () => {
        this.offInst();
        this.offInst = host.wsprInstance(rx)?.subscribe(() => this.tick()) ?? (() => {});
      };
      follow();
      this.offHost = host.onChange(follow);
    }
  }

  private now: () => number = () => Date.now();

  subscribe = (f: () => void): (() => void) => {
    this.subs.add(f);
    return () => this.subs.delete(f);
  };

  getVersion = (): number => this.version;

  get s(): WsprTxSettings {
    return this.settings;
  }

  private changed(): void {
    this.version++;
    for (const f of this.subs) f();
  }

  set(p: Partial<WsprTxSettings>): void {
    this.settings = { ...this.settings, ...p };
    saveSettings(this.settings);
    this.changed();
  }

  /** The drive a transmission would have now, dB (the data's level included; NaN: unknown). */
  driveNow(): number {
    return (this.env.driveDb?.() ?? NaN) + this.settings.levelDb;
  }

  /** The power a transmission on `band` would have now, W, from the band's last measurement (or the nearest band's),
   * scaled by the drive since; with none, the rated power at the drive now ('drive'); null if that's unknown too. */
  estimate(band: string): { w: number; from: string } | null {
    const i = (BANDS as readonly string[]).indexOf(band);
    const by = Object.keys(this.settings.measured).sort(
      (a, b) => Math.abs((BANDS as readonly string[]).indexOf(a) - i) - Math.abs((BANDS as readonly string[]).indexOf(b) - i),
    );
    const from = this.settings.measured[band] ? band : i >= 0 ? by[0] : undefined;
    if (!from) {
      const now = this.driveNow();
      return Number.isFinite(now) ? { w: RATED_W * 10 ** (now / 10), from: 'drive' } : null;
    }
    const m = this.settings.measured[from]!;
    const now = this.driveNow();
    const scale = m.db !== undefined && Number.isFinite(now) ? 10 ** ((now - m.db) / 10) : 1;
    return { w: m.w * scale, from };
  }

  /** The power a message on `band` reports: with Auto, the estimate's nearest level (the choice without one). */
  reportDbm(band: string): Report {
    const e = this.settings.autoPower ? this.estimate(band) : null;
    return e ? { dbm: nearestLevel(e.w), w: e.w, from: e.from } : { dbm: this.settings.dbm, w: null, from: null };
  }

  /** The message the next transmission would send here (without moving the type 2/3 turn on). */
  nextMessage(): string {
    const me = loadStation();
    return wsprMessage(me.call, me.locator.slice(0, 6).toUpperCase(), this.reportDbm(bandOf(this.env.dialHz())).dbm, this.settings.preferType1, this.alt === 0 ? 1 : 0);
  }

  /** Enable Tx, by the operator: off drops a transmission asked for but not started (one on the air goes on). */
  enableTx(on: boolean): void {
    this.auto = on;
    if (on) this.note = '';
    if (!on && this.cur?.state === 'queued') this.stop(false);
    this.tick();
    this.changed();
  }

  /** Tx Next: on, it turns Enable Tx on too (to transmit at all). */
  setTxNext(on: boolean): void {
    this.txNext = on;
    if (on && !this.auto) this.enableTx(true);
    this.changed();
  }

  /** Halt Tx: stop now (a tune-up too), Enable Tx and Tx Next off. */
  halt(): void {
    this.auto = false;
    this.txNext = false;
    this.tuneAt = 0;
    this.endTune();
    this.stop(true);
    this.changed();
  }

  dispose(): void {
    this.endTune();
    this.stop(true);
    this.stopTick();
    this.offStation();
    this.offHost();
    this.offInst();
    this.subs.clear();
  }

  /** Whether period `P` has gone to the decoder (no decoder: yes). */
  private cut(P: number): boolean {
    if (!this.live) return true;
    const i = host.wsprInstance(this.rx);
    if (!i) return true;
    const st = i.get();
    return st.decoding === P || st.last?.periodMs === P;
  }

  /** The decision, the hop, the tune-up, the request and the power, on this page's clock (every 250 ms, and
   * whenever the decoder moves on). */
  tick(): void {
    const now = this.now();
    const P = now - (now % WSPR_PERIOD_MS);
    const next = P + WSPR_PERIOD_MS;
    if (this.tuneAt && now >= this.tuneAt) {
      this.tuneAt = 0;
      this.startTune(now);
    }
    if (this.tuneUntil && now >= this.tuneUntil) this.endTune();
    // The next period chosen once, at the end of this one (WSPR_scheduling).
    if (this.decision?.slotMs !== next && now >= P + DECIDE_AT_MS && (this.cut(P) || now >= P + LAST_DECIDE_MS)) this.decide(now, next);
    // Asked for ahead of its slot (the server keys it 1 s in), with Enable Tx on, once any tune-up is over.
    const d = this.decision;
    const slot = d && now < d.slotMs + LATE_MS ? d.slotMs : null;
    // (after a hop, once the receiver is there: the band's drive is the one estimated; 1.5 s before the slot at the
    // latest)
    const there = d && (this.env.dialHz() === d.dialHz || now >= d.slotMs - 1500);
    if (d?.tx && there && slot !== null && this.auto && !this.cur && !this.tuneUntil && !this.tuneAt && !this.txPeriods.has(slot)) this.start(slot, d.dialHz);
    // The forward power through the transmission.
    const c = this.cur;
    if (c?.state === 'onair' && now - c.onAirAt >= SETTLE_MS) {
      const w = this.env.powerW?.() ?? NaN;
      if (w > 0 && Number.isFinite(w)) {
        c.sum += w;
        c.n++;
      }
    }
  }

  private decide(now: number, slotMs: number): void {
    const s = this.settings;
    let tx: boolean;
    let dialHz = this.env.dialHz();
    if (this.txNext) {
      // (Tx Next overrides all scheduling: no hop either)
      tx = true;
    } else if (s.hopping) {
      const me = loadStation();
      const h = this.hopper.next({
        nowMs: now,
        grid: me.locator.slice(0, 6).toUpperCase(),
        grayMin: s.grayMin,
        table: s.hopTable,
        txEnabled: this.auto,
        isTx: () => this.sched.nextIsTx(s.txPct, now),
      });
      tx = h.txNext;
      this.hop = { period: h.period, band: h.band >= 0 ? BANDS[h.band]! : null };
      if (h.band >= 0) {
        dialHz = WSPR_DIALS[h.band]!;
        const moved = dialHz !== this.env.dialHz();
        if (moved) this.env.setDial?.(dialHz);
        // (the tune carrier is on the transmit frequency: after a retune, a moment for it to get there)
        if (h.tune && moved) {
          this.tuneAt = now + RETUNE_MS;
        } else if (h.tune) this.startTune(now);
      }
    } else {
      tx = this.sched.nextIsTx(s.txPct, now);
      this.hop = null;
    }
    this.decision = { slotMs, tx, dialHz };
    this.changed();
  }

  private startTune(now: number): void {
    const why = this.env.tune ? this.env.tune(true) : 'no transmitter';
    if (why) {
      this.note = `Tune-up: ${why}`;
      return;
    }
    this.tuneUntil = now + TUNE_MS;
  }

  private endTune(): void {
    if (!this.tuneUntil) return;
    this.tuneUntil = 0;
    this.env.tune?.(false);
    this.changed();
  }

  /** Whether a tune-up is on. */
  get tuning(): boolean {
    return this.tuneUntil > 0 || this.tuneAt > 0;
  }

  private start(slotMs: number, dialHz: number): void {
    const me = loadStation();
    if (!me.call || me.locator.length < 4) {
      this.note = 'Set this station’s call and locator to transmit';
      if (this.decision) this.decision = { ...this.decision, tx: false };
      this.changed();
      return;
    }
    if (!datatx.ready()) {
      this.note = 'Transmitting needs the Transmit panel connected';
      this.changed();
      return;
    }
    const band = bandOf(dialHz);
    const { dbm } = this.reportDbm(band);
    this.alt = this.alt === 0 ? 1 : 0;
    const text = wsprMessage(me.call, me.locator.slice(0, 6).toUpperCase(), dbm, this.settings.preferType1, this.alt);
    const id = datatx.start(
      {
        encoder: 'wspr',
        dialHz,
        receiverId: this.rx,
        audioHz: this.settings.txFreq,
        slotMs,
        text,
        levelDb: this.settings.levelDb,
        source: this.env.source(),
      },
      (s) => this.txState(s),
    );
    if (id === null) return;
    // (Tx Next is used up by the transmission it chose)
    this.txNext = false;
    this.txPeriods.add(slotMs);
    this.cur = { id, slotMs, state: 'queued', text, band, dbm, dialHz, db: this.driveNow(), onAirAt: 0, sum: 0, n: 0, line: null };
    this.note = '';
    this.changed();
  }

  private txState(s: DataTxState): void {
    const c = this.cur;
    if (!c || s.id !== c.id) return;
    if (s.state === DataState.QUEUED) c.state = 'queued';
    else if (s.state === DataState.ARMED) c.state = 'armed';
    else if (s.state === DataState.ON_AIR) {
      if (c.state !== 'onair') {
        c.onAirAt = this.now();
        c.line = { periodMs: c.slotMs, freqMhz: (c.dialHz + this.settings.txFreq) / 1e6, message: s.sent || c.text };
        this.lines.push(c.line);
        if (this.lines.length > 500) this.lines.splice(0, this.lines.length - 500);
      }
      c.state = 'onair';
    } else {
      if (s.state === DataState.REFUSED || s.state === DataState.FAILED) {
        this.note = /already has a data transmission/.test(s.reason) ? 'Holding: another decoder is transmitting' : s.reason || 'refused';
        this.txPeriods.delete(c.slotMs);
      }
      this.measuredEnd(c);
      this.cur = null;
    }
    this.changed();
  }

  /** A transmission over: its power kept for the band (from 10 s of it), and said if it reported something else. */
  private measuredEnd(c: Cur): void {
    if (c.state !== 'onair' || c.n < 1 || this.now() - c.onAirAt < 10_000) return;
    const w = c.sum / c.n;
    if (c.line) c.line.measuredW = w;
    const m: Measured = { w, at: this.now(), ...(Number.isFinite(c.db) ? { db: c.db } : {}) };
    this.settings = { ...this.settings, measured: { ...this.settings.measured, [c.band]: m } };
    saveSettings(this.settings);
    const lvl = nearestLevel(w);
    if (lvl !== c.dbm) {
      this.note = `Sent ${c.dbm} dBm, measured ${watts(w)} (${lvl} dBm)${this.settings.autoPower ? `: ${c.band} reports ${lvl} dBm from now on` : ': set the power, or Auto'}`;
    }
  }

  private stop(now: boolean): void {
    if (!this.cur) return;
    this.measuredEnd(this.cur);
    datatx.cancel(this.cur.id, now);
    if (this.cur.state === 'queued') this.txPeriods.delete(this.cur.slotMs);
    this.cur = null;
  }
}

const live = new Map<number, WsprTx>();

export function of(rx: number, env: Env): WsprTx {
  let t = live.get(rx);
  if (!t) {
    t = new WsprTx(rx, env);
    live.set(rx, t);
  }
  return t;
}

export function drop(rx: number): void {
  live.get(rx)?.dispose();
  live.delete(rx);
}

/** Every receiver's WSPR transmitting made so far. */
export function all(): WsprTx[] {
  return [...live.values()];
}

export function existing(rx: number): WsprTx | undefined {
  return live.get(rx);
}

export { PERIODS };
