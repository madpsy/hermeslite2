// Diversity's last minute, kept in the page from the states as they come (about five a second), and the arithmetic
// of what's drawn from it and from the state now: the meters' fitted scale, the two big figures and their colours,
// how alike A and B are, the SNR-gain chart (zero in the middle, each half on its own scale), the level chart's
// scale, the null's fading trail, the phase chart, B arriving late.

import type { DiversityState } from '../wire/gen/control_pb';
import { DivAuto } from '../wire/gen/control_pb';
import { padOf, polarOf, wellDb, type Polar } from './diversity';

/** One moment: seconds; the passband levels (dBm) and SNRs (dB) of A, B and what's heard; where Null would put the
 * weight, how deep one weight could go (dB against A), the weight in use; B's late blocks so far. */
export interface Sample {
  t: number;
  a: number;
  b: number;
  out: number;
  sa: number;
  sb: number;
  so: number;
  null: Polar | null;
  well: number;
  w: Polar | null;
  late: number;
}

/** How far back it goes (s). */
export const SPAN_S = 60;

export function sampleOf(s: DiversityState, t: number): Sample {
  const pad = padOf(s);
  return {
    t,
    a: s.levelADbm,
    b: s.levelBDbm,
    out: s.levelOutDbm,
    sa: s.snrADb,
    sb: s.snrBDb,
    so: s.snrOutDb,
    null: polarOf(s.nullPoint),
    well: pad ? wellDb(pad) : NaN,
    w: polarOf(s.weight),
    late: Number(s.bLate),
  };
}

/** A sample added (in place), what's older than the span let go. */
export function push(ring: Sample[], s: Sample): Sample[] {
  ring.push(s);
  let k = 0;
  while (k < ring.length && s.t - ring[k]!.t > SPAN_S) k++;
  if (k) ring.splice(0, k);
  return ring;
}

const fin = (v: number) => Number.isFinite(v);

// ---------------------------------------------------------------------------------------------------------------
// The meters and the figures

/** The bars' scale (dB): 10 dB under the quietest to 3 dB over the loudest, in 10 dB steps. */
export function barScale(vs: number[]): { lo: number; hi: number } {
  const ok = vs.filter(fin);
  if (!ok.length) return { lo: -140, hi: -60 };
  return { lo: Math.floor((Math.min(...ok) - 10) / 10) * 10, hi: Math.ceil((Math.max(...ok) + 3) / 10) * 10 };
}

/** A bar's fill (0..1) on that scale. */
export const barFill = (v: number, sc: { lo: number; hi: number }): number => (fin(v) ? Math.min(1, Math.max(0, (v - sc.lo) / (sc.hi - sc.lo))) : 0);

export type FigTone = 'ok' | 'warn' | 'plain' | 'muted';

/** What's heard against the better of A and B, in SNR (dB): Peak's figure. Green from +1, amber under −1; muted while
 * nulling (a big drop is the point then: what's heard more than 10 dB under A, or Null kept adjusting). */
export function snrGain(s: Pick<DiversityState, 'snrADb' | 'snrBDb' | 'snrOutDb' | 'levelADbm' | 'levelOutDbm'>, auto: DivAuto): { db: number; tone: FigTone } {
  const db = s.snrOutDb - Math.max(s.snrADb, s.snrBDb);
  const nulling = auto === DivAuto.DIV_NULL || s.levelOutDbm - s.levelADbm < -10;
  return { db, tone: !fin(db) ? 'muted' : nulling ? 'muted' : db >= 1 ? 'ok' : db >= -1 ? 'plain' : 'warn' };
}

/** What's heard against A, in level (dB): Null's figure. Green under −20 (a strong null), amber under −6. */
export function levelVsA(s: Pick<DiversityState, 'levelADbm' | 'levelOutDbm'>): { db: number; tone: FigTone } {
  const db = s.levelOutDbm - s.levelADbm;
  return { db, tone: !fin(db) ? 'muted' : db < -20 ? 'ok' : db < -6 ? 'warn' : 'plain' };
}

/** How alike A and B are (0..1): green from 99 %, amber from 90 %. */
export function alikeTone(coh: number): 'ok' | 'warn' | 'plain' {
  return coh >= 0.99 ? 'ok' : coh >= 0.9 ? 'warn' : 'plain';
}

/** The null that coherence allows (dB, negative): 1 − coherence. */
export const nullFromCoherence = (coh: number): number => 10 * Math.log10(Math.max(1 - Math.min(1, Math.max(0, coh)), 1e-12));

// ---------------------------------------------------------------------------------------------------------------
// The charts

/** The SNR gain over the last minute: [t, dB] where all three SNRs are known. */
export function gainSeries(ring: readonly Sample[]): [number, number][] {
  return ring.filter((h) => fin(h.sa) && fin(h.sb) && fin(h.so)).map((h) => [h.t, h.so - Math.max(h.sa, h.sb)]);
}

/** The gain chart's halves: zero in the middle, each half to its furthest point (at least 3 dB), up to 3 dB steps, so
 * a deep dip doesn't squash the gains above the line, nor the other way round. */
export function gainHalves(vs: number[]): { hi: number; lo: number } {
  const up = Math.max(3, ...vs.filter(fin));
  const down = Math.max(3, ...vs.filter(fin).map((v) => -v));
  return { hi: Math.ceil(up / 3) * 3, lo: -Math.ceil(down / 3) * 3 };
}

/** A gain's height on that chart: 0 at the middle, +1 the top, −1 the bottom (held inside). */
export function gainY(v: number, h: { hi: number; lo: number }): number {
  return v >= 0 ? Math.min(1, v / h.hi) : -Math.min(1, v / h.lo);
}

/** The level chart's scale: at least 30 dB, around the levels seen, in 10 dB steps (null when none). */
export function levelScale(ring: readonly Sample[]): { lo: number; hi: number } | null {
  let lo = Infinity;
  let hi = -Infinity;
  for (const h of ring)
    for (const v of [h.a, h.b, h.out])
      if (fin(v) && v > -250) {
        lo = Math.min(lo, v);
        hi = Math.max(hi, v);
      }
  if (lo > hi) return null;
  const mid = (lo + hi) / 2;
  const span = Math.max(30, hi - lo + 6);
  return { lo: Math.floor((mid - span / 2) / 10) * 10, hi: Math.ceil((mid + span / 2) / 10) * 10 };
}

/** Across a chart of width w: a moment's x, now at the right edge, a minute ago at the left. */
export const timeX = (t: number, tEnd: number, w: number): number => w - ((tEnd - t) / SPAN_S) * w;

/** The null's last ten seconds, oldest first, each with how strongly it's drawn (fading out with age). */
export function trail(ring: readonly Sample[], secs = 10): { p: Polar; alpha: number }[] {
  const end = ring.at(-1)?.t;
  if (end === undefined) return [];
  return ring.filter((h) => h.null && end - h.t <= secs).map((h) => ({ p: h.null!, alpha: (1 - (end - h.t) / secs) ** 2 * 0.9 }));
}

/** The phase chart: where the null's phase was (its dots, brighter the deeper it could go) and the phase in use (a line,
 * broken where it wraps round): each a list of [t, degrees] (the dots with their brightness). */
export function phaseSeries(ring: readonly Sample[]): { dots: [number, number, number][]; runs: [number, number][][] } {
  const dots = ring.filter((h) => h.null).map((h) => [h.t, h.null!.phaseDeg, Math.min(1, Math.max(0.2, -h.well / 20)) || 0.2] as [number, number, number]);
  const runs: [number, number][][] = [];
  let cur: [number, number][] = [];
  for (const h of ring) {
    if (!h.w || !Number.isFinite(h.w.gainDb)) continue;
    const last = cur.at(-1);
    if (last && Math.abs(h.w.phaseDeg - last[1]) >= 180) {
      runs.push(cur);
      cur = [];
    }
    cur.push([h.t, h.w.phaseDeg]);
  }
  if (cur.length) runs.push(cur);
  return { dots, runs };
}

/** B's blocks heard as A alone over the last ten seconds (the counter only grows). */
export function lateRecently(ring: readonly Sample[], secs = 10): number {
  const end = ring.at(-1);
  if (!end) return 0;
  const first = ring.find((h) => end.t - h.t <= secs) ?? end;
  return Math.max(0, end.late - first.late);
}
