// The RTTY receiver's worker (rttyworker.ts; textpool.ts): its WebAssembly, about 100 kB, from public/rtty/.

import type { RttyOpts } from './spec';
import { TextPool } from './textpool';

export type { PoolState } from './textpool';

export type FromRx =
  | { type: 'text'; key: string; gen: number; text: string; sure: string }
  | { type: 'lock'; key: string; gen: number; locked: boolean; reverse: boolean }
  | { type: 'status'; key: string; gen: number; state: number; hiHz: number; snrDb: number; reverse: boolean; quality: number; afcHz: number }
  | { type: 'found'; key: string; req: number; hz: number };

const pool = new TextPool<RttyOpts, FromRx>('RTTY', 'rtty', () => new Worker(new URL('./rttyworker.ts', import.meta.url), { type: 'module', name: 'rtty-receiver' }));

export const { poolState, onPoolState, open, audio, close } = pool;
export const set = (key: string, opts: RttyOpts): void => pool.setOpts(key, opts);

/** The higher tone of an RTTY pair within `range` Hz of `near` (from what it has heard): null, none. */
export async function find(key: string, near: number, range: number): Promise<number | null> {
  const a = await pool.ask(key, { type: 'find', near, range });
  return a?.type === 'found' && Number.isFinite(a.hz) ? a.hz : null;
}
