// Which bands should be open, when and to where: the server's prediction (GET /api/prop/path and /reach: ITU-R P.533,
// a monthly median by the hour) put into words. How open a band is comes as 0 to 100: a rank to choose a word by, not
// the odds of a contact, and never shown as a number.

import type { LatLon } from './maidenhead';
import { sunEl } from './wsprhop';
import type { Solar } from './solar';

export type OpMode = 'ft8' | 'cw' | 'ssb';
export const OP_MODES: [OpMode, string][] = [
  ['ft8', 'FT8'],
  ['cw', 'CW'],
  ['ssb', 'SSB'],
];

export type AntennaId = 'wire5' | 'wire10' | 'wire20' | 'vertical' | 'beam10' | 'beam20';
export const ANTENNAS: [AntennaId, string][] = [
  ['wire5', 'Wire, low (5 m up)'],
  ['wire10', 'Wire, 10 m up'],
  ['wire20', 'Wire, 20 m up'],
  ['vertical', 'Vertical'],
  ['beam10', 'Beam, 10 m up'],
  ['beam20', 'Beam, 20 m up'],
];

export interface Head {
  /** 1 to 12. */
  month: number;
  sunspots: { r12: number; from: 'noaa' | 'flux' | 'typical' };
  bands: { name: string; mhz: number }[];
}

export interface BandHours {
  /** By the hour (UTC), 0 to 100. */
  open: Record<OpMode, number[]>;
  /** The signal over the noise in 1 Hz (dB), hops, and the angle it leaves at (°); null: none, or not said. */
  snr: (number | null)[];
  hops: (number | null)[];
  up: (number | null)[];
}

export interface Way {
  long: boolean;
  km: number;
  deg: number;
  /** The highest frequency that gets there (MHz) by the hour: the median, and what 90 % and 10 % of days reach. */
  muf: number[];
  muf90: number[];
  muf10: number[];
  bands: BandHours[];
}

export interface PathAnswer extends Head {
  ways: [Way, Way];
}

export interface ReachAnswer extends Head {
  hour: number;
  bearings: number;
  km: number[];
  /** For each band, a byte (0 to 100) for each distance of each bearing, in base64. */
  open: string[];
}

export interface Station {
  watts: number;
  antenna: AntennaId;
}

async function ask<T>(url: string): Promise<T> {
  const r = await fetch(url, { cache: 'no-store' });
  const j = (await r.json().catch(() => null)) as (T & { error?: string }) | null;
  if (!r.ok || !j) throw new Error(j?.error ?? `The server said ${r.status}`);
  return j;
}

const at = (p: LatLon) => `${p.lat.toFixed(2)},${p.lon.toFixed(2)}`;

export const fetchPath = (from: LatLon, to: LatLon, s: Station): Promise<PathAnswer> => ask(`/api/prop/path?from=${at(from)}&to=${at(to)}&watts=${s.watts}&antenna=${s.antenna}`);

/** `hour` null: now. */
export const fetchReach = (from: LatLon, s: Station, mode: OpMode, hour: number | null): Promise<ReachAnswer> =>
  ask(`/api/prop/reach?from=${at(from)}&watts=${s.watts}&antenna=${s.antenna}&mode=${mode}${hour === null ? '' : `&hour=${hour}`}`);

// ---------------------------------------------------------------------------------------------------------------
// Words

export type Word = 'closed' | 'poor' | 'fair' | 'good';
export const WORDS: Word[] = ['closed', 'poor', 'fair', 'good'];
/** From where each word holds. */
export const FROM: Record<Word, number> = { closed: 0, poor: 15, fair: 40, good: 70 };
export const WORD_TIP: Record<Word, string> = {
  good: 'Good: workable on most days of the month',
  fair: 'Fair: workable on about half the days, or weak',
  poor: 'Poor: now and then, on the better days',
  closed: 'Closed: not expected',
};

export const word = (open: number): Word => (open >= FROM.good ? 'good' : open >= FROM.fair ? 'fair' : open >= FROM.poor ? 'poor' : 'closed');

const HOUR = 3_600_000;
const DAY = 24 * HOUR;

/** How open at a moment, between the hours on each side. */
export function openAt(hours: readonly number[], ms: number): number {
  const h = (((ms % DAY) + DAY) % DAY) / HOUR;
  const i = Math.floor(h) % 24;
  return hours[i]! + (hours[(i + 1) % 24]! - hours[i]!) * (h - Math.floor(h));
}

/** One opening: from when to when (ms), and its best (the word, and when). */
export interface Opening {
  from: number;
  to: number;
  best: Word;
  bestMs: number;
}

const STEP = 10 * 60_000;
/** ...of at least this long. */
const SHORTEST = 30 * 60_000;

/** The openings (fair or better) from `now` through the next 24 hours, in steps of ten minutes. The first begins at
 * `now` when it's open; one still open at the end runs to it. */
export function openings(hours: readonly number[], now: number): Opening[] {
  const out: Opening[] = [];
  const end = now + DAY;
  let cur: (Opening & { top: number }) | null = null;
  const close = () => {
    // (a moment's rise over the line isn't one)
    if (cur && (cur.to - cur.from >= SHORTEST || cur.from === now)) out.push({ from: cur.from, to: cur.to, best: cur.best, bestMs: cur.bestMs });
    cur = null;
  };
  for (let t = now; t <= end; t = t === now ? Math.floor(now / STEP) * STEP + STEP : t + STEP) {
    const v = openAt(hours, t);
    if (v < FROM.fair) {
      close();
      continue;
    }
    if (!cur) cur = { from: t, to: t, best: word(v), bestMs: t, top: v };
    cur.to = t;
    if (v > cur.top) {
      cur.top = v;
      cur.best = word(v);
      cur.bestMs = t;
    }
  }
  close();
  return out;
}

export interface BandNow {
  /** Its index in the answer's bands. */
  i: number;
  name: string;
  open: number;
  word: Word;
  /** Now's opening (null: shut), and the next one after it. */
  now: Opening | null;
  next: Opening | null;
  all: Opening[];
}

export function bandsNow(a: PathAnswer, way: Way, mode: OpMode, now: number): BandNow[] {
  return a.bands.map((b, i) => {
    const hours = way.bands[i]!.open[mode];
    const open = openAt(hours, now);
    const all = openings(hours, now);
    const cur = all[0]?.from === now ? all[0] : null;
    return { i, name: b.name, open, word: word(open), now: cur, next: all.find((o) => o !== cur) ?? null, all };
  });
}

/** The band to use now: the most open; of those about as good, the highest (less noise). Null: none even poor. */
export function bestNow(bands: readonly BandNow[]): BandNow | null {
  const top = Math.max(0, ...bands.map((b) => b.open));
  if (top < FROM.poor) return null;
  return [...bands].reverse().find((b) => b.open >= top - 5) ?? null;
}

/** The next band to open: the soonest that is good, or failing that fair, within the day, that isn't open now. */
export function nextToOpen(bands: readonly BandNow[]): { band: BandNow; o: Opening } | null {
  const soon = (w: Word) =>
    bands
      .flatMap((band) => band.all.filter((o) => o !== band.now && o.best === w).map((o) => ({ band, o })))
      .sort((a, b) => a.o.from - b.o.from || b.band.i - a.band.i)[0];
  return soon('good') ?? soon('fair') ?? null;
}

export const utc = (ms: number): string => new Date(ms).toISOString().slice(11, 16);
export const bandText = (b: string): string => b.replace(/(c?m)$/, ' $1');

/** The answer first: what to use now and until when, and what opens next. */
export function answer(bands: readonly BandNow[], now: number): { now: string; next: string; band: BandNow | null; nextBand: BandNow | null } {
  const best = bestNow(bands);
  const next = nextToOpen(bands);
  let first: string;
  if (!best) first = 'No band is expected to be open now';
  else if (!best.now) first = `${bandText(best.name)} now, but poor`;
  else {
    const left = best.now.to - now;
    first = `${bandText(best.name)} now, ${best.word}${left >= DAY - STEP ? ', all day' : `, until about ${utc(best.now.to)} UTC`}`;
  }
  let then = '';
  if (next) then = `${bandText(next.band.name)} opens ${next.band.now ? 'again ' : ''}at about ${utc(next.o.from)} UTC${next.o.best === 'good' ? '' : ' (fair)'}`;
  else if (!best) then = 'Nor in the next 24 hours, with this power, antenna and mode';
  return { now: first, next: then, band: best, nextBand: next?.band ?? null };
}

// ---------------------------------------------------------------------------------------------------------------
// What a monthly median doesn't know

/** Today's sun, when it makes the prediction too hopeful; '' when it doesn't (or isn't known). */
export function todayText(s: Solar | null): string {
  const out: string[] = [];
  const k = s?.wwv?.k ?? 0;
  if (k >= 5) out.push(`A geomagnetic storm now (K ${k.toFixed(0)}): expect less than this, least of all over the poles`);
  else if (k >= 4) out.push(`The geomagnetic field is unsettled (K ${k.toFixed(0)}): paths near the poles may be worse than this`);
  const x = s?.xray ?? '';
  if (/^[XM]/.test(x)) out.push(`A solar flare now (${x}): the lower bands may be blacked out where it’s day`);
  return out.join('. ');
}

const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];

export function basisText(h: Head): string {
  const from = { noaa: 'NOAA’s forecast for the month', flux: 'worked out from today’s solar flux', typical: 'a typical one: NOAA can’t be reached' }[h.sunspots.from];
  return `The middle day of a usual ${MONTHS[h.month - 1] ?? 'month'} at sunspot number ${h.sunspots.r12} (${from}): half the days are better, half worse. It knows nothing of today’s disturbances, nor of sporadic E. The other station is taken to have a wire 10 m up, among houses.`;
}

// ---------------------------------------------------------------------------------------------------------------
// The greyline

/** The sun's elevation at a place (°). */
export function sunAt(p: LatLon, ms: number): number {
  const d = new Date(ms);
  return sunEl(d.getUTCFullYear(), d.getUTCMonth() + 1, d.getUTCDate(), (ms - Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate())) / HOUR, p.lon, p.lat);
}

/** Twilight, as the bands go: from the sun 3° up to 9° down. */
const GREY_HI = 3;
const GREY_LO = -9;

export interface Grey {
  from: number;
  to: number;
  /** The sun is coming up (true) or going down. */
  dawn: boolean;
}

/** A place's dawns and dusks between two moments (to the minute or so); none where the sun doesn't cross. */
export function greys(p: LatLon, from: number, to: number): Grey[] {
  const out: Grey[] = [];
  const step = 2 * 60_000;
  let cur: Grey | null = null;
  for (let t = from; t <= to; t += step) {
    const e = sunAt(p, t);
    const dawn = sunAt(p, t + step) > e;
    if (e < GREY_HI && e > GREY_LO) {
      // (near the poles one runs into the other: two of them)
      if (cur && cur.dawn !== dawn) {
        out.push(cur);
        cur = null;
      }
      if (!cur) cur = { from: t, to: t, dawn };
      cur.to = t;
    } else if (cur) {
      out.push(cur);
      cur = null;
    }
  }
  if (cur) out.push(cur);
  return out;
}

/** The path's next greyline window: both ends in twilight at once, in the next 24 hours; or null. */
export function greyWindow(a: LatLon, b: LatLon, now: number): { from: number; to: number; here: Grey; there: Grey } | null {
  const end = now + DAY;
  const [ga, gb] = [greys(a, now, end), greys(b, now, end)];
  let best: { from: number; to: number; here: Grey; there: Grey } | null = null;
  for (const here of ga)
    for (const there of gb) {
      const from = Math.max(here.from, there.from);
      const to = Math.min(here.to, there.to);
      if (to - from >= 5 * 60_000 && (!best || from < best.from)) best = { from, to, here, there };
    }
  return best;
}

/** ...in words: the window both share, else each end's next. */
export function greyText(a: LatLon, b: LatLon, now: number): string {
  const w = greyWindow(a, b, now);
  const name = (g: Grey) => (g.dawn ? 'dawn' : 'dusk');
  if (w) return `Greyline: your ${name(w.here)} meets their ${name(w.there)}, ${w.from <= now ? 'now' : utc(w.from)} to ${utc(w.to)} UTC. The low bands (160 to 40 m) are at their best then.`;
  const [here, there] = [greys(a, now, now + DAY)[0], greys(b, now, now + DAY)[0]];
  const next = (who: string, g: Grey | undefined) => (g ? `${who} next ${name(g)} ${g.from <= now ? 'now' : utc(g.from)} to ${utc(g.to)}` : '');
  const both = [next('your', here), next('their', there)].filter(Boolean).join(', ');
  return both ? `Greyline: never at both ends at once today (${both} UTC).` : 'Greyline: neither end has a dawn or dusk today.';
}

// ---------------------------------------------------------------------------------------------------------------
// Where to, when nobody's asked for

export const AREAS: { name: string; at: LatLon }[] = [
  { name: 'Europe', at: { lat: 50, lon: 9 } },
  { name: 'eastern North America', at: { lat: 40.5, lon: -76 } },
  { name: 'western North America', at: { lat: 37.5, lon: -120 } },
  { name: 'South America', at: { lat: -23, lon: -50 } },
  { name: 'southern Africa', at: { lat: -28, lon: 26 } },
  { name: 'the Middle East', at: { lat: 26, lon: 50 } },
  { name: 'Japan', at: { lat: 36, lon: 139 } },
  { name: 'Australia', at: { lat: -34, lon: 148 } },
];

// ---------------------------------------------------------------------------------------------------------------
// The map

export const bytes = (b64: string): Uint8Array => Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));

/** How open a band is at a distance and a bearing: between the map's bearings and distances. */
export function reachAt(r: ReachAnswer, open: Uint8Array, km: number, deg: number): number {
  const n = r.km.length;
  // (nearer than the first distance: as at it; past the last: as at that)
  let j = 0;
  while (j < n - 2 && r.km[j + 1]! < km) j++;
  const v = Math.max(0, Math.min(1, (km - r.km[j]!) / (r.km[j + 1]! - r.km[j]!)));
  const b = ((((deg % 360) + 360) % 360) / 360) * r.bearings;
  const i = Math.floor(b) % r.bearings;
  const u = b - Math.floor(b);
  const g = (ii: number, jj: number) => open[(ii % r.bearings) * n + jj]!;
  return (g(i, j) * (1 - v) + g(i, j + 1) * v) * (1 - u) + (g(i + 1, j) * (1 - v) + g(i + 1, j + 1) * v) * u;
}
