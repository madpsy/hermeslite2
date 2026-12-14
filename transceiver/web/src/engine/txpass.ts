// The TX audio passband graph: the passband's sharp edges (nothing outside them goes on air) and the pre-filter's
// high-pass and low-pass with their slopes; the curve itself comes from the server (the chain's own filters).

export type ShapeKind = 'band' | 'high' | 'low' | 'off';
export type Pre = { hp: number; hpo: number; lp: number; lpo: number };
export type Curve = { hz: number[]; db: number[] };

/** Slopes offered: a Butterworth's order, 6 dB an octave each. */
export const ORDERS = [1, 2, 3, 4, 5, 6, 7, 8];
export const slopeText = (order: number) => `${order * 6} dB/oct`;

export const F_MIN = 20;
export const DB_MIN = -60;

/** Frequency ↔ x (0..1), logarithmic from 20 Hz to `top`. */
export const fx = (f: number, top: number) => Math.log(Math.max(f, F_MIN) / F_MIN) / Math.log(top / F_MIN);
export const xf = (x: number, top: number) => F_MIN * (top / F_MIN) ** Math.min(1, Math.max(0, x));
/** dB ↔ y (0 at the top, 1 at the floor). */
export const dy = (db: number) => Math.min(1, Math.max(0, db / DB_MIN));

/** Which shaping filters are on. */
export function shapeOf(p: Pre): ShapeKind {
  return p.hp > 0 && p.lp > 0 ? 'band' : p.hp > 0 ? 'high' : p.lp > 0 ? 'low' : 'off';
}

/** The pre-filter for a shape: a filter turned on gets its last corner back (or one near the passband's edge). */
export function withShape(kind: ShapeKind, p: Pre, last: { hp: number; lp: number }, pass: [number, number]): Pre {
  const hpOn = kind === 'band' || kind === 'high';
  const lpOn = kind === 'band' || kind === 'low';
  const hp = hpOn ? p.hp || last.hp || clamp(Math.round(pass[0] * 0.7), 20, 1000) : 0;
  const lp = lpOn ? p.lp || last.lp || clamp(Math.round(pass[1]), 1000, 12000) : 0;
  return { ...p, hp, lp };
}

export const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

/** Where the curve crosses `level` dB going up and coming down (linear between points): what passes. */
export function passesAt(c: Curve, level = -6): [number, number] | null {
  const i = c.db.findIndex((d) => d >= level);
  if (i < 0) return null;
  let j = c.db.length - 1;
  while (j > i && c.db[j]! < level) j--;
  const cross = (a: number, b: number) => {
    const [da, db] = [c.db[a]!, c.db[b]!];
    const t = db === da ? 0 : (level - da) / (db - da);
    return c.hz[a]! * (c.hz[b]! / c.hz[a]!) ** t;
  };
  const lo = i === 0 ? c.hz[0]! : cross(i - 1, i);
  const hi = j === c.db.length - 1 ? c.hz[j]! : cross(j, j + 1);
  return [lo, hi];
}

/** A dragged line's value, kept in its range: the passband's edges at least 200 Hz apart. */
export function dragValue(which: 'lo' | 'hi' | 'hp' | 'lp', f: number, lo: number, hi: number, am: boolean): number {
  switch (which) {
    case 'lo':
      return Math.round(clamp(f, 30, Math.min(1000, hi - 200)) / 10) * 10;
    case 'hi':
      return Math.round(clamp(f, Math.max(am ? 1000 : 1500, lo + 200), am ? 10000 : 6000) / 50) * 50;
    case 'hp':
      return Math.round(clamp(f, 20, 1000) / 5) * 5;
    case 'lp':
      return Math.round(clamp(f, 1000, 12000) / 50) * 50;
  }
}

export async function response(mode: string, lo: number, hi: number, p: Pre, top: number, n = 200): Promise<Curve> {
  const q = new URLSearchParams({ mode, lo: `${lo}`, hi: `${hi}`, hp: `${p.hp}`, hpo: `${p.hpo}`, lp: `${p.lp}`, lpo: `${p.lpo}`, fmax: `${top}`, n: `${n}` });
  const r = await fetch(`/api/tx/response?${q}`, { cache: 'no-store' });
  if (!r.ok) throw new Error(`the server said ${r.status}`);
  return (await r.json()) as Curve;
}

export const hzText = (f: number) => (f >= 1000 ? `${(f / 1000).toFixed(f >= 10000 ? 0 : 2).replace(/\.?0+$/, '')} kHz` : `${Math.round(f)} Hz`);
