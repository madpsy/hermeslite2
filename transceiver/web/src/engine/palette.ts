// Waterfall palettes as 256-entry RGBA tables: every waterfall and the spectrogram is drawn with the one chosen in the
// Colours menu (ui/Colours.tsx).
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

/** The others: control points (0..1, then R, G, B), straight lines between them. Each gets lighter all the way up, or
 * (Turbo, Classic) goes through its hues in an order known from other receivers. */
const STOPS = {
  turbo: [
    [0, 48, 18, 59],
    [0.13, 70, 107, 227],
    [0.25, 54, 168, 237],
    [0.38, 42, 217, 184],
    [0.5, 118, 244, 112],
    [0.63, 200, 246, 56],
    [0.75, 253, 197, 39],
    [0.88, 245, 111, 25],
    [1, 122, 4, 3],
  ],
  viridis: [
    [0, 68, 1, 84],
    [0.25, 59, 82, 139],
    [0.5, 33, 145, 140],
    [0.75, 94, 201, 98],
    [1, 253, 231, 37],
  ],
  magma: [
    [0, 0, 0, 4],
    [0.25, 81, 18, 124],
    [0.5, 183, 55, 121],
    [0.75, 252, 137, 97],
    [1, 252, 253, 191],
  ],
  classic: [
    [0, 0, 0, 0],
    [0.2, 0, 0, 140],
    [0.4, 0, 160, 220],
    [0.62, 240, 230, 60],
    [0.82, 240, 90, 30],
    [1, 255, 255, 255],
  ],
  mono: [
    [0, 4, 5, 8],
    [1, 245, 248, 255],
  ],
  ice: [
    [0, 4, 8, 16],
    [0.35, 12, 66, 104],
    [0.7, 62, 180, 208],
    [1, 226, 250, 255],
  ],
  radar: [
    [0, 2, 10, 5],
    [0.3, 6, 54, 24],
    [0.55, 12, 122, 46],
    [0.78, 46, 200, 78],
    [0.92, 130, 240, 132],
    [1, 226, 255, 226],
  ],
} as const satisfies Record<string, readonly (readonly [number, number, number, number])[]>;

export type PaletteName = 'inferno' | keyof typeof STOPS;

/** In the menu's order: its name, and what it's like. */
export const PALETTES: readonly { id: PaletteName; name: string; note: string }[] = [
  { id: 'inferno', name: 'Inferno', note: 'black, purple, orange, pale yellow' },
  { id: 'magma', name: 'Magma', note: 'black, purple, pink, cream' },
  { id: 'viridis', name: 'Viridis', note: 'purple, teal, yellow' },
  { id: 'turbo', name: 'Turbo', note: 'the whole rainbow' },
  { id: 'classic', name: 'Classic', note: 'black, blue, cyan, yellow, white, as SDR waterfalls have long looked' },
  { id: 'ice', name: 'Ice', note: 'near-black to pale blue' },
  { id: 'radar', name: 'Radar', note: 'near-black to pale green' },
  { id: 'mono', name: 'Mono', note: 'black to white' },
];
export const PALETTE_IDS = PALETTES.map((p) => p.id);

function rgbAt(name: PaletteName, t: number): readonly [number, number, number] {
  if (name === 'inferno') return [poly(INFERNO, t, 0) * 255, poly(INFERNO, t, 1) * 255, poly(INFERNO, t, 2) * 255];
  const stops: readonly (readonly [number, number, number, number])[] = STOPS[name];
  let k = 0;
  while (k < stops.length - 2 && t > stops[k + 1]![0]) k++;
  const a = stops[k]!;
  const b = stops[k + 1]!;
  const f = (t - a[0]) / (b[0] - a[0]);
  return [a[1] + (b[1] - a[1]) * f, a[2] + (b[2] - a[2]) * f, a[3] + (b[3] - a[3]) * f];
}

const made = new Map<PaletteName, Uint8Array>();

/** A palette's table (the same one each time: not to be written to). */
export function palette(name: PaletteName): Uint8Array {
  const have = made.get(name);
  if (have) return have;
  const out = new Uint8Array(256 * 4);
  for (let i = 0; i < 256; i++) {
    const rgb = rgbAt(name, i / 255);
    for (let c = 0; c < 3; c++) out[i * 4 + c] = Math.round(rgb[c]!);
    out[i * 4 + 3] = 255;
  }
  made.set(name, out);
  return out;
}

/** A palette as a CSS gradient, weakest at the left. */
export function gradient(name: PaletteName): string {
  const lut = palette(name);
  const at = Array.from({ length: 17 }, (_, k) => Math.round((k * 255) / 16) * 4);
  return `linear-gradient(90deg, ${at.map((i) => `rgb(${lut[i]},${lut[i + 1]},${lut[i + 2]})`).join(', ')})`;
}
