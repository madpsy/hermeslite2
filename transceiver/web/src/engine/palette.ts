// Waterfall palettes as 256-entry RGBA tables.
// Inferno: a 6th-order polynomial fit to matplotlib's table (public domain fit; matplotlib's maps are CC0).
// To be replaced by the published tables (M2), which this matches to within a few levels per channel.

const INFERNO = [
  [0.0002189403691192265, 0.001651004631001012, -0.01948089843709184],
  [0.1065134194856116, 0.5639564367884091, 3.932712388889277],
  [11.60249308247187, -3.972853965665698, -15.9423941062914],
  [-41.70399613139459, 17.43639888205313, 44.35414519872813],
  [77.162935699427, -33.40235894210092, -81.80730925738993],
  [-71.31942824499214, 32.62606426397723, 73.20951985803202],
  [25.13112622477341, -12.24266895238567, -23.07032500287172],
] as const;

function poly(c: readonly (readonly number[])[], t: number, ch: number): number {
  let v = 0;
  for (let k = c.length - 1; k >= 0; k--) v = v * t + c[k]![ch]!;
  return Math.min(1, Math.max(0, v));
}

export type PaletteName = 'inferno' | 'grey';

export function palette(name: PaletteName): Uint8Array {
  const out = new Uint8Array(256 * 4);
  for (let i = 0; i < 256; i++) {
    const t = i / 255;
    const rgb = name === 'grey' ? [t, t, t] : [poly(INFERNO, t, 0), poly(INFERNO, t, 1), poly(INFERNO, t, 2)];
    out[i * 4] = Math.round(rgb[0]! * 255);
    out[i * 4 + 1] = Math.round(rgb[1]! * 255);
    out[i * 4 + 2] = Math.round(rgb[2]! * 255);
    out[i * 4 + 3] = 255;
  }
  return out;
}
