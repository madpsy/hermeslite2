// UberSDR receivers, the page's side: the instances to choose from (saved, on the network, the public list) as rows
// to sort and filter, the distance and bearing to each from this station's locator (worked out here: no position is
// sent anywhere), where a new receiver starts, and what a receiver on an instance says of itself (its state, the
// limits that will end it).

import { Mode, UbersdrRxState_Phase as Phase, type UbersdrDescription, type UbersdrPublic, type UbersdrRxState } from '../wire/gen/control_pb';
import { between, toLatLon, type Path } from './maidenhead';

/** One instance to choose, whichever list it came from. */
export interface Row {
  /** Unique in its list: the saved id, the mDNS name, the public id. */
  key: string;
  name: string;
  callsign: string;
  location: string;
  country: string;
  countryCode: string;
  url: string;
  lat?: number;
  lon?: number;
  /** Free places now, of how many (max 0: not known). */
  free: number;
  max: number;
  /** The session length (s; 0 unlimited). */
  sessionS: number;
  passwordOnly: boolean;
  /** A person does a quick check in their browser first. */
  humanCheck: boolean;
  gps: boolean;
  gpsdo: boolean;
  /** The list's SNR: the mean FT8 SNR over the HF bands, while fresh (dB; NaN not known). */
  snrDb: number;
  minHz: number;
  maxHz: number;
  /** The wide I/Q open without a password. */
  iq48: boolean;
  antenna: string;
  /** Distance and bearing from this station (km, degrees; null: not known). */
  path: Path | null;
  /** The band conditions the public list gives (band → quality). */
  bands: { band: string; quality: string }[];
  saved?: number;
  savedPassword?: boolean;
  mdns?: string;
  publicId?: string;
}

/** Where this station is: its locator's, if it has one. */
/** An SNR's band quality, as the list's page colours it (null: not known). */
export function snrQuality(snr: number): 'poor' | 'fair' | 'good' | 'excellent' | null {
  if (!Number.isFinite(snr)) return null;
  return snr < 6 ? 'poor' : snr < 20 ? 'fair' : snr < 30 ? 'good' : 'excellent';
}

/** Whether a row has a place on the map (the list's 0, 0 is none). */
export const placed = (r: Row): r is Row & { lat: number; lon: number } =>
  r.lat !== undefined && r.lon !== undefined && Number.isFinite(r.lat) && Number.isFinite(r.lon) && !(r.lat === 0 && r.lon === 0);

export function here(locator: string): { lat: number; lon: number } | null {
  return toLatLon(locator);
}

/** The path to an instance: from this station's locator when both are known, else what the list estimated. */
export function pathTo(from: { lat: number; lon: number } | null, lat: number | undefined, lon: number | undefined, listKm?: number, listDeg?: number): Path | null {
  if (from && lat !== undefined && lon !== undefined && Number.isFinite(lat) && Number.isFinite(lon) && !(lat === 0 && lon === 0)) return between(from, { lat, lon });
  if (listKm !== undefined && Number.isFinite(listKm)) return { km: listKm, deg: listDeg ?? NaN };
  return null;
}

export function fromPublic(p: UbersdrPublic, from: { lat: number; lon: number } | null): Row {
  return {
    key: 'p:' + p.id,
    name: p.name || p.callsign || p.url,
    callsign: p.callsign,
    location: p.location,
    country: p.country,
    countryCode: p.countryCode,
    url: p.url,
    lat: p.lat,
    lon: p.lon,
    free: p.availableClients,
    max: p.maxClients,
    sessionS: p.maxSessionTimeS,
    passwordOnly: p.passwordOnly,
    humanCheck: p.humanCheck,
    gps: p.gps,
    gpsdo: p.gpsdo,
    snrDb: p.snrDb ?? NaN,
    minHz: p.minHz ?? 10e3,
    maxHz: p.maxHz ?? 30e6,
    iq48: p.publicIqModes.includes('iq48'),
    antenna: '',
    path: pathTo(from, p.lat, p.lon, p.distanceKm, p.bearingDeg),
    bands: p.bands.map((b) => ({ band: b.band, quality: b.quality })),
    publicId: p.id,
  };
}

export function fromDescription(key: string, url: string, d: UbersdrDescription | undefined, from: { lat: number; lon: number } | null): Row {
  return {
    key,
    name: d?.name || d?.callsign || url,
    callsign: d?.callsign ?? '',
    location: d?.location ?? '',
    country: '',
    countryCode: '',
    url,
    lat: d?.lat,
    lon: d?.lon,
    free: d?.availableClients ?? 0,
    max: d?.maxClients ?? 0,
    sessionS: d?.maxSessionTimeS ?? 0,
    passwordOnly: !!d?.passwordOnly,
    humanCheck: !!d?.humanCheck,
    gps: !!d?.gps,
    gpsdo: false,
    snrDb: NaN,
    minHz: d?.minHz || 10e3,
    maxHz: d?.maxHz || 30e6,
    iq48: !!d?.publicIqModes.includes('iq48'),
    antenna: d?.antenna ?? '',
    path: pathTo(from, d?.lat, d?.lon),
    bands: [],
  };
}

export type SortKey = 'name' | 'country' | 'dist' | 'free' | 'snr' | 'session';
export interface Sort {
  key: SortKey;
  desc: boolean;
}
export const SORT_KEYS: SortKey[] = ['name', 'country', 'dist', 'free', 'snr', 'session'];
/** The direction a column sorts first: the best first (nearest, most free, best SNR, longest sessions). */
export const FIRST_DESC: Record<SortKey, boolean> = { name: false, country: false, dist: false, free: true, snr: true, session: true };

export function cleanSort(v: unknown): Sort | undefined {
  const o = v as Partial<Sort> | null;
  return o && SORT_KEYS.includes(o.key as SortKey) && typeof o.desc === 'boolean' ? { key: o.key as SortKey, desc: o.desc } : undefined;
}

/** A column's header clicked: that column (its best first), or the same one turned round. */
export function nextSort(cur: Sort, key: SortKey): Sort {
  return cur.key === key ? { key, desc: !cur.desc } : { key, desc: FIRST_DESC[key] };
}

const val = (r: Row, k: SortKey): number | string => {
  switch (k) {
    case 'name':
      return r.name.toLowerCase();
    case 'country':
      return (r.country || r.location).toLowerCase();
    case 'dist':
      return r.path ? r.path.km : NaN;
    case 'free':
      return r.max > 0 ? r.free : NaN;
    case 'snr':
      return r.snrDb;
    case 'session':
      // (unlimited sorts as the longest)
      return r.sessionS === 0 ? Infinity : r.sessionS;
  }
};

/** Sorted; what isn't known (no distance, no SNR) last either way, then by name. */
export function sortRows(rows: Row[], s: Sort): Row[] {
  return [...rows].sort((a, b) => {
    const x = val(a, s.key);
    const y = val(b, s.key);
    const nx = typeof x === 'number' && Number.isNaN(x);
    const ny = typeof y === 'number' && Number.isNaN(y);
    if (nx !== ny) return nx ? 1 : -1;
    let c = 0;
    if (!nx) c = typeof x === 'string' ? x.localeCompare(y as string) : (x as number) - (y as number);
    if (s.desc) c = -c;
    return c || a.name.toLowerCase().localeCompare(b.name.toLowerCase());
  });
}

export interface Filter {
  text: string;
  /** Places free now. */
  free: boolean;
  /** Open to anyone (not password only), unless its password is saved here. */
  open: boolean;
  /** GPS-disciplined only. */
  gps: boolean;
}
export const NO_FILTER: Filter = { text: '', free: false, open: false, gps: false };

export function filterRows(rows: Row[], f: Filter): Row[] {
  const words = f.text.toLowerCase().split(/\s+/).filter(Boolean);
  return rows.filter((r) => {
    if (f.free && r.max > 0 && r.free <= 0) return false;
    if (f.open && r.passwordOnly && !r.savedPassword) return false;
    if (f.gps && !r.gps && !r.gpsdo) return false;
    if (words.length) {
      const hay = `${r.name} ${r.callsign} ${r.location} ${r.country} ${r.countryCode} ${r.url}`.toLowerCase();
      if (!words.every((w) => hay.includes(w))) return false;
    }
    return true;
  });
}

/** A UberSDR mode name as ours. */
export function modeOf(s: string): Mode {
  switch (s.toLowerCase()) {
    case 'lsb':
      return Mode.LSB;
    case 'cwu':
    case 'cw':
      return Mode.CWU;
    case 'cwl':
      return Mode.CWL;
    case 'am':
      return Mode.AM;
    case 'sam':
      return Mode.SAM;
    case 'fm':
    case 'nfm':
      return Mode.FM;
    default:
      return Mode.USB;
  }
}

/** Where a new receiver on an instance starts: the selected receiver's frequency and mode when the instance tunes
 * there (so the same signal is heard from afar), else the instance's own default. */
export function startAt(sel: { hz: number; mode: Mode } | null, row: { minHz: number; maxHz: number }, d: UbersdrDescription | undefined): { hz: number; mode: Mode; same: boolean } {
  if (sel && sel.mode !== Mode.IQ && sel.hz >= row.minHz && sel.hz <= row.maxHz) return { hz: sel.hz, mode: sel.mode, same: true };
  const hz = d?.defaultFrequencyHz && d.defaultFrequencyHz >= row.minHz && d.defaultFrequencyHz <= row.maxHz ? d.defaultFrequencyHz : Math.min(Math.max(14.074e6, row.minHz), row.maxHz);
  return { hz, mode: modeOf(d?.defaultMode ?? 'usb'), same: false };
}

/** "1 h 05 min", "4 min 10 s", "35 s". */
export function duration(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  if (s >= 3600) return `${Math.floor(s / 3600)} h ${String(Math.floor((s % 3600) / 60)).padStart(2, '0')} min`;
  if (s >= 60) return `${Math.floor(s / 60)} min${s < 600 ? ` ${s % 60} s` : ''}`;
  return `${s} s`;
}

/** The session's length as a listing shows it. */
export function sessionLimit(s: number): string {
  return s === 0 ? 'unlimited' : duration(s * 1000);
}

/** What ends a live receiver first: its session's time, or today's allowance (null: neither). */
export function nextEnd(st: UbersdrRxState | undefined): { at: number; what: 'session' | 'daily' } | null {
  if (!st || st.phase !== Phase.LIVE) return null;
  const s = Number(st.endsMs);
  const d = Number(st.dailyEndsMs);
  if (s > 0 && (d <= 0 || s <= d)) return { at: s, what: 'session' };
  if (d > 0) return { at: d, what: 'daily' };
  return null;
}

/** Seconds before the instance lets an absent listener go, when that's close (under `warnS`); else null. */
export function idleWarning(st: UbersdrRxState | undefined, now: number, warnS = 30): number | null {
  if (!st || st.phase !== Phase.LIVE || st.sessionTimeoutS === 0) return null;
  const left = (Number(st.idleEndsMs) - now) / 1000;
  return left <= warnS ? Math.max(0, Math.ceil(left)) : null;
}

/** Where a receiver's human check is done (null: none is wanted, or that's no web address). */
export function checkUrl(st: UbersdrRxState): string | null {
  return st.phase === Phase.CHECK && /^https?:\/\//i.test(st.checkUrl) ? st.checkUrl : null;
}

/** The receiver's state in a few words, for its badge. */
export function phaseText(st: UbersdrRxState, now: number): string {
  switch (st.phase) {
    case Phase.CONNECTING:
      return 'connecting…';
    case Phase.RETRYING: {
      const s = Math.max(0, Math.ceil((Number(st.retryMs) - now) / 1000));
      // (the countdown first: a narrow badge cuts the end off)
      return `trying again${s > 0 ? ` in ${s} s` : '…'}: ${st.message}`;
    }
    case Phase.ENDED:
      return st.message || 'ended';
    case Phase.CHECK:
      return st.message;
    default: {
      const e = nextEnd(st);
      const parts = [st.iq ? 'I/Q' : 'live'];
      if (st.latencyMs > 0) parts.push(`${st.latencyMs} ms`);
      if (e) parts.push(`${duration(e.at - now)} left${e.what === 'daily' ? ' today' : ''}`);
      else if (st.bypassed) parts.push('no limits');
      return parts.join(' · ');
    }
  }
}

/** What's kept of a receiver on an instance (to come back after a reload or a reconnect). */
export interface Kept {
  instanceId: number;
  url: string;
  label: string;
  hz: number;
  mode: Mode;
  lowHz: number;
  highHz: number;
  keep: boolean;
  opus: boolean;
  margin: number;
}

export function cleanKept(v: unknown): Kept[] | undefined {
  if (!Array.isArray(v)) return undefined;
  const out: Kept[] = [];
  for (const x of v.slice(0, 16) as Partial<Kept>[]) {
    if (!x || typeof x !== 'object') continue;
    const n = (y: unknown, d: number) => (typeof y === 'number' && Number.isFinite(y) ? y : d);
    const url = typeof x.url === 'string' ? x.url : '';
    const instanceId = n(x.instanceId, 0);
    if (!instanceId && !/^https?:\/\//.test(url)) continue;
    const hz = n(x.hz, 0);
    if (!(hz > 0 && hz <= 38.4e6)) continue;
    const mode = n(x.mode, Mode.USB);
    out.push({
      instanceId,
      url,
      label: typeof x.label === 'string' ? x.label.slice(0, 60) : '',
      hz,
      mode: (mode >= Mode.USB && mode <= Mode.IQ) || mode === Mode.RADE ? mode : Mode.USB,
      lowHz: n(x.lowHz, 100),
      highHz: n(x.highHz, 2800),
      keep: x.keep === true,
      opus: x.opus === true,
      margin: Math.max(0, Math.min(60, n(x.margin, 15))),
    });
  }
  return out;
}

/** The IQ margin a slider stop means: 10–60 dB, and one past the end: lossless (0). */
export const MARGIN_MIN = 10;
export const MARGIN_MAX = 60;
export const MARGIN_DEFAULT = 15;
export function marginOfSlider(v: number): number {
  return v > MARGIN_MAX ? 0 : Math.max(MARGIN_MIN, Math.round(v));
}
export function sliderOfMargin(m: number): number {
  return m === 0 ? MARGIN_MAX + 1 : m;
}
export function marginText(m: number): string {
  return m === 0 ? 'lossless' : `${m} dB under the noise`;
}
