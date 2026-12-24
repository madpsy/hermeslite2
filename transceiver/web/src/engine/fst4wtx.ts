// An FST4W decoder's transmissions, as WSJT-X makes them (widgets/mainwindow.cpp): at the end of each period (once its
// audio has gone to the decoder) the next is chosen, transmit or receive: Tx Next overrides everything, else the Tx
// percentage by WSJT-X's rule for it (next_tx_state: each period on its own, but under 40% never two in a row: the
// second waits a period). A transmission goes only with Enable Tx on. Its message is this station's call, locator and
// power, as WSPR's (wsprtx.ts); a compound call or 6-character locator in turns, the second with no power, which
// FST4W has no room for. The power is measured and reported as WSPR's is, by band, each mode for itself.
//
// One driver per decoder (receiver), in the main window beside the decoder, so it goes on with the window closed.
// The server makes the signal and keys it at the slot, 1 s in.

import * as datatx from './datatx';
import { DataState } from './datatx';
import { bandName, fst4wDecodeAt, FST4W_PERIODS, type Fst4wPeriod } from './decoders/spec';
import { loadStation, onStation } from './station';
import * as host from './decoders/host';
import type { DataTxState } from '../wire/gen/control_pb';
import * as ticker from './ticker';
import { nearestLevel, POWERS, RATED_W, watts, wsprMessage, type Measured, type Report } from './wsprtx';

export interface Fst4wTxSettings {
  /** The share of periods to transmit in, % (WSJT-X's Tx Pct). */
  txPct: number;
  /** The Tx frequency: the signal's lowest tone, Hz above the dial (1400–1600). */
  txFreq: number;
  /** The power the message reports, dBm (one of POWERS): always, or with Auto until it's measured or estimated. */
  dbm: number;
  /** Report the power measured on the band (the nearest level). */
  autoPower: boolean;
  /** The forward power measured through the last transmission on each band ("630 m"). */
  measured: Record<string, Measured>;
  /** A 6-character locator sent as its first four, rather than in turns. */
  preferType1: boolean;
  /** The data's level, dB (≤ 0) under the transmitter's drive. */
  levelDb: number;
}

export const DEFAULTS: Fst4wTxSettings = { txPct: 20, txFreq: 1500, dbm: 37, autoPower: true, measured: {}, preferType1: true, levelDb: 0 };
const KEY = 'hl2trx.fst4wTx';
/** The bands, for the nearest one measured. */
const BANDS = ['2200 m', '630 m', '160 m', '80 m', '60 m', '40 m', '30 m', '20 m', '17 m', '15 m', '12 m', '10 m'];
/** Where the Tx frequency may be, Hz: the encoder's (the server's fst4tx.rs), and its receivers' search. */
export const TX_HZ: [number, number] = [1400, 1600];

function cleanMeasured(v: unknown): Record<string, Measured> {
  const out: Record<string, Measured> = {};
  if (!v || typeof v !== 'object') return out;
  for (const [k, x] of Object.entries(v as Record<string, Partial<Measured> | null>))
    if (BANDS.includes(k) && typeof x?.w === 'number' && x.w > 0 && Number.isFinite(x.w) && typeof x.at === 'number') out[k] = { w: x.w, at: x.at, ...(typeof x.db === 'number' && Number.isFinite(x.db) ? { db: x.db } : {}) };
  return out;
}

export function loadSettings(): Fst4wTxSettings {
  try {
    const o = JSON.parse(localStorage.getItem(KEY) ?? 'null') as Record<string, unknown> | null;
    if (!o || typeof o !== 'object') return structuredClone(DEFAULTS);
    const num = (v: unknown, lo: number, hi: number, d: number) => (typeof v === 'number' && Number.isFinite(v) ? Math.max(lo, Math.min(hi, Math.round(v))) : d);
    return {
      txPct: num(o.txPct, 0, 100, DEFAULTS.txPct),
      txFreq: num(o.txFreq, ...TX_HZ, DEFAULTS.txFreq),
      dbm: POWERS.find(([d]) => d === o.dbm)?.[0] ?? DEFAULTS.dbm,
      autoPower: o.autoPower !== false,
      measured: cleanMeasured(o.measured),
      preferType1: o.preferType1 !== false,
      levelDb: num(o.levelDb, -30, 0, 0),
    };
  } catch {
    return structuredClone(DEFAULTS);
  }
}

export function saveSettings(s: Fst4wTxSettings): void {
  try {
    localStorage.setItem(KEY, JSON.stringify(s));
  } catch {
    /* (storage blocked: kept for the page) */
  }
}

/** The message for this transmission (WSPR_message, FST4W's part): WSPR's, but the one with the hashed call without
 * a power. */
export function fst4wMessage(call: string, grid: string, dbm: number, preferType1: boolean, alt: 0 | 1): string {
  const m = wsprMessage(call, grid, dbm, preferType1, alt);
  return m.startsWith('<') ? m.replace(/ \d+$/, '') : m;
}

/** WSJT-X's choice of the periods to transmit in, FST4W's (next_tx_state). */
export class TxChoice {
  private carry = false;
  private last = false;

  constructor(private readonly random: () => number = Math.random) {}

  next(pct: number): boolean {
    let tx = this.carry || pct > Math.floor(this.random() * 100);
    if (this.carry) this.carry = false;
    else if (pct < 40 && this.last && tx) {
      tx = false;
      this.carry = true;
    }
    this.last = tx;
    return tx;
  }
}

/** What this station sent, shown among the decodes. */
export interface Fst4wTxLine {
  periodMs: number;
  /** The signal's frequency, Hz (the dial and the Tx frequency). */
  hz: number;
  message: string;
  /** The forward power measured through it, W (once it's over). */
  measuredW?: number;
}

export interface Env {
  /** The receiver's dial (USB), Hz. */
  dialHz(): number;
  /** The decoder's period, s. */
  period(): Fst4wPeriod;
  /** "FST4W on B": what every page shows while it's on the air. */
  source(): string;
  /** The transmitter's forward power now, W (NaN: unknown). */
  powerW?(): number;
  /** The transmitter's drive now, dB from full (the level and the 4-bit drive; NaN: unknown). */
  driveDb?(): number;
  /** The longest over the transmitter allows, s (NaN: unknown). */
  overS?(): number;
}

interface Cur {
  id: number;
  slotMs: number;
  state: 'queued' | 'armed' | 'onair';
  text: string;
  band: string;
  dbm: number;
  hz: number;
  /** The drive it went with, dB (NaN: unknown). */
  db: number;
  onAirAt: number;
  sum: number;
  n: number;
  line: Fst4wTxLine | null;
}

/** The next period is chosen this long before it at the latest, should this one not have gone to the decoder. */
const LAST_DECIDE_MS = 3_000;
/** How long into its period a transmission may still be asked for (the server's own limit). */
const LATE_MS = 1_000;
/** Forward power counts from this long into a transmission (the level settled). */
const SETTLE_MS = 2_000;

export class Fst4wTx {
  /** Enable Tx (WSJT-X's m_auto). */
  auto = false;
  /** Tx Next: transmit in the next period that's chosen. */
  txNext = false;
  cur: Cur | null = null;
  note = '';
  lines: Fst4wTxLine[] = [];
  /** The choice made for a period (its start and length, ms): transmit or not. */
  decision: { slotMs: number; periodMs: number; tx: boolean } | null = null;
  private settings = loadSettings();
  private choice: TxChoice;
  /** WSJT-X's m_tx: which of a pair of messages went last. */
  private alt: 0 | 1 = 0;
  /** The last period this station asked to transmit in. */
  private asked = 0;
  private stopTick: () => void;
  private offStation: () => void;
  private offHost: () => void = () => {};
  private offInst: () => void = () => {};
  private subs = new Set<() => void>();
  private version = 0;
  private now: () => number;

  constructor(
    readonly rx: number,
    private readonly env: Env,
    opts: { random?: () => number; now?: () => number; noTimer?: boolean } = {},
  ) {
    this.choice = new TxChoice(opts.random);
    this.now = opts.now ?? (() => Date.now());
    this.stopTick = opts.noTimer ? () => {} : ticker.every(250, () => this.tick());
    this.offStation = onStation(() => this.changed());
    if (!opts.noTimer) {
      // (the decoder's state: a period cut: the decision then, not at the timer's next turn)
      const follow = () => {
        this.offInst();
        this.offInst = host.fst4wInstance(rx)?.subscribe(() => this.tick()) ?? (() => {});
      };
      follow();
      this.offHost = host.onChange(follow);
    }
  }

  subscribe = (f: () => void): (() => void) => {
    this.subs.add(f);
    return () => this.subs.delete(f);
  };

  getVersion = (): number => this.version;

  get s(): Fst4wTxSettings {
    return this.settings;
  }

  private changed(): void {
    this.version++;
    for (const f of this.subs) f();
  }

  set(p: Partial<Fst4wTxSettings>): void {
    this.settings = { ...this.settings, ...p };
    saveSettings(this.settings);
    this.changed();
  }

  /** The drive a transmission would have now, dB (the data's level included; NaN: unknown). */
  driveNow(): number {
    return (this.env.driveDb?.() ?? NaN) + this.settings.levelDb;
  }

  /** The power a message on `band` reports, and why: with Auto, the band's last measurement (or the nearest band's),
   *  scaled by the drive since; with none, the rated power at the drive now ('drive'); else the choice. */
  reportDbm(band: string): Report {
    const { measured, autoPower, dbm } = this.settings;
    if (!autoPower) return { dbm, w: null, from: null };
    const i = BANDS.indexOf(band);
    const from = measured[band] ? band : Object.keys(measured).sort((a, b) => Math.abs(BANDS.indexOf(a) - i) - Math.abs(BANDS.indexOf(b) - i))[0];
    const now = this.driveNow();
    if (!from) {
      if (!Number.isFinite(now)) return { dbm, w: null, from: null };
      const w = RATED_W * 10 ** (now / 10);
      return { dbm: nearestLevel(w), w, from: 'drive' };
    }
    const m = measured[from]!;
    const w = m.w * (m.db !== undefined && Number.isFinite(now) ? 10 ** ((now - m.db) / 10) : 1);
    return { dbm: nearestLevel(w), w, from };
  }

  /** The message the next transmission would send here (without moving the turn on). */
  nextMessage(): string {
    return this.message(this.reportDbm(bandName(this.env.dialHz())).dbm, this.alt === 0 ? 1 : 0);
  }

  /** Why this period can't be transmitted in here ('': it can). */
  tooLong(): string {
    const max = this.env.overS?.() ?? NaN;
    const p = this.env.period();
    return max < KEYED_S[p] ? `Receiving only: ${minutes(p)} periods key the radio for longer than its time-out (${Math.round(max / 6) / 10} min; Radios → Transmit limits)` : '';
  }

  private message(dbm: number, alt: 0 | 1): string {
    const me = loadStation();
    return fst4wMessage(me.call, me.locator.slice(0, 6).toUpperCase(), dbm, this.settings.preferType1, alt);
  }

  /** Enable Tx, by the operator: off drops a transmission asked for but not started (one on the air goes on). */
  enableTx(on: boolean): void {
    this.auto = on;
    if (on) this.note = '';
    else this.txNext = false;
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

  /** Halt Tx: stop now, Enable Tx and Tx Next off. */
  halt(): void {
    this.auto = false;
    this.txNext = false;
    this.stop(true);
    this.changed();
  }

  dispose(): void {
    this.stop(true);
    this.stopTick();
    this.offStation();
    this.offHost();
    this.offInst();
    this.subs.clear();
  }

  /** Whether period `P` has gone to the decoder (no decoder: yes). */
  private cut(P: number): boolean {
    const st = host.fst4wInstance(this.rx)?.get();
    return !st || st.decoding === P || st.last?.periodMs === P;
  }

  /** The decision, the request and the power, on this page's clock (every 250 ms, and as the decoder moves on). */
  tick(): void {
    const now = this.now();
    const period = this.env.period();
    const ms = period * 1000;
    const P = now - (now % ms);
    const next = P + ms;
    // (another period chosen: what was decided or asked for in the old one's slots is off)
    if (this.decision && this.decision.periodMs !== ms) {
      this.decision = null;
      if (this.cur?.state === 'queued') this.stop(false);
    }
    if (this.decision?.slotMs !== next && now >= P + fst4wDecodeAt(period) / 12 && (this.cut(P) || now >= next - LAST_DECIDE_MS)) {
      // (Tx Next overrides the percentage)
      this.decision = { slotMs: next, periodMs: ms, tx: this.txNext || this.choice.next(this.settings.txPct) };
      this.changed();
    }
    // Asked for ahead of its slot (the server keys it 1 s in), with Enable Tx on.
    const d = this.decision;
    if (d?.tx && now < d.slotMs + LATE_MS && this.auto && !this.cur && this.asked !== d.slotMs) this.start(d.slotMs, period);
    const c = this.cur;
    if (c?.state === 'onair' && now - c.onAirAt >= SETTLE_MS) {
      const w = this.env.powerW?.() ?? NaN;
      if (w > 0 && Number.isFinite(w)) {
        c.sum += w;
        c.n++;
      }
    }
  }

  private start(slotMs: number, period: Fst4wPeriod): void {
    const say = (note: string) => {
      if (this.note === note) return;
      this.note = note;
      this.changed();
    };
    const me = loadStation();
    if (!me.call || me.locator.length < 4) return say('Set this station’s call and locator to transmit');
    if (!datatx.ready()) return say('Transmitting needs the Transmit panel connected');
    const dialHz = this.env.dialHz();
    const band = bandName(dialHz);
    const { dbm } = this.reportDbm(band);
    const alt = this.alt === 0 ? 1 : 0;
    const text = this.message(dbm, alt);
    const { txFreq, levelDb } = this.settings;
    const id = datatx.start({ encoder: `fst4w-${period}`, dialHz, receiverId: this.rx, audioHz: txFreq, slotMs, text, levelDb, source: this.env.source() }, (s) => this.txState(s));
    if (id === null) return;
    this.alt = alt;
    // (Tx Next is used up by the transmission it chose)
    this.txNext = false;
    this.asked = slotMs;
    this.cur = { id, slotMs, state: 'queued', text, band, dbm, hz: dialHz + txFreq, db: this.driveNow(), onAirAt: 0, sum: 0, n: 0, line: null };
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
        c.line = { periodMs: c.slotMs, hz: c.hz, message: s.sent || c.text };
        this.lines = [...this.lines.slice(-499), c.line];
      }
      c.state = 'onair';
    } else {
      this.cur = null;
      if (s.state === DataState.REFUSED || s.state === DataState.FAILED) this.note = /already has a data transmission/.test(s.reason) ? 'Holding: another decoder is transmitting' : s.reason || 'refused';
      this.measuredEnd(c);
    }
    this.changed();
  }

  /** A transmission over: its power kept for the band (from 10 s of it), and said if it reported something else. */
  private measuredEnd(c: Cur): void {
    if (c.state !== 'onair' || c.n < 1 || this.now() - c.onAirAt < 10_000) return;
    const w = c.sum / c.n;
    if (c.line) c.line.measuredW = w;
    if (BANDS.includes(c.band)) {
      this.settings = { ...this.settings, measured: { ...this.settings.measured, [c.band]: { w, at: this.now(), ...(Number.isFinite(c.db) ? { db: c.db } : {}) } } };
      saveSettings(this.settings);
    }
    const lvl = nearestLevel(w);
    if (lvl !== c.dbm && !this.note) this.note = `Sent ${c.dbm} dBm, measured ${watts(w)} (${lvl} dBm)${this.settings.autoPower ? `: ${c.band} reports ${lvl} dBm from now on` : ': set the power, or Auto'}`;
  }

  private stop(now: boolean): void {
    const c = this.cur;
    if (!c) return;
    this.cur = null;
    this.measuredEnd(c);
    datatx.cancel(c.id, now);
    if (c.state === 'queued') this.asked = 0;
  }
}

const live = new Map<number, Fst4wTx>();

export function of(rx: number, env: Env): Fst4wTx {
  let t = live.get(rx);
  if (!t) live.set(rx, (t = new Fst4wTx(rx, env)));
  return t;
}

export function drop(rx: number): void {
  live.get(rx)?.dispose();
  live.delete(rx);
}

/** How long a transmission keys the radio, s: 160 symbols (WSJT-X's), and the lead. */
const KEYED_S: Record<Fst4wPeriod, number> = { 120: 110, 300: 287, 900: 888, 1800: 1793 };

/** A period as people say it: "2 min". */
export const minutes = (p: (typeof FST4W_PERIODS)[number]): string => `${p / 60} min`;
