// The PSK receivers' worker (pskworker.ts; textpool.ts): their WebAssembly, about 130 kB, from public/psk/.

import type { PskMode, PskOpts } from './spec';
import { TextPool } from './textpool';

/** What a signal idling shows of how cleanly it's sent: its third-order products, dB; `best`: lost in the noise, so
 * it's at least this clean. */
export interface Imd {
  db: number;
  best: boolean;
}

/** A signal in the passband, as its own receiver has it now. */
export interface Heard {
  id: number;
  hz: number;
  snrDb: number;
  /** 2 being read. */
  state: number;
  mode: PskMode;
  reverse: boolean;
  imd: Imd | null;
}

export type FromPsk =
  | { type: 'text'; key: string; gen: number; text: string; sure: string }
  | { type: 'lock'; key: string; gen: number; locked: boolean; reverse: boolean }
  | { type: 'status'; key: string; gen: number; state: number; hz: number; snrDb: number; reverse: boolean; quality: number; imd: Imd | null; really: PskMode | null }
  /** The passband's signals: those there now, and what each has said since the last (`fresh`: from here on only). */
  | { type: 'band'; key: string; dial: number; heard: Heard[]; said: { id: number; fresh: boolean; text: string; sure: string }[] }
  | { type: 'found'; key: string; req: number; hz: number; mode: PskMode | null };

const pool = new TextPool<PskOpts, FromPsk>('PSK', 'psk', () => new Worker(new URL('./pskworker.ts', import.meta.url), { type: 'module', name: 'psk-receiver' }));

export const { poolState, onPoolState, open, close } = pool;

/** New settings; a new frequency or mode is another reading (`gen`), from `seconds` ago. */
export const set = (key: string, opts: PskOpts, gen: number, seconds: number): void => pool.setOpts(key, opts, { gen, seconds });

/** The receiver goes on from signal `id` of the passband's, as it's being read (its reading `gen`). */
export const pick = (key: string, id: number, opts: PskOpts, gen: number): void => pool.setOpts(key, opts, { gen, seconds: 0, pick: id });

/** `dial`: the reading that began with the dial where it is (another: every signal is forgotten). */
export const audio = (key: string, dial: number, x: Float32Array): void => pool.audio(key, dial, x);

/** The PSK signal nearest `near`, within `range` Hz: null, none. */
export async function find(key: string, near: number, range: number): Promise<{ hz: number; mode: PskMode | null } | null> {
  const a = await pool.ask(key, { type: 'find', near, range });
  return a?.type === 'found' && Number.isFinite(a.hz) ? { hz: a.hz, mode: a.mode } : null;
}
