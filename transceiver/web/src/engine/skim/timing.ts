// Whether the skimmer's decoding keeps up, by mode (engine/pace.ts): each cycle's time is its last band's.

import { Pace, NO_PACE, type Level, type PaceState } from '../pace';
import { MODE, MODES, type SkimMode } from './modes';
import { MAX_THREADS, type SkimSettings } from './settings';

export type { Level, PaceState as ModeTiming };

export class Timing {
  private modes = new Map<SkimMode, Pace>();

  private of(mode: SkimMode): Pace {
    let p = this.modes.get(mode);
    if (!p) this.modes.set(mode, (p = new Pace(MODE[mode].periodMs)));
    return p;
  }

  /** A band's decodes in (or not yet: how long it has been so far), `ms` after its last sample. */
  took(mode: SkimMode, periodMs: number, ms: number): void {
    this.of(mode).took(periodMs, ms);
  }

  dropped(mode: SkimMode, band: string, periodMs: number): void {
    this.of(mode).dropped(periodMs, band);
  }

  get(mode: SkimMode): PaceState {
    return this.modes.get(mode)?.get() ?? NO_PACE;
  }

  clear(mode?: SkimMode): void {
    if (mode) this.modes.delete(mode);
    else this.modes.clear();
  }

  /** The worst of them. */
  level(): Level {
    const l = MODES.map((m) => this.get(m.id).level);
    return l.includes('behind') ? 'behind' : l.includes('close') ? 'close' : 'ok';
  }
}

export interface Fix {
  text: string;
  to: SkimSettings;
}

/** What would help a mode that's behind, the least loss first: more threads, a lower depth, its last band dropped. */
export function fixes(s: SkimSettings, mode: SkimMode, threads: number, cores: number): Fix[] {
  const out: Fix[] = [];
  const on = s.bands.filter((b) => b.modes.includes(mode));
  const chans = s.bands.reduce((n, b) => n + b.modes.length, 0);
  // (no more than one a channel, and one left for the page)
  if (threads < Math.min(chans, MAX_THREADS, cores - 1)) out.push({ text: `${threads + 1} threads`, to: { ...s, threads: threads + 1 } });
  if (s.depth[mode] > 1) out.push({ text: `${MODE[mode].name} at depth ${s.depth[mode] - 1}`, to: { ...s, depth: { ...s.depth, [mode]: s.depth[mode] - 1 } } });
  const last = on[on.length - 1];
  if (on.length > 1 && last)
    out.push({ text: `no ${MODE[mode].name} on ${last.band} m`, to: { ...s, bands: s.bands.map((b) => (b === last ? { ...b, modes: b.modes.filter((m) => m !== mode) } : b)) } });
  return out;
}
