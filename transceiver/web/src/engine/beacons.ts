// The NCDXF/IARU International Beacon Project: 18 beacons round the world, taking turns on five frequencies in a cycle
// of three minutes. Each sends its call in CW and a dash at 100 W, then dashes at 10 W, 1 W and 0.1 W, in ten seconds;
// it then goes up a band and the next beacon follows it. The list, places and times are the project's published ones
// (ncdxf.org/beacon).

import { toLatLon, type LatLon } from './maidenhead';

export interface Beacon {
  call: string;
  place: string;
  grid: string;
}

/** In the order they send. */
export const BEACONS: Beacon[] = [
  { call: '4U1UN', place: 'United Nations, New York', grid: 'FN30as' },
  { call: 'VE8AT', place: 'Inuvik, Canada', grid: 'CP38gh' },
  { call: 'W6WX', place: 'California', grid: 'CM97bd' },
  { call: 'KH6RS', place: 'Hawaii', grid: 'BL10ts' },
  { call: 'ZL6B', place: 'New Zealand', grid: 'RE78tw' },
  { call: 'VK6RBP', place: 'Western Australia', grid: 'OF87av' },
  { call: 'JA2IGY', place: 'Japan', grid: 'PM84jk' },
  { call: 'RR9O', place: 'Novosibirsk, Russia', grid: 'NO14kx' },
  { call: 'VR2B', place: 'Hong Kong', grid: 'OL72bg' },
  { call: '4S7B', place: 'Sri Lanka', grid: 'MJ96wv' },
  { call: 'ZS6DN', place: 'South Africa', grid: 'KG33xi' },
  { call: '5Z4B', place: 'Kenya', grid: 'KI88kv' },
  { call: '4X6TU', place: 'Israel', grid: 'KM72jb' },
  { call: 'OH2B', place: 'Finland', grid: 'KP20eh' },
  { call: 'CS3B', place: 'Madeira', grid: 'IM12jt' },
  { call: 'LU4AA', place: 'Argentina', grid: 'GF05tj' },
  { call: 'OA4B', place: 'Peru', grid: 'FH17mw' },
  { call: 'YV5B', place: 'Venezuela', grid: 'FK60nd' },
];

export const BEACON_BANDS: { band: string; hz: number }[] = [
  { band: '20m', hz: 14_100_000 },
  { band: '17m', hz: 18_110_000 },
  { band: '15m', hz: 21_150_000 },
  { band: '12m', hz: 24_930_000 },
  { band: '10m', hz: 28_200_000 },
];

const TURN = 10_000;
const CYCLE = TURN * BEACONS.length;

/** The beacon sending on a band (of BEACON_BANDS) at a moment, by its place in the list. */
export function sending(band: number, ms: number): number {
  const turn = Math.floor((((ms % CYCLE) + CYCLE) % CYCLE) / TURN);
  return (turn - band + BEACONS.length) % BEACONS.length;
}

/** How long the turn has left (ms). */
export const left = (ms: number): number => TURN - (((ms % TURN) + TURN) % TURN);

/** When a beacon is next on a band (ms): its turn now, if it's on. */
export function nextOn(beacon: number, band: number, ms: number): number {
  const starts = ((beacon + band) % BEACONS.length) * TURN;
  const cycle = Math.floor(ms / CYCLE) * CYCLE;
  return cycle + starts + TURN > ms ? cycle + starts : cycle + CYCLE + starts;
}

export const whereOf = (b: Beacon): LatLon => toLatLon(b.grid)!;
