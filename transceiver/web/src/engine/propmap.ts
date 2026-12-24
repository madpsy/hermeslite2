// What the openings map paints over the world: how far each band reaches, the aurora, the D layer's absorption. Each
// a picture of the whole Web Mercator world, as the night is (terminator.ts), a pixel half a degree of longitude.

import { FROM, reachAt, type ReachAnswer, type Word } from './openings';
import { between, type LatLon } from './maidenhead';
import { rowLat } from './terminator';

export const W = 720;
export const H = 720;

export type Rgb = [number, number, number];
/** The map is dark in every theme: good brightest. (One hue in even steps, each clear of the ground: checked.) */
export const REACH_RGB: Record<Exclude<Word, 'closed'>, Rgb> = { good: [157, 200, 247], fair: [51, 140, 237], poor: [23, 87, 172] };
const REACH_ALPHA = 165;

export const AURORA_RGB: Rgb = [76, 220, 130];
export const DRAP_RGB: Rgb = [240, 133, 62];

const lonOf = (x: number) => -180 + ((x + 0.5) * 360) / W;

/** The distance and bearing of each pixel from a place: worked out once for a station. */
export function polar(from: LatLon): { km: Float32Array; deg: Float32Array } {
  const km = new Float32Array(W * H);
  const deg = new Float32Array(W * H);
  for (let y = 0; y < H; y++) {
    const lat = rowLat(y, H);
    for (let x = 0; x < W; x++) {
      const p = between(from, { lat, lon: lonOf(x) });
      km[y * W + x] = p.km;
      deg[y * W + x] = p.deg;
    }
  }
  return { km, deg };
}

export function reachImage(r: ReachAnswer, open: Uint8Array, at: { km: Float32Array; deg: Float32Array }): Uint8ClampedArray {
  const out = new Uint8ClampedArray(W * H * 4);
  for (let i = 0; i < W * H; i++) {
    const v = reachAt(r, open, at.km[i]!, at.deg[i]!);
    if (v < FROM.poor) continue;
    put(out, i, REACH_RGB[v >= FROM.good ? 'good' : v >= FROM.fair ? 'fair' : 'poor'], REACH_ALPHA);
  }
  return out;
}

function put(out: Uint8ClampedArray, i: number, c: Rgb, alpha: number): void {
  out[i * 4] = c[0];
  out[i * 4 + 1] = c[1];
  out[i * 4 + 2] = c[2];
  out[i * 4 + 3] = alpha;
}

/** The aurora's grid at a place (%, 0 to 100): 180 longitudes from 0° E by 181 latitudes from the South Pole. */
export const auroraAt = (grid: Uint8Array, p: LatLon): number => grid[Math.floor((((p.lon % 360) + 360) % 360) / 2) * 181 + Math.max(0, Math.min(180, Math.round(p.lat + 90)))] ?? 0;

/** The aurora, from 5 % up, the likelier the stronger. */
export function auroraImage(grid: Uint8Array): Uint8ClampedArray {
  const out = new Uint8ClampedArray(W * H * 4);
  for (let y = 0; y < H; y++) {
    const lat = rowLat(y, H);
    for (let x = 0; x < W; x++) {
      const v = auroraAt(grid, { lat, lon: lonOf(x) });
      if (v >= 5) put(out, y * W + x, AURORA_RGB, Math.min(210, 50 + v * 3));
    }
  }
  return out;
}

export interface Absorption {
  lats: number[];
  lons: number[];
  /** [latitude][longitude]: the highest frequency losing 1 dB (MHz). */
  mhz: number[][];
  most: number;
}

const nearest = (all: readonly number[], v: number) => {
  // (evenly spaced, either way up)
  const i = Math.round((v - all[0]!) / (all[1]! - all[0]!));
  return Math.max(0, Math.min(all.length - 1, i));
};

export const absorptionAt = (a: Absorption, p: LatLon): number => a.mhz[nearest(a.lats, p.lat)]![nearest(a.lons, p.lon)]!;

/** Where the D layer takes 1 dB or more from `mhz` and all below it. */
export function absorptionImage(a: Absorption, mhz: number): Uint8ClampedArray {
  const out = new Uint8ClampedArray(W * H * 4);
  for (let y = 0; y < H; y++) {
    const lat = rowLat(y, H);
    for (let x = 0; x < W; x++) {
      const v = absorptionAt(a, { lat, lon: lonOf(x) });
      if (v >= mhz) put(out, y * W + x, DRAP_RGB, Math.min(190, 70 + (v / mhz - 1) * 80));
    }
  }
  return out;
}

export interface Sonde {
  name: string;
  lat: number;
  lon: number;
  muf: number;
  fof2: number | null;
  atMs: number;
}

export interface Layer<T> {
  data: (T & { atMs: number }) | null;
  fetchedMs: number;
  error: string | null;
}

export type LayerId = 'muf' | 'aurora' | 'absorption';

export interface LayerDef {
  id: LayerId;
  name: string;
  tip: string;
  /** Whose it is. */
  credit: string;
  href: string;
  /** Asked again this often (ms), while shown: the server asks the feed no oftener. */
  every: number;
}

export const LAYERS: LayerDef[] = [
  {
    id: 'muf',
    name: 'Measured MUF',
    tip: 'The highest frequency (MHz) a 3,000 km hop over each ionosonde will carry, as it measures now. A band above it is shut there',
    credit: 'prop.kc2g.com, from GIRO’s ionosondes',
    href: 'https://prop.kc2g.com/',
    every: 15 * 60_000,
  },
  {
    id: 'aurora',
    name: 'Aurora',
    tip: 'Where the aurora is overhead: HF paths through it fade and flutter, or fail',
    credit: 'NOAA SWPC (OVATION)',
    href: 'https://www.swpc.noaa.gov/products/aurora-30-minute-forecast',
    every: 10 * 60_000,
  },
  {
    id: 'absorption',
    name: 'Blackout',
    tip: 'Where a solar flare or protons make the D layer soak up this band and those below it',
    credit: 'NOAA SWPC (D-RAP)',
    href: 'https://www.swpc.noaa.gov/products/d-region-absorption-predictions-d-rap',
    every: 5 * 60_000,
  },
];

export const cleanLayers = (v: unknown): LayerId[] | undefined => (Array.isArray(v) ? LAYERS.map((l) => l.id).filter((id) => v.includes(id)) : undefined);

export async function fetchLayer<T>(id: LayerId): Promise<Layer<T>> {
  const r = await fetch(`/api/prop/layer/${id}`, { cache: 'no-store' });
  if (!r.ok) throw new Error(`The server said ${r.status}`);
  return (await r.json()) as Layer<T>;
}

/** What a layer says of itself under the map: its age, or why there's nothing. */
export function layerText(d: LayerDef, l: Layer<object> | null, failed: string, now: number): { text: string; bad: boolean } {
  if (failed) return { text: `${d.name}: this server can’t be reached`, bad: true };
  if (!l) return { text: `${d.name}: asking…`, bad: false };
  const min = l.data ? Math.max(0, Math.round((now - l.data.atMs) / 60_000)) : 0;
  const age = min < 1 ? 'now' : min < 90 ? `${min} min old` : `${Math.round(min / 60)} h old`;
  if (l.error) return { text: `${d.name}: no news from ${d.credit.split(',')[0]} (${l.error})${l.data ? `; the last known shown, ${age}` : ''}`, bad: true };
  return { text: `${d.name}: ${age}`, bad: false };
}
