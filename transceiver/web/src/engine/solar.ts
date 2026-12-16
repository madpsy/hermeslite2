// Space weather for the propagation window: what the server fetched (GET /api/solar: NOAA SWPC's bulletins, N0NBH's
// band conditions) and how each figure reads, as a level from good to bad.

export interface Wwv {
  k: number;
  a: number;
  sfi: number;
}

export interface Forecast {
  days: string[];
  /** Each day's 8 three-hour periods' Kp, from 00-03 UTC. */
  kp: number[][];
  maxKp: number[];
  r1r2: number[];
  r3: number[];
  s1: number[];
  geomagRationale: string;
  blackoutRationale: string;
}

export interface Bands {
  /** 80m-40m, 30m-20m, 17m-15m, 12m-10m: "Good", "Fair", "Poor" ('' not said). */
  day: string[];
  night: string[];
  geomagField: string;
  signalNoise: string;
  /** km/s (-1 not said). */
  solarWind: number;
  xray: string;
  vhfAurora: string;
  esNorthAmerica: string;
  esEurope: string;
}

export interface Solar {
  wwv: Wwv | null;
  forecast: Forecast | null;
  flux: number | null;
  sunspots: number | null;
  bands: Bands | null;
  xray: string | null;
  fetchedMs: number;
  errors: string[];
}

export const BAND_GROUPS = ['80m-40m', '30m-20m', '17m-15m', '12m-10m'];
export const PERIODS = ['00-03', '03-06', '06-09', '09-12', '12-15', '15-18', '18-21', '21-00'];

/** How a figure reads: good to bad ('none': not known). */
export type Level = 'good' | 'fine' | 'fair' | 'poor' | 'bad' | 'none';

export const kLevel = (k: number): Level => (k >= 5 ? 'bad' : k >= 3 ? 'fair' : 'good');
export const aLevel = (a: number): Level => (a >= 30 ? 'bad' : a >= 15 ? 'fair' : 'good');
export const sfiLevel = (sfi: number): Level => (sfi >= 170 ? 'good' : sfi >= 120 ? 'fine' : sfi > 0 ? 'fair' : 'none');
export const sunspotLevel = (n: number): Level => (n >= 150 ? 'good' : n >= 75 ? 'fine' : n >= 0 ? 'fair' : 'none');
export const xrayLevel = (c: string): Level => (/^[XM]/.test(c) ? 'bad' : c.startsWith('C') ? 'fair' : c ? 'good' : 'none');
export const bandLevel = (c: string): Level => (c === 'Good' ? 'good' : c === 'Fair' ? 'fair' : c === 'Poor' ? 'poor' : 'none');
export const geomagLevel = (f: string): Level => {
  const u = f.toUpperCase();
  return u.includes('STORM') ? 'bad' : u.includes('ACTIVE') || u.includes('UNSETTLED') ? 'fair' : f ? 'good' : 'none';
};
export const noiseLevel = (n: string): Level => (/S[4-9]/.test(n) ? 'poor' : /S[23]/.test(n) ? 'fair' : n ? 'good' : 'none');
export const windLevel = (w: number): Level => (w >= 650 ? 'poor' : w >= 500 ? 'fair' : w > 0 ? 'good' : 'none');
export const chanceLevel = (p: number): Level => (p >= 30 ? 'bad' : p >= 10 ? 'fair' : 'good');
export const vhfLevel = (c: string): Level => (/open/i.test(c) ? 'good' : 'none');

/** A figure for the cards: its name, value, what it means now, its level and what it is. */
export interface Card {
  title: string;
  value: string;
  detail: string;
  level: Level;
  tip: string;
}

const NONE = '—';

/** The current conditions' cards: K and A (WWV's), the solar flux (WWV's, else the daily indices'), sunspots, X-rays. */
export function cards(s: Solar | null): Card[] {
  const w = s?.wwv ?? null;
  const sfi = w && w.sfi > 0 ? w.sfi : (s?.flux ?? 0);
  const ssn = s?.sunspots ?? -1;
  const xray = s?.xray || s?.bands?.xray || '';
  return [
    {
      title: 'K index',
      value: w ? w.k.toFixed(2) : NONE,
      detail: !w ? 'Not known yet' : w.k >= 5 ? 'A geomagnetic storm' : w.k >= 3 ? 'The field is unsettled' : 'The field is quiet',
      level: w ? kLevel(w.k) : 'none',
      tip: 'The last three hours’ geomagnetic disturbance, 0 to 9: low is steadier HF; 5 and up brings aurora and noisy polar paths',
    },
    {
      title: 'A index',
      value: w ? String(w.a) : NONE,
      detail: !w ? 'Not known yet' : w.a >= 30 ? 'Disturbed all day' : w.a >= 15 ? 'Somewhat disturbed today' : 'A calm day',
      level: w ? aLevel(w.a) : 'none',
      tip: 'The day’s geomagnetic activity on average: high keeps the bands unsettled even when the K index is low again',
    },
    {
      title: 'Solar flux',
      value: sfi > 0 ? String(sfi) : NONE,
      detail: sfi >= 170 ? 'The high bands are favoured' : sfi >= 120 ? 'The high bands are improving' : sfi > 0 ? 'The lower bands lead' : 'Not known yet',
      level: sfiLevel(sfi),
      tip: 'The sun’s 10.7 cm radio flux, a measure of the ionising energy reaching the ionosphere: higher opens 15, 12 and 10 m longer and more often',
    },
    {
      title: 'Sunspots',
      value: ssn >= 0 ? String(ssn) : NONE,
      detail: ssn >= 150 ? 'Many active regions' : ssn >= 75 ? 'Several active regions' : ssn >= 0 ? 'Few active regions' : 'Not known yet',
      level: sunspotLevel(ssn),
      tip: 'The sunspot number: more spots, more ionisation, the better the higher HF bands',
    },
    {
      title: 'X-rays',
      value: xray || NONE,
      detail: /^[XM]/.test(xray) ? 'Major flares: daylight blackouts likely' : xray.startsWith('C') ? 'Minor flares' : xray ? 'Quiet' : 'Not known yet',
      level: xrayLevel(xray),
      tip: 'The latest solar X-ray flare class (A, B, C, M, X, each ten times the last): M and X flares black out sunlit HF paths',
    },
  ];
}

/** The forecast's two rationales as one text. */
export const rationale = (f: Forecast | null): string => [f?.geomagRationale, f?.blackoutRationale].filter(Boolean).join(' ');

/** Ask the server. */
export async function fetchSolar(): Promise<Solar> {
  const r = await fetch('/api/solar', { cache: 'no-store' });
  if (!r.ok) throw new Error((await r.text()) || `the server said ${r.status}`);
  return (await r.json()) as Solar;
}
