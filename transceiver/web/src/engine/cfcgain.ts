// The CFC's graph: the gain it applies at each frequency now (from the server), and the most its settings allow.

export interface CfcPoint {
  hz: number;
  compressDb: number;
  postEqDb: number;
}

/** The server's points: evenly in log frequency from 50 Hz to 10 kHz (cfc.rs GAIN_LO, GAIN_HI). */
export const F_LO = 50;
export const F_HI = 10_000;
export const fAt = (x: number) => F_LO * (F_HI / F_LO) ** Math.min(1, Math.max(0, x));
export const xAt = (f: number) => Math.log(Math.min(F_HI, Math.max(F_LO, f)) / F_LO) / Math.log(F_HI / F_LO);

/** TxStatus.cfc_gains, dB: a byte each, (dB + 24) × 4. */
export const gains = (b: Uint8Array): Float32Array => Float32Array.from(b, (v) => v / 4 - 24);

/** A curve through the points at `f` (cfc.rs CfcSpec::curve): flat beyond the ends, linear between. */
export function curve(points: readonly CfcPoint[], f: number, val: (p: CfcPoint) => number): number {
  const p = [...points].sort((a, b) => a.hz - b.hz);
  if (!p.length) return 0;
  const i = p.findIndex((q) => q.hz > f);
  if (i === 0) return val(p[0]!);
  if (i < 0) return val(p[p.length - 1]!);
  const [a, b] = [p[i - 1]!, p[i]!];
  return val(a) + ((f - a.hz) / Math.max(1e-3, b.hz - a.hz)) * (val(b) - val(a));
}

/** The graph's scale, dB: always some room for what's held under 0, and the whole of what's set. */
export function scale(points: readonly CfcPoint[], preDb: number, eqDb: number | null): [number, number] {
  const most = points.map((p) => preDb + p.compressDb);
  const eq = eqDb === null ? [] : points.map((p) => eqDb + p.postEqDb);
  const up = (v: number) => Math.ceil(v / 6) * 6;
  return [-up(Math.max(6, ...eq.map((v) => -v))), up(Math.max(12, ...most, ...eq) + 1)];
}
