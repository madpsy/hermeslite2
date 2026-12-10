// Analog meter geometry: a needle S-meter, and a cross-needle power/SWR meter (forward from the bottom-left pivot,
// reflected from the bottom-right; where they cross reads the SWR on printed curves). SVG units, y down.

export interface Pt {
  x: number;
  y: number;
}

/** The cross-needle face: W×H, the pivots D below it and E in from its sides, the scales at radius R. Forward
 * swings from FA0° to FA1° (from the +x axis, at the left pivot), reflected the mirror image; both deflect with the
 * square root of power (as a voltage-reading meter does), the reflected scale a quarter of the forward one. As on
 * the real thing the crossing runs down the SWR curves as power rises; chosen (a search over the geometry) for 50°
 * sweeps with the scales near the top and the crossings for 30–100 % deflection and SWR 1–3 on the face. */
export const CN = { W: 240, H: 140, D: 40, E: 40, R: 170, FA0: 70, FA1: 20, RA0: 70, RA1: 20, REV: 4 } as const;

const rad = (d: number) => (d * Math.PI) / 180;
export const leftPivot: Pt = { x: CN.E, y: CN.H + CN.D };
export const rightPivot: Pt = { x: CN.W - CN.E, y: CN.H + CN.D };

/** A needle's deflection (0..1) for `w` watts on a `full`-watt scale. */
export function deflection(w: number, full: number): number {
  if (!(w > 0) || !(full > 0)) return 0;
  return Math.sqrt(Math.min(1, w / full));
}

/** The forward needle's angle (degrees from +x, counter-clockwise) at deflection `f`. */
export const fwdAngle = (f: number) => CN.FA0 - (CN.FA0 - CN.FA1) * f;
/** The reflected needle's angle (degrees from +x): the mirror image. */
export const revAngle = (f: number) => 180 - (CN.RA0 - (CN.RA0 - CN.RA1) * f);

/** The point `r` from `p` along `deg`. */
export function along(p: Pt, deg: number, r: number): Pt {
  return { x: p.x + r * Math.cos(rad(deg)), y: p.y - r * Math.sin(rad(deg)) };
}

/** Where the needles cross for forward and reflected deflections `ff`, `fr`; null when parallel. */
export function crossing(ff: number, fr: number): Pt | null {
  const a = rad(fwdAngle(ff));
  const b = rad(revAngle(fr));
  const det = Math.sin(b - a);
  if (Math.abs(det) < 1e-9) return null;
  const t = ((rightPivot.x - leftPivot.x) * Math.sin(b)) / det;
  return along(leftPivot, fwdAngle(ff), t);
}

/** Reflected over forward power at an SWR. */
export const reflectedShare = (swr: number) => ((swr - 1) / (swr + 1)) ** 2;

/** The SWR an intersection stands for (from the two powers): what the curves print. */
export function swrOf(fwdW: number, revW: number): number {
  if (!(fwdW > 0)) return 1;
  const rho = Math.sqrt(Math.max(0, Math.min(0.999, revW / fwdW)));
  return (1 + rho) / (1 - rho);
}

/** A printed SWR curve: the crossings at that SWR for forward deflections from 0.12 to full (the reflected needle
 * on scale), on the face and inside both scales. */
export function swrCurve(swr: number, steps = 24): Pt[] {
  const out: Pt[] = [];
  const k = Math.sqrt(reflectedShare(swr) * CN.REV);
  for (let i = 0; i <= steps; i++) {
    const ff = 0.12 + ((1 - 0.12) * i) / steps;
    const fr = ff * k; // sqrt(rev/revFull) = sqrt(fwd·ρ²·REV/fwdFull)
    if (fr > 1) break;
    const p = crossing(ff, fr);
    const inside = p && Math.hypot(p.x - leftPivot.x, p.y - leftPivot.y) <= CN.R && Math.hypot(p.x - rightPivot.x, p.y - rightPivot.y) <= CN.R;
    if (p && inside && p.y >= 0 && p.y <= CN.H && p.x >= 0 && p.x <= CN.W) out.push(p);
  }
  return out;
}

/** The S-meter face: W×H, the pivot D below its bottom centre, the scale at radius R over ±SPAN°. */
export const SM = { W: 200, H: 92, D: 46, R: 120, SPAN: 42 } as const;
export const sPivot: Pt = { x: SM.W / 2, y: SM.H + SM.D };
/** The S-needle's angle (degrees from +x) at scale fraction `f` (0: S0, 1: S9+60). */
export const sAngle = (f: number) => 90 + SM.SPAN - 2 * SM.SPAN * Math.max(0, Math.min(1, f));
