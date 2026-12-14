// The skimmer's figures by band and mode: each cell's last cycle and its total since they were last reset. Kept with
// the session, so a reload doesn't lose them.

import { BANDS, MODES, modesOn, type SkimMode } from './modes';

export interface Cell {
  /** The last cycle's decodes, and when it began (ms since the epoch). */
  last: number;
  lastAt: number;
  /** Decodes, over how many cycles, and the most in one. */
  total: number;
  cycles: number;
  best: number;
  /** Cycles not decoded: too much of them never came (a transmission, a lost DDC, the link), or decoding was behind. */
  short: number;
  dropped: number;
  /** The weakest and strongest decode, dB; null: none yet. */
  lo: number | null;
  hi: number | null;
}

export const EMPTY: Cell = { last: 0, lastAt: 0, total: 0, cycles: 0, best: 0, short: 0, dropped: 0, lo: null, hi: null };

export interface Figures {
  since: number;
  cells: Record<string, Cell>;
}

export const KEY = 'hl2trx.skimmer.stats';
export const cellKey = (band: string, mode: SkimMode) => `${band}|${mode}`;

export function load(now: number): Figures {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? 'null') as Partial<Figures> | null;
    if (v && Number.isFinite(v.since) && v.cells && typeof v.cells === 'object') {
      const cells: Record<string, Cell> = {};
      for (const b of BANDS)
        for (const m of modesOn(b)) {
          const c = (v.cells as Record<string, Partial<Cell>>)[cellKey(b, m)];
          if (!c || typeof c !== 'object') continue;
          const n = (x: unknown) => (typeof x === 'number' && Number.isFinite(x) && x >= 0 ? x : 0);
          const db = (x: unknown) => (typeof x === 'number' && Number.isFinite(x) ? x : null);
          cells[cellKey(b, m)] = { last: n(c.last), lastAt: n(c.lastAt), total: n(c.total), cycles: n(c.cycles), best: n(c.best), short: n(c.short), dropped: n(c.dropped), lo: db(c.lo), hi: db(c.hi) };
        }
      return { since: v.since as number, cells };
    }
  } catch {
    /* (unreadable: from now) */
  }
  return { since: now, cells: {} };
}

export function save(f: Figures): void {
  try {
    localStorage.setItem(KEY, JSON.stringify(f));
  } catch {
    /* (storage blocked: kept for the page) */
  }
}

export function cell(f: Figures, band: string, mode: SkimMode): Cell {
  return f.cells[cellKey(band, mode)] ?? EMPTY;
}

function put(f: Figures, band: string, mode: SkimMode, c: Partial<Cell>): Figures {
  return { ...f, cells: { ...f.cells, [cellKey(band, mode)]: { ...cell(f, band, mode), ...c } } };
}

/** A cycle decoded: its decodes' SNRs. */
export function decoded(f: Figures, band: string, mode: SkimMode, periodMs: number, snrs: number[]): Figures {
  const c = cell(f, band, mode);
  const n = snrs.length;
  return put(f, band, mode, {
    last: n,
    lastAt: periodMs,
    total: c.total + n,
    cycles: c.cycles + 1,
    best: Math.max(c.best, n),
    lo: n ? Math.min(c.lo ?? Infinity, ...snrs) : c.lo,
    hi: n ? Math.max(c.hi ?? -Infinity, ...snrs) : c.hi,
  });
}

export function missed(f: Figures, band: string, mode: SkimMode, why: 'short' | 'dropped'): Figures {
  return put(f, band, mode, { [why]: cell(f, band, mode)[why] + 1 });
}

/** The cells' last cycles and totals added up. (`last`: FT8's cycles are 15 s, WSPR's two minutes: by mode it's one
 * moment's, by band it's each mode's latest.) */
export function sum(f: Figures, which: { band?: string; mode?: SkimMode }): { last: number; total: number } {
  let [last, total] = [0, 0];
  for (const b of BANDS)
    for (const m of MODES)
      if ((!which.band || which.band === b) && (!which.mode || which.mode === m.id)) {
        const c = cell(f, b, m.id);
        last += c.last;
        total += c.total;
      }
  return { last, total };
}
