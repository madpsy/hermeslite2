// The RADE receivers in this page: one per receiver in RADE (its mode), in the main window whether or not the RADE
// panel shows. Each decodes the version the station uses (V1 or V2: the setting, `setVersion`), or both at once
// (`setBoth`): a decoder for each, the one that locks heard (its speech played, the transmitter answering in it:
// `onHeardIn`). Each hears its receiver's audio (rxtap: 48 kHz, as decoders do), takes it to 8 kHz for the decoders
// (radepool's worker), and gives the speech decoded to the player (App: audio.pushLocal, the receiver's own audio
// ducked while it's in sync). What they find out (sync, SNR, the offset, V2's mistune and clock, the callsigns read)
// is in useRade, the callsigns kept as the Heard list.

import type { Side } from './sideband';
import { create } from 'zustand';
import * as rxtap from '../rxtap';
import { decimate6, mono, type Decimate } from '../decoders/decimate';
import * as pool from './radepool';
import * as P from '../prefs';
import { addHeard, loadHeard, saveHeard, type Heard } from './heard';

export type { Heard };

/** A receiver's RADE receiver now: locked to a signal or not, and its SNR (3 kHz) and offset (Hz) while locked. */
export interface RadeStatus {
  sync: boolean;
  snr: number;
  offset: number;
  /** V2: the signal off by a carrier or more, which it can't follow: +1 too high (tune up), −1 too low; 0 neither. */
  mistune: number;
  /** V2: the transmitter's clock against ours, ppm, while locked (NaN: V1, or not locked). */
  ppm: number;
  /** The last callsign read ('' none yet), and when (ms). */
  call: string;
  callAt: number;
  /** The version of the signal locked to (not locked: the station's). */
  version: pool.RadeVersion;
}

export interface RadeStore {
  status: Record<number, RadeStatus>;
  heard: Heard[];
  /** The version's module: loading, ready, failed. */
  pool: pool.PoolState;
  /** Which RADE: 1 or 2 (the setting). */
  version: pool.RadeVersion;
  /** The sideband: auto, or the operator's (`sideband.ts`). */
  side: Side;
  /** Each receiver in RADE decodes V1 and V2 at once (the transmitter answering in the one heard), or only the
   *  station's version. */
  both: boolean;
  /** Counts the changes of version made for the operator (going to a station in the other): the window's V1/V2
   *  pulses at each, so the change is seen. */
  versionPulse: number;
  /** The bandwidth extension (FreeDV's 48 kHz speech): off spares a slow device its work. */
  bwe: boolean;
}

/** A retune further than this starts the receiver looking afresh (closer, it follows: it finds ±100 Hz). */
const SAME_HZ = 150;
/** The speech's jitter buffer, ms: it comes 120 ms at a time. */
export const SPEECH_TARGET_MS = 200;

export const useRade = create<RadeStore>(() => ({
  status: {},
  heard: typeof localStorage === 'undefined' ? [] : loadHeard(localStorage),
  pool: P.get('radeBoth') ? { state: 'idle' } : pool.poolState(P.get('radeVersion')),
  version: P.get('radeVersion'),
  versionPulse: 0,
  side: P.get('radeSide'),
  both: P.get('radeBoth'),
  bwe: P.get('radeBwe'),
}));

/** FreeDV's name for a version (FreeDV Reporter's mode). */
export const modeName = (v: pool.RadeVersion): string => (v === 2 ? 'RADEV2' : 'RADEV1');

/** The version a station's mode on FreeDV Reporter is (null: neither, or none yet). */
export function versionOf(mode: string): pool.RadeVersion | null {
  const m = mode.trim().toUpperCase();
  return m === 'RADEV2' ? 2 : m === 'RADEV1' ? 1 : null;
}

function putHeard(h: Omit<Heard, 'overs'>, again: boolean): void {
  const heard = addHeard(useRade.getState().heard, h, again);
  useRade.setState({ heard });
  saveHeard(localStorage, heard);
}

export function clearHeard(): void {
  useRade.setState({ heard: [] });
  saveHeard(localStorage, []);
}

/** The stream id a receiver's decoded speech plays as (apart from its own audio's, the receiver id). */
export const speechId = (rx: number): number => 0x10000 + rx;

/** Where the speech goes: (receiver, 48 kHz mono, discontinuity). */
type Player = (rx: number, x: Float32Array, discontinuity: boolean) => void;
let player: Player = () => {};
export function setPlayer(p: Player): void {
  player = p;
}

const callWatchers = new Set<(rx: number, call: string, snr: number, mode: string) => void>();
/** Called with each callsign read, and the mode it was read in (FreeDV Reporter's receive reports). */
export function onCall(fn: (rx: number, call: string, snr: number, mode: string) => void): () => void {
  callWatchers.add(fn);
  return () => void callWatchers.delete(fn);
}

const syncWatchers = new Set<() => void>();
/** Called when a receiver comes into or out of sync, or starts or stops (the mix follows). */
export function onSync(fn: () => void): () => void {
  syncWatchers.add(fn);
  return () => void syncWatchers.delete(fn);
}
const syncChanged = () => {
  for (const f of [...syncWatchers]) f();
};

let keys = 0;

const NO_STATUS: RadeStatus = { sync: false, snr: NaN, offset: NaN, mistune: 0, ppm: NaN, call: '', callAt: 0, version: 1 };

/** One version's decoder of a receiver, and what it last said. */
interface Decoder {
  key: string;
  version: pool.RadeVersion;
  sync: boolean;
  snr: number;
  offset: number;
  mistune: number;
  ppm: number;
  /** The callsign read since it last locked (V2 reads it again every few seconds: one over). */
  callThisSync: string;
}

/** The versions a receiver decodes: both, or the station's. */
const versionsNow = (): pool.RadeVersion[] => (useRade.getState().both ? [1, 2] : [useRade.getState().version]);

class Instance {
  private readonly dec: Decimate = decimate6();
  private gen = 0;
  private dial: number;
  private fresh = true;
  private readonly decoders = new Map<pool.RadeVersion, Decoder>();
  /** The decoder heard: the one locked (the first to lock while both are), whose speech plays. */
  private active: pool.RadeVersion | null = null;
  /** The decoder last heard (its last speech, which comes after it loses sync, still played). */
  private last: pool.RadeVersion | null = null;
  private readonly offTap: () => void;

  constructor(
    readonly rx: number,
    private readonly dialNow: () => number,
  ) {
    this.dial = dialNow();
    setStatus(rx, { ...NO_STATUS, version: useRade.getState().version });
    this.decode(versionsNow());
    this.offTap = rxtap.listen(rx, (data, ch) => this.feed(data, ch));
  }

  /** Decoding these versions from now: a decoder for each one new, those no longer wanted closed. */
  decode(vs: pool.RadeVersion[]): void {
    for (const [v, d] of this.decoders) {
      if (vs.includes(v)) continue;
      pool.close(d.key);
      this.decoders.delete(v);
      if (this.active === v || this.last === v) {
        this.active = this.last = null;
        this.fresh = true;
      }
    }
    for (const v of vs) {
      if (this.decoders.has(v)) continue;
      const d: Decoder = { key: `rade${++keys}`, version: v, sync: false, snr: NaN, offset: NaN, mistune: 0, ppm: NaN, callThisSync: '' };
      this.decoders.set(v, d);
      pool.open(d.key, useRade.getState().bwe, (m) => this.take(d, m), v);
    }
    this.show();
  }

  private feed(data: Float32Array, channels: number): void {
    const d = this.dialNow();
    if (Math.abs(d - this.dial) > SAME_HZ) this.gen++;
    this.dial = d;
    const x = this.dec.process(mono(data, channels));
    // (each decoder its own copy: the pool copies what it's given)
    for (const dec of this.decoders.values()) pool.audio(dec.key, this.gen, x);
  }

  /** The status shown: the decoder heard's while it's locked; else looking (V2's mistune, if it has one). */
  private show(): void {
    const was = useRade.getState().status[this.rx] ?? NO_STATUS;
    const a = this.active === null ? undefined : this.decoders.get(this.active);
    const v2 = this.decoders.get(2);
    const s: RadeStatus = a?.sync
      ? { ...was, sync: true, snr: a.snr, offset: a.offset, mistune: a.mistune, ppm: a.ppm, version: a.version }
      : { ...was, sync: false, snr: NaN, offset: NaN, mistune: v2?.mistune ?? 0, ppm: NaN, version: useRade.getState().version };
    setStatus(this.rx, s);
    if (was.sync !== s.sync) syncChanged();
  }

  private take(d: Decoder, m: pool.FromRx): void {
    if (this.decoders.get(d.version) !== d) return;
    if (m.type === 'speech') {
      const heard = this.active ?? this.last ?? (this.decoders.size === 1 ? d.version : null);
      if (heard !== d.version) return;
      player(this.rx, m.x, this.fresh);
      this.fresh = false;
    } else if (m.type === 'status') {
      const locked = m.sync && !d.sync;
      Object.assign(d, { sync: m.sync, snr: m.snr, offset: m.offset, mistune: m.mistune, ppm: m.ppm });
      if (!m.sync) d.callThisSync = '';
      if (this.active === d.version && !m.sync) {
        // (lost: the other, if it's locked, heard from now)
        const other = [...this.decoders.values()].find((x) => x !== d && x.sync);
        this.active = other?.version ?? null;
        this.last = d.version;
        this.fresh = true;
        if (other) heardIn(this.rx, other.version);
      } else if (locked && (this.active === null || !this.decoders.get(this.active)?.sync)) {
        this.active = this.last = d.version;
        this.fresh = true;
        heardIn(this.rx, d.version);
      }
      this.show();
    } else if (m.type === 'call') {
      const at = Date.now();
      const was = useRade.getState().status[this.rx];
      if (was) setStatus(this.rx, { ...was, call: m.call, callAt: at });
      const mode = modeName(d.version);
      putHeard({ call: m.call, at, snr: m.snr, offset: m.offset, hz: this.dial, mode }, d.version === 2 && d.callThisSync === m.call);
      d.callThisSync = m.call;
      for (const f of [...callWatchers]) f(this.rx, m.call, m.snr, mode);
    }
  }

  bwe(on: boolean): void {
    for (const d of this.decoders.values()) pool.setBwe(d.key, on);
  }

  close(): void {
    this.offTap();
    for (const d of this.decoders.values()) pool.close(d.key);
    this.decoders.clear();
    const { [this.rx]: _, ...rest } = useRade.getState().status;
    useRade.setState({ status: rest });
  }
}

const heardWatchers = new Set<(rx: number, version: pool.RadeVersion) => void>();
/** Called when a receiver decoding both versions locks to a signal in one (App: the transmitter answers in it). */
export function onHeardIn(fn: (rx: number, version: pool.RadeVersion) => void): () => void {
  heardWatchers.add(fn);
  return () => void heardWatchers.delete(fn);
}
function heardIn(rx: number, v: pool.RadeVersion): void {
  if (!useRade.getState().both) return;
  for (const f of [...heardWatchers]) f(rx, v);
}

function setStatus(rx: number, s: RadeStatus): void {
  useRade.setState({ status: { ...useRade.getState().status, [rx]: s } });
}

const live = new Map<number, Instance>();

/** The receivers in RADE now (`rade`), each with its dial: their receivers started, the others' stopped. */
export function sync(rade: number[], dial: (rx: number) => number): void {
  let changed = false;
  for (const [rx, inst] of live) {
    if (rade.includes(rx)) continue;
    inst.close();
    live.delete(rx);
    changed = true;
  }
  for (const rx of rade) {
    if (live.has(rx)) continue;
    live.set(rx, new Instance(rx, () => dial(rx)));
    changed = true;
  }
  if (changed) syncChanged();
}

/** A receiver in RADE (decoding here). */
export const running = (rx: number): boolean => live.has(rx);

/** A receiver in RADE and locked to a signal now. */
export const inSync = (rx: number): boolean => live.has(rx) && useRade.getState().status[rx]?.sync === true;

/** The modules in use: both versions' while decoding both (failed if either did, loading while either is). */
function poolNow(): pool.PoolState {
  const s = useRade.getState();
  if (!s.both) return pool.poolState(s.version);
  const a = pool.poolState(1);
  const b = pool.poolState(2);
  if (a.state === 'error') return a;
  if (b.state === 'error') return b;
  if (a.state === 'ready' && b.state === 'ready') return a;
  return a.state === 'idle' && b.state === 'idle' ? a : { state: 'loading' };
}
pool.onPoolState(() => useRade.setState({ pool: poolNow() }));

/** The version the station uses: the transmitter's, and the receivers' unless they decode both (theirs start again
 *  with it). `pulse`: changed for the operator, not by them (the V1/V2 buttons pulse). Whether it changed. */
export function setVersion(v: pool.RadeVersion, pulse = false): boolean {
  if (v === useRade.getState().version) return false;
  P.put('radeVersion', v);
  useRade.setState((s) => ({ version: v, versionPulse: s.versionPulse + (pulse ? 1 : 0) }));
  useRade.setState({ pool: poolNow() });
  for (const inst of live.values()) inst.decode(versionsNow());
  syncChanged();
  return true;
}

/** Decoding both versions at once, or only the station's. */
export function setBoth(on: boolean): void {
  if (on === useRade.getState().both) return;
  P.put('radeBoth', on);
  useRade.setState({ both: on });
  useRade.setState({ pool: poolNow() });
  for (const inst of live.values()) inst.decode(versionsNow());
  syncChanged();
}

/** The sideband: auto, or always USB or LSB (the receivers in RADE put on it: App). */
export function setSide(s: Side): void {
  if (s === useRade.getState().side) return;
  P.put('radeSide', s);
  useRade.setState({ side: s });
}

export function setBwe(on: boolean): void {
  useRade.setState({ bwe: on });
  P.put('radeBwe', on);
  for (const inst of live.values()) inst.bwe(on);
}
