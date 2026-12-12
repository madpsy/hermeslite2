// Whether a decoder of timed cycles (FT8, FT4, WSPR) keeps up: each cycle's time from its last sample to its decodes
// being in, against the mode's period. Over it (or a cycle dropped, a newer one having overtaken it) is behind; over
// three quarters of it, three cycles running, is close. Four good cycles clear either. For the receivers' decoders
// and the skimmer's modes.

export type Level = 'ok' | 'close' | 'behind';

export interface PaceState {
  /** The last cycle's, ms (the slowest band's so far); null: none yet. */
  ms: number | null;
  level: Level;
  /** Who had cycles dropped in the last ten minutes (the skimmer's bands), and how many cycles. */
  bands: string[];
  dropped: number;
}

export const NO_PACE: PaceState = { ms: null, level: 'ok', bands: [], dropped: 0 };

interface Rec {
  periodMs: number;
  worst: number;
  dropped: string[];
}

const KEEP_MS = 600_000;
const CLEAR = 4;
const CLOSE = 0.75;
const CLOSE_RUN = 3;

export class Pace {
  private recs: Rec[] = [];

  /** `P`: the mode's period, ms. */
  constructor(private readonly P: number) {}

  private rec(periodMs: number): Rec {
    const l = this.recs;
    let r = l.find((x) => x.periodMs === periodMs);
    if (!r) {
      l.push((r = { periodMs, worst: 0, dropped: [] }));
      l.sort((a, b) => a.periodMs - b.periodMs);
      while (l.length > CLEAR && l[0]!.periodMs < periodMs - KEEP_MS) l.shift();
    }
    return r;
  }

  /** Decodes in (or not yet: how long it has been so far), `ms` after the last sample. */
  took(periodMs: number, ms: number): void {
    const r = this.rec(periodMs);
    r.worst = Math.max(r.worst, ms);
  }

  dropped(periodMs: number, who = ''): void {
    const r = this.rec(periodMs);
    if (!r.dropped.includes(who)) r.dropped.push(who);
  }

  get(): PaceState {
    const l = this.recs;
    const last = l[l.length - 1];
    if (!last) return NO_PACE;
    const behind = l.slice(-CLEAR).some((r) => r.worst > this.P || r.dropped.length > 0);
    // (close: three running, and not since cleared by four good ones)
    let close = false;
    let run = 0;
    let good = 0;
    for (const r of l) {
      if (r.worst > CLOSE * this.P) [run, good] = [run + 1, 0];
      else [run, good] = [0, good + 1];
      if (run >= CLOSE_RUN) close = true;
      if (good >= CLEAR) close = false;
    }
    const inTen = l.filter((r) => r.periodMs >= last.periodMs - KEEP_MS);
    return {
      // (the one in hand has only begun: the one before it says more, unless this is slower already)
      ms: last.worst > 0 ? last.worst : (l[l.length - 2]?.worst ?? null),
      level: behind ? 'behind' : close ? 'close' : 'ok',
      bands: [...new Set(inTen.flatMap((r) => r.dropped))],
      dropped: inTen.reduce((n, r) => n + r.dropped.length, 0),
    };
  }
}

/** A decoder's pace in words for its window: null while it keeps up. */
export function paceText(p: PaceState, name: string, periodMs: number, depth: number): string | null {
  if (p.level === 'ok') return null;
  const took = p.ms ? `${(p.ms / 1000).toFixed(1)} s of its ${periodMs / 1000} s` : '';
  const what =
    p.level === 'behind'
      ? `${name} decoding is falling behind${took ? `: ${took}` : ''}${p.dropped ? `; ${p.dropped} cycle${p.dropped === 1 ? '' : 's'} dropped in 10 minutes` : ''}.`
      : `${name} decoding takes ${took}: close to falling behind.`;
  return `${what} ${depth > 1 ? `Try depth ${depth - 1}.` : 'Try fewer decoders at once.'}`;
}
