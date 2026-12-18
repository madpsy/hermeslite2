// The RADE receivers in this page: one per receiver in RADE (its mode), in the main window whether or not the RADE
// panel shows. Each hears its receiver's audio (rxtap: 48 kHz, as decoders do), takes it to 8 kHz for the decoder
// (radepool's worker), and gives the speech decoded to the player (App: audio.pushLocal, the receiver's own audio
// ducked while it's in sync). What they find out (sync, SNR, the offset, the callsigns read from ends of over) is
// in useRade, the callsigns kept as the Heard list.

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
  /** The last callsign read ('' none yet), and when (ms). */
  call: string;
  callAt: number;
}

export interface RadeStore {
  status: Record<number, RadeStatus>;
  heard: Heard[];
  pool: pool.PoolState;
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
  pool: pool.poolState(),
  bwe: P.get('radeBwe'),
}));

pool.onPoolState(() => useRade.setState({ pool: pool.poolState() }));

function putHeard(h: Omit<Heard, 'overs'>): void {
  const heard = addHeard(useRade.getState().heard, h);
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

const callWatchers = new Set<(rx: number, call: string, snr: number) => void>();
/** Called with each callsign read from an end of over (FreeDV Reporter's receive reports). */
export function onCall(fn: (rx: number, call: string, snr: number) => void): () => void {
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

class Instance {
  private readonly key = `rade${++keys}`;
  private readonly dec: Decimate = decimate6();
  private gen = 0;
  private dial: number;
  private fresh = true;
  private readonly offTap: () => void;

  constructor(
    readonly rx: number,
    private readonly dialNow: () => number,
  ) {
    this.dial = dialNow();
    pool.open(this.key, useRade.getState().bwe, (m) => this.take(m));
    this.offTap = rxtap.listen(rx, (data, ch) => this.feed(data, ch));
    setStatus(rx, { sync: false, snr: NaN, offset: NaN, call: '', callAt: 0 });
  }

  private feed(data: Float32Array, channels: number): void {
    const d = this.dialNow();
    if (Math.abs(d - this.dial) > SAME_HZ) this.gen++;
    this.dial = d;
    pool.audio(this.key, this.gen, this.dec.process(mono(data, channels)));
  }

  private take(m: pool.FromRx): void {
    if (m.type === 'speech') {
      player(this.rx, m.x, this.fresh);
      this.fresh = false;
    } else if (m.type === 'status') {
      const was = useRade.getState().status[this.rx];
      setStatus(this.rx, { ...(was ?? { call: '', callAt: 0 }), sync: m.sync, snr: m.snr, offset: m.offset });
      if (!m.sync) this.fresh = true;
      if (was?.sync !== m.sync) syncChanged();
    } else if (m.type === 'call') {
      const at = Date.now();
      const was = useRade.getState().status[this.rx];
      if (was) setStatus(this.rx, { ...was, call: m.call, callAt: at });
      putHeard({ call: m.call, at, snr: m.snr, offset: m.offset, hz: this.dial });
      for (const f of [...callWatchers]) f(this.rx, m.call, m.snr);
    }
  }

  bwe(on: boolean): void {
    pool.setBwe(this.key, on);
  }

  close(): void {
    this.offTap();
    pool.close(this.key);
    const { [this.rx]: _, ...rest } = useRade.getState().status;
    useRade.setState({ status: rest });
  }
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

export function setBwe(on: boolean): void {
  useRade.setState({ bwe: on });
  P.put('radeBwe', on);
  for (const inst of live.values()) inst.bwe(on);
}
