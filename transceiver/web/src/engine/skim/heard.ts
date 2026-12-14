// Who the skimmer has heard: one record a station, band and mode, whatever the rate of decodes. What its map and table
// are drawn from. Any mode can make one; nothing here is FT8's or WSPR's. In memory, the most recent 10,000.

import type { SkimMode } from './modes';

export interface Heard {
  call: string;
  band: string;
  mode: SkimMode;
  /** Its locator, '' until it has sent one. */
  grid: string;
  hz: number;
  /** The last and the best, dB. */
  snr: number;
  best: number;
  count: number;
  /** First and last heard: the start of the period, ms since the epoch. */
  first: number;
  at: number;
}

export const MAX = 10_000;

export class HeardList {
  // (in order of when they were last heard: the oldest is the first)
  private m = new Map<string, Heard>();
  /** Goes up with every change. */
  version = 0;

  add(x: { call: string; band: string; mode: SkimMode; grid: string; hz: number; snr: number; at: number }): void {
    const key = `${x.call}|${x.band}|${x.mode}`;
    const was = this.m.get(key);
    this.m.delete(key);
    this.m.set(key, {
      ...x,
      grid: x.grid || was?.grid || '',
      best: Math.max(x.snr, was?.best ?? -Infinity),
      count: (was?.count ?? 0) + 1,
      first: was?.first ?? x.at,
      at: Math.max(x.at, was?.at ?? 0),
    });
    if (this.m.size > MAX) this.m.delete(this.m.keys().next().value!);
    this.version++;
  }

  /** Newest last. */
  all(): Heard[] {
    return [...this.m.values()];
  }

  get size(): number {
    return this.m.size;
  }

  clear(): void {
    this.m.clear();
    this.version++;
  }
}
