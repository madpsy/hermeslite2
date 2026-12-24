// The skimmer: FT8, FT4 and WSPR on several bands at once, decoded here (pool.ts) from slices of I/Q the server sends
// (SkimSet: each band on one DDC, the lowest priority there is). This brings it together: what's asked for, the
// frames to their workers, the decodes to the figures, the list of who's been heard, the QSOs window and the reports.
// One for the page, whatever windows are open.

import { create } from '@bufbuild/protobuf';
import { SkimBandSchema, SkimChanSchema, SkimSetSchema, type SkimBandState, type SkimSet, type SkimState } from '../../wire/gen/control_pb';
import { newId, type FtDecode } from '../decoders/ft';
import { depthOpts, newId as newWsprId, type WsprDecode } from '../decoders/wspr';
import { SEARCH } from '../decoders/spec';
import { senderOf } from '../ftseq';
import * as grids from '../grids';
import * as reporting from '../reporting';
import { loadStation } from '../station';
import type { FromCore } from './core';
import { HeardList } from './heard';
import { channelOf } from './iq';
import { chanId, dialOf, MODE, MODES, ofChan, type SkimMode } from './modes';
import { SkimPool, type MakePort, type PoolChan } from './pool';
import * as S from './settings';
import * as F from './stats';
import { Timing, type ModeTiming } from './timing';

/** What the page shows of it. */
export interface View {
  settings: S.SkimSettings;
  /** Running here; `elsewhere`: another page runs this radio's. */
  state: 'off' | 'no radio' | 'running' | 'elsewhere';
  /** Where each band is heard. */
  bands: Record<string, SkimBandState>;
  timing: Record<SkimMode, ModeTiming>;
  level: 'ok' | 'close' | 'behind';
  figures: F.Figures;
  threads: number;
  /** How busy the busiest thread is, 0-1. */
  busy: number;
  kbps: number;
  error: string | null;
}

/** The raw FT decodes kept for the QSOs window; WSPR's for its map. */
const RAW_MAX = 20_000;
const RAW_MS = 60 * 60_000;
const SAVE_MS = 30_000;
/** A page whose skimmer another one runs looks again this often (it may have gone). */
const AGAIN_MS = 10_000;

export interface Env {
  make: MakePort;
  cores: number;
  now: () => number;
  report: (c: reporting.Cycle) => void;
  /** Told when it first falls behind (a notice). */
  behind: (text: string) => void;
}

export class Skimmer {
  settings = S.load();
  readonly heard = new HeardList();
  private ft: FtDecode[] = [];
  private wspr: WsprDecode[] = [];
  private timing = new Timing();
  private figures: F.Figures;
  private pool: SkimPool;
  private send: ((m: { case: 'skimSet'; value: SkimSet }) => number) | null = null;
  private radio: number | null = null;
  /** The radio's MAC (its own on or off), while it has one. */
  private mac: string | null = null;
  private elsewhere = false;
  private bands: Record<string, SkimBandState> = {};
  private error: string | null = null;
  private req = -1;
  /** The server has been asked for something (so it's to be told when nothing's wanted). */
  private asked = false;
  /** Decodes begun and not yet in: so one that takes too long is seen before it ends. */
  private going = new Map<number, { periodMs: number; at: number }>();
  private bytes = 0;
  private kbps = 0;
  private told = false;
  private subs = new Set<() => void>();
  private decodeSubs = new Set<() => void>();
  private view: View | null = null;
  private lastSave = 0;
  private lastAgain = 0;
  private lastRate = 0;
  /** Goes up with every cycle's decodes (the lists' readers go by it). */
  version = 0;

  constructor(private readonly env: Env) {
    this.figures = F.load(env.now());
    this.pool = new SkimPool(
      env.make,
      (m) => this.from(m),
      (why) => {
        this.error = `a decoder stopped and was started again (${why})`;
        this.changed();
      },
      env.now,
    );
  }

  // ---- what it's to do

  attach(send: NonNullable<Skimmer['send']>): void {
    this.send = send;
  }

  /** The page's radio (null: none, or the connection's gone), and its MAC: on or off is the radio's own. */
  setRadio(radio: number | null, mac?: string): void {
    if (radio === this.radio && (radio === null || !mac || mac === this.mac)) return;
    this.radio = radio;
    if (radio !== null && mac) {
      this.mac = mac;
      const on = S.onFor(mac);
      if (on !== this.settings.on) {
        if (!on) this.halt();
        this.settings = { ...this.settings, on };
      }
    }
    this.elsewhere = false;
    this.bands = {};
    this.error = null;
    if (radio === null) this.halt();
    this.asked = false;
    this.apply(false);
  }

  set(s: S.SkimSettings): void {
    const was = this.settings;
    this.settings = s;
    S.save(s);
    if (this.mac && was.on !== s.on) S.setOnFor(this.mac, s.on);
    // (a lower depth or another thread: how it did before says nothing about now)
    for (const m of MODES) if (was.depth[m.id] !== s.depth[m.id]) this.timing.clear(m.id);
    if (was.threads !== s.threads) this.timing.clear();
    if (was.on && !s.on) {
      this.halt();
      this.save();
      // (turned off here: off for the radio, whichever page runs it, that one told so)
      if (this.radio !== null && this.send) {
        this.asked = false;
        this.req = this.send({ case: 'skimSet', value: create(SkimSetSchema, { bands: [], openFilters: this.settings.openFilters, take: true }) });
      }
      this.elsewhere = false;
    }
    // (turned on by hand: here, whoever else runs it)
    this.apply(!was.on && s.on);
  }

  /** The radio's skimmer off, whichever page runs it (that page told, and off too); off here as well. */
  stopRadio(): void {
    if (this.settings.on) {
      this.set({ ...this.settings, on: false });
      return;
    }
    if (this.radio !== null && this.send) {
      this.asked = false;
      this.req = this.send({ case: 'skimSet', value: create(SkimSetSchema, { bands: [], openFilters: this.settings.openFilters, take: true }) });
    }
  }

  /** In place of another page's. */
  take(): void {
    this.apply(true);
  }

  resetFigures(): void {
    this.figures = { since: this.env.now(), cells: {} };
    this.save();
    this.changed();
  }

  get threads(): number {
    return this.settings.threads || S.autoThreads(this.env.cores);
  }

  private halt(): void {
    this.pool.stop();
    this.timing.clear();
    this.going.clear();
    this.told = false;
    this.kbps = 0;
    this.bytes = 0;
  }

  private chans(): (PoolChan & { band: string })[] {
    const me = loadStation();
    return this.settings.bands.flatMap((b) =>
      b.modes.flatMap((mode) => {
        const dial = dialOf(b.band, mode);
        if (dial === null) return [];
        const depth = this.settings.depth[mode];
        const opts = MODE[mode].decoder === 'wspr' ? depthOpts(depth) : { depth, freqLow: SEARCH[0], freqHigh: SEARCH[1], ...(me.call ? { myCall: me.call } : {}) };
        return [{ id: chanId(b.band, mode), mode, dial, opts, band: b.band }];
      }),
    );
  }

  /** The server and the pool brought to the settings. */
  private apply(take: boolean): void {
    const on = this.settings.on && this.radio !== null;
    if (take) this.elsewhere = false;
    const chans = on ? this.chans() : [];
    if (this.radio !== null && this.send && (on || this.asked)) {
      this.asked = on;
      const bands = this.settings.bands
        .filter((b) => chans.some((c) => c.band === b.band))
        .map((b) =>
          create(SkimBandSchema, {
            key: b.band,
            chans: chans
              .filter((c) => c.band === b.band)
              .map((c) => {
                const m = MODE[c.mode];
                return create(SkimChanSchema, { id: c.id, centerHz: c.dial + m.offset, halfHz: m.half, rate: m.rate, periodMs: m.periodMs, busyMs: m.decodeMs });
              }),
          }),
        );
      this.req = this.send({ case: 'skimSet', value: create(SkimSetSchema, { bands, openFilters: this.settings.openFilters, take }) });
    }
    if (!chans.length) this.bands = {};
    this.poolTo(this.elsewhere ? [] : chans);
    this.changed();
  }

  private poolTo(chans: (PoolChan & { band: string })[]): void {
    this.pool.set(
      chans.map(({ id, mode, dial, opts }) => ({ id, mode, dial, opts })),
      this.threads,
    );
    for (const id of this.going.keys()) if (!chans.some((c) => c.id === id)) this.going.delete(id);
  }

  // ---- what comes

  onState(s: SkimState): void {
    if (s.stopped) {
      // (turned off in another page: off here too, for this radio, and not asked for again)
      this.settings = { ...this.settings, on: false };
      S.save(this.settings);
      if (this.mac) S.setOnFor(this.mac, false);
      this.halt();
      this.save();
      this.asked = false;
      this.elsewhere = false;
      this.bands = {};
      this.poolTo([]);
    } else if (s.replaced) {
      this.elsewhere = true;
      this.bands = {};
      this.lastAgain = this.env.now();
      this.halt();
    } else {
      if (this.elsewhere && s.bands.length) {
        this.elsewhere = false;
        this.poolTo(this.chans());
      }
      this.bands = Object.fromEntries(s.bands.map((b) => [b.key, b]));
    }
    this.changed();
  }

  onError(req: number, message: string): boolean {
    if (req !== this.req) return false;
    this.error = message;
    this.changed();
    return true;
  }

  onFrame(buf: ArrayBuffer): void {
    this.bytes += buf.byteLength;
    this.pool.frame(channelOf(buf), buf, this.env.now());
  }

  /** Once a second. */
  tick(): void {
    const now = this.env.now();
    if (this.elsewhere && this.settings.on && this.radio !== null && now - this.lastAgain >= AGAIN_MS) {
      this.lastAgain = now;
      this.apply(false);
    }
    if (!this.settings.on || this.radio === null) return;
    const dt = now - this.lastRate;
    if (dt >= 950) {
      const k = (this.bytes * 8) / dt;
      this.kbps = dt > 5000 ? k : this.kbps + (k - this.kbps) / 3;
      this.bytes = 0;
      this.lastRate = now;
    }
    for (const [id, g] of this.going) {
      const c = ofChan(id);
      if (c && now - g.at > MODE[c.mode].periodMs) this.timing.took(c.mode, g.periodMs, now - g.at);
    }
    this.tell();
    if (now - this.lastSave >= SAVE_MS) this.save();
    this.changed();
  }

  save(): void {
    this.lastSave = this.env.now();
    F.save(this.figures);
  }

  private from(m: FromCore): void {
    const c = ofChan(m.id);
    if (!c) return;
    const { band, mode } = c;
    if (m.type === 'start') {
      this.going.set(m.id, { periodMs: m.periodMs, at: m.at });
      return;
    }
    if (m.type === 'short') this.figures = F.missed(this.figures, band, mode, 'short');
    else if (m.type === 'skipped') {
      this.figures = F.missed(this.figures, band, mode, 'dropped');
      this.timing.dropped(mode, band, m.periodMs);
      this.tell();
    } else this.going.delete(m.id);
    if (m.type === 'cycle') {
      this.timing.took(mode, m.periodMs, m.done - m.at);
      const dialHz = dialOf(band, mode)!;
      const snrs = 'ft' in m.found ? this.ftCycle(band, mode as 'ft8' | 'ft4', dialHz, m.periodMs, m.found.ft) : this.wsprCycle(band, dialHz, m.periodMs, m.found.wspr);
      this.figures = F.decoded(this.figures, band, mode, m.periodMs, snrs);
      this.version++;
      for (const f of this.decodeSubs) f();
    }
    this.changed();
  }

  private ftCycle(band: string, mode: 'ft8' | 'ft4', dialHz: number, periodMs: number, raw: Extract<Extract<FromCore, { type: 'cycle' }>['found'], { ft: unknown }>['ft']): number[] {
    const found: FtDecode[] = [];
    for (const d of raw) {
      const x0: FtDecode = { id: newId(), periodMs, mode, dialHz, ...d };
      this.ft.push(x0);
      found.push(x0);
      const x = senderOf(d.message);
      if (x.grid) grids.learn(x.call, x.grid);
      // (a decode the decoder doubts is no one heard)
      if (x.call && x.call !== '...' && !d.lowConfidence)
        this.heard.add({ call: x.call, band, mode, grid: x.grid || grids.gridOf(x.call), hz: dialHz + d.freq, snr: Math.round(d.snr), at: periodMs });
    }
    this.trim(this.ft);
    toldCycle({ band, mode: MODE[mode].name as 'FT8' | 'FT4', dialHz, periodMs, ft: found, wspr: [] });
    this.env.report({
      mode: MODE[mode].name as 'FT8' | 'FT4',
      receiverId: 0,
      dialHz,
      periodMs,
      ft: raw.map((x) => ({ snr: Math.round(x.snr), dt: x.dt, freq: x.freq, message: x.message, lowConfidence: x.lowConfidence })),
      wspr: [],
      psk: this.settings.psk,
      wsprnet: false,
      skimmer: true,
    });
    return raw.map((d) => Math.round(d.snr));
  }

  private wsprCycle(band: string, dialHz: number, periodMs: number, raw: Extract<Extract<FromCore, { type: 'cycle' }>['found'], { wspr: unknown }>['wspr']): number[] {
    const found: WsprDecode[] = [];
    for (const d of raw) {
      const x0: WsprDecode = { id: newWsprId(), periodMs, snr: Math.round(d.snr), dt: d.dt, freqMhz: d.freq, drift: d.drift, dialHz, message: d.message, call: d.callsign, grid: d.grid, dbm: d.power, line: d.allWsprLine };
      this.wspr.push(x0);
      found.push(x0);
      const call = d.callsign.replace(/[<>]/g, '');
      if (!call || call.includes('.')) continue;
      if (d.grid) grids.learn(call, d.grid);
      this.heard.add({ call, band, mode: 'wspr', grid: d.grid || grids.gridOf(call), hz: d.freq * 1e6, snr: Math.round(d.snr), at: periodMs });
    }
    this.trim(this.wspr);
    toldCycle({ band, mode: 'WSPR', dialHz, periodMs, ft: [], wspr: found });
    this.env.report({ mode: 'WSPR', receiverId: 0, dialHz, periodMs, ft: [], wspr: raw.map((d) => d.allWsprLine), psk: this.settings.psk, wsprnet: this.settings.wsprnet, skimmer: true });
    return raw.map((d) => Math.round(d.snr));
  }

  private trim(l: { periodMs: number }[]): void {
    const from = this.env.now() - RAW_MS;
    let n = Math.max(0, l.length - RAW_MAX);
    while (n < l.length && l[n]!.periodMs < from) n++;
    // (now and then, not one at a time)
    if (n > 500 || l.length > RAW_MAX) l.splice(0, n);
  }

  /** Falling behind: said once, until it has caught up. */
  private tell(): void {
    const l = this.timing.level();
    if (l === 'ok') this.told = false;
    else if (l === 'behind' && !this.told) {
      this.told = true;
      const m = MODES.filter((x) => this.timing.get(x.id).level === 'behind').map((x) => x.name);
      this.env.behind(`The skimmer’s ${m.join(' and ')} decoding is falling behind`);
    }
  }

  // ---- who reads it

  ftDecodes(): readonly FtDecode[] {
    return this.ft;
  }
  wsprDecodes(): readonly WsprDecode[] {
    return this.wspr;
  }
  onDecodes(f: () => void): () => void {
    this.decodeSubs.add(f);
    return () => this.decodeSubs.delete(f);
  }

  private changed(): void {
    this.view = null;
    for (const f of this.subs) f();
  }
  subscribe = (f: () => void): (() => void) => {
    this.subs.add(f);
    return () => this.subs.delete(f);
  };
  get = (): View =>
    (this.view ??= {
      settings: this.settings,
      state: !this.settings.on ? 'off' : this.radio === null ? 'no radio' : this.elsewhere ? 'elsewhere' : 'running',
      bands: this.bands,
      timing: Object.fromEntries(MODES.map((m) => [m.id, this.timing.get(m.id)])) as Record<SkimMode, ModeTiming>,
      level: this.timing.level(),
      figures: this.figures,
      threads: this.pool.threads,
      busy: this.pool.busiest(),
      kbps: this.kbps,
      error: this.error,
    });
}

/** A worker of the page's. */
const makeWorker: MakePort = (on, fail) => {
  const w = new Worker(new URL('./worker.ts', import.meta.url), { type: 'module', name: 'skimmer' });
  w.addEventListener('message', (e: MessageEvent) => on(e.data as FromCore));
  w.addEventListener('error', (e) => fail(e.message || 'the worker failed'));
  const at = (d: string) => new URL(`${import.meta.env.BASE_URL}${d}/`, location.href).href;
  w.postMessage({ type: 'init', ft: at('ft'), wspr: at('wspr') });
  return { post: (m, t) => w.postMessage(m, t ?? []), close: () => w.terminate() };
};

let one: Skimmer | null = null;
let notice: (text: string) => void = () => {};

/** A skimmer's decode cycle: its band, mode ('FT8', 'FT4', 'WSPR'), dial, period and what it found. */
export interface SkimCycle {
  band: string;
  mode: 'FT8' | 'FT4' | 'WSPR';
  dialHz: number;
  periodMs: number;
  ft: readonly FtDecode[];
  wspr: readonly WsprDecode[];
}
const cycleSubs = new Set<(c: SkimCycle) => void>();
/** Told each decode cycle of any skimmer of the page's (none made by asking). */
export function onSkimCycle(f: (c: SkimCycle) => void): () => void {
  cycleSubs.add(f);
  return () => void cycleSubs.delete(f);
}
function toldCycle(c: SkimCycle): void {
  for (const f of [...cycleSubs]) {
    try {
      f(c);
    } catch (e) {
      console.error('a skimmer cycle listener failed', e);
    }
  }
}

/** The page's. */
export function skimmer(): Skimmer {
  if (!one) {
    const s = (one = new Skimmer({
      make: makeWorker,
      cores: navigator.hardwareConcurrency || 4,
      now: () => Date.now(),
      report: reporting.cycle,
      behind: (t) => notice(t),
    }));
    setInterval(() => s.tick(), 1000);
    window.addEventListener('pagehide', () => s.settings.on && s.save());
  }
  return one;
}

export function onNotice(f: (text: string) => void): void {
  notice = f;
}
