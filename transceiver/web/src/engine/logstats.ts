// A logbook's analytics: its QSOs read once into what they're counted by (when, band, mode, country, square,
// distance, reports), then each view's counts from those. Pure: the log window's Analytics view draws them.
//
// Two kinds of log in mind: an everyday one (months or years: what's been worked, when, where, progress towards
// awards) and one a contest filled (a day or two: rates, the hours, the bands, the multipliers). The time steps follow
// the span shown (10 minutes for a contest's hours, days, months for a year), and the contest views (rates, breaks,
// the band breakdown) show for a contest logbook or a short span.

import type { Entity } from './cty';
import * as LF from './logfields';
import * as MH from './maidenhead';

export type Group = 'DG' | 'CW' | 'PH';
export const GROUPS: Group[] = ['DG', 'CW', 'PH'];
export const GROUP_NAME: Record<Group, string> = { DG: 'Data', CW: 'CW', PH: 'Phone' };

/** The bands in order (the ADIF names); any other band a QSO has goes after them. */
export const BAND_ORDER = ['2190m', '630m', '160m', '80m', '60m', '40m', '30m', '20m', '17m', '15m', '12m', '10m', '8m', '6m', '4m', '2m', '1.25m', '70cm', '23cm'];
export const bandRank = (b: string): number => {
  const i = BAND_ORDER.indexOf(b);
  return i < 0 ? BAND_ORDER.length : i;
};

/** cty.dat's WAE-only entities: the DXCC entity each is part of (for DXCC counts). */
const WAE_PARENT: Record<string, string> = {
  'Vienna Intl Ctr': 'Austria',
  'Shetland Islands': 'Scotland',
  'African Italy': 'Italy',
  Sicily: 'Italy',
  'Bear Island': 'Svalbard',
  'European Turkey': 'Asiatic Turkey',
};
/** The DXCC list's current entities (ARRL, 2026). */
export const DXCC_TOTAL = 340;

/** A QSO as counted. */
export interface Q {
  id: number;
  /** Its start, UTC ms. */
  t: number;
  call: string;
  band: string;
  mode: string;
  group: Group;
  /** Its DXCC entity (cty.dat's name; a WAE-only one as the DXCC entity it's part of), '' unknown. */
  dxcc: string;
  iso2: string;
  cont: string;
  cq: number;
  itu: number;
  /** Its 4-character square, '' none. */
  square: string;
  /** From the station: km and bearing (NaN unknown), and whether it's by their square (else their country's middle). */
  km: number;
  deg: number;
  exact: boolean;
  /** Reports, dB (data modes) or the RST's S figure (CW, phone): NaN none. `sent`: how I heard them; `rcvd`: they me. */
  sent: number;
  rcvd: number;
  db: boolean;
  /** WPX prefix ("K1", "DL3", "OH80"). */
  prefix: string;
  state: string;
  name: string;
  /** The first QSO with this call in the logbook (the whole of it, not only what's shown). */
  firstCall: boolean;
  /** The logbook's first of its DXCC entity, continent, CQ zone, square (whole logbook): firsts. */
  firstDxcc: boolean;
  firstCont: boolean;
  firstZone: boolean;
  firstSquare: boolean;
  /** Worked already on this band and mode group in the logbook (a contest's dupe). */
  dupe: boolean;
  /** Confirmed: a QSL card or LoTW (QSL_RCVD, LOTW_QSL_RCVD Y or V), as an imported log has it. */
  confirmed: boolean;
  /** The references it was with (POTA_REF, SOTA_REF, WWFF_REF, IOTA, SIG and SIG_INFO). */
  refs: Refs;
  /** Confirmed by each, Y only (QSL_RCVD, LOTW_QSL_RCVD, EQSL_QSL_RCVD): what a reference's award counts. */
  confBy: { paper: boolean; lotw: boolean; eqsl: boolean };
}

/** The programmes a QSO's references are in. */
export type Programme = 'pota' | 'sota' | 'wwff' | 'iota' | 'sig';
export type Refs = Partial<Record<Programme, string[]>>;

export const PROGRAMMES: readonly { id: Programme; name: string; what: string }[] = [
  { id: 'pota', name: 'POTA', what: 'Parks on the Air: parks' },
  { id: 'sota', name: 'SOTA', what: 'Summits on the Air: summits' },
  { id: 'wwff', name: 'WWFF', what: 'World Wide Flora & Fauna: areas' },
  { id: 'iota', name: 'IOTA', what: 'Islands on the Air: island groups' },
  { id: 'sig', name: 'Other', what: "Other programmes' references (SIG: SIG_INFO)" },
];

/** A field's references: comma-separated (a POTA two-fer), each trimmed and in capitals, each once. */
export function splitRefs(v: string | undefined): string[] {
  const out: string[] = [];
  for (const p of (v ?? '').trim().toUpperCase().split(/\s*,\s*/)) if (p && !out.includes(p)) out.push(p);
  return out;
}

/** A QSO's references, theirs (`my` false) or the station's own. */
export function refsOf(f: LF.Fields, my: boolean): Refs {
  const m = my ? 'MY_' : '';
  const r: Refs = {};
  const one = (v: string | undefined) => {
    const t = (v ?? '').trim().toUpperCase();
    return t ? [t] : [];
  };
  const put = (k: Programme, v: string[]) => v.length && (r[k] = v);
  put('pota', splitRefs(f[`${m}POTA_REF`]));
  put('sota', one(f[`${m}SOTA_REF`]));
  put('wwff', one(f[`${m}WWFF_REF`]));
  // (an island group as IOTA writes one, EU-005: the reference counts only those in IOTA's list)
  put('iota', one(f[`${m}IOTA`]).filter((g) => /^(AF|AN|AS|EU|NA|OC|SA)-\d{3}$/.test(g)));
  // (a SIG's: "TYPE: INFO", each type its own table; no SIG, none; an empty SIG_INFO a reference of its own)
  const sig = (f[`${m}SIG`] ?? '').trim().toUpperCase();
  const info = (f[`${m}SIG_INFO`] ?? '').trim().toUpperCase();
  if (sig) put('sig', [`${sig}: ${info}`]);
  return r;
}

const DB_MODES = /^(FT8|FT4|FST4|FST4W|JT65|JT9|JT4|Q65|MSK144|JS8|WSPR|MFSK)$/;
const SUFFIXES = new Set(['P', 'M', 'MM', 'AM', 'QRP', 'A', 'B', 'LH', 'R', 'T']);

/** The call without anything but the station's own part (portable suffixes, another country's prefix kept apart). */
export function baseCall(call: string): string {
  const parts = call.toUpperCase().replace(/[<>]/g, '').split('/').filter(Boolean);
  if (parts.length <= 1) return parts[0] ?? '';
  return [...parts].sort((a, b) => b.length - a.length)[0] ?? '';
}

/** A call's WPX prefix: the letters and numbers to its last digit ("K1ABC" K1, "OH80AG" OH80, "2E0XYZ" 2E0); one
 *  with none takes a 0 ("RAEM" RA0); "/4" changes its digit (K1ABC/4: K4), another country's prefix takes its place
 *  (DL/K1ABC: DL0, VP2E/K1ABC: VP2E); /P, /M, /QRP and the like change nothing. */
export function wpxPrefix(call: string): string {
  const parts = call
    .toUpperCase()
    .replace(/[<>]/g, '')
    .split('/')
    .filter((p) => p && !SUFFIXES.has(p));
  if (!parts.length) return '';
  const main = [...parts].sort((a, b) => b.length - a.length)[0]!;
  const others = parts.filter((p) => p !== main);
  const own = (c: string) => {
    const m = /^(.*?\d+)[A-Z]+$/.exec(c);
    return m ? m[1]! : c.length >= 2 ? `${c.slice(0, 2)}0` : '';
  };
  const digit = others.find((p) => /^\d$/.test(p));
  const cty = others.find((p) => /[A-Z]/.test(p) && p.length < main.length);
  if (cty) return /\d$/.test(cty) ? cty : /\d/.test(cty) ? cty : `${cty}0`;
  const p = own(main);
  return digit ? p.replace(/\d+$/, digit) : p;
}

const num = (s: string | undefined) => {
  const t = (s ?? '').trim();
  return t === '' ? NaN : Number(t);
};

/** A report as a number: a dB report (−24, +05), or an RST's S figure (599: 9; 57: 7); NaN none. */
export function report(s: string | undefined, db: boolean): number {
  const t = (s ?? '').trim();
  if (!t) return NaN;
  if (db) return /^[+-]?\d{1,2}$/.test(t) ? Number(t) : NaN;
  return /^[1-5][1-9]\d?/.test(t) ? Number(t[1]) : NaN;
}

export interface Row {
  id: number;
  fields: LF.Fields;
}

/** The QSOs as counted, oldest first: the call's country from cty.dat (`lookup`), the distance from `myGrid` (the
 *  QSO's own MY_GRIDSQUARE first). The firsts and dupes run through the whole logbook. */
export function read(rows: readonly Row[], lookup: (call: string) => Entity | null, myGrid: string): Q[] {
  const out: Q[] = [];
  for (const r of rows) {
    const f = r.fields;
    const t = LF.fromAdif(f.QSO_DATE ?? '', f.TIME_ON ?? '');
    if (!Number.isFinite(t)) continue;
    const call = (f.CALL ?? '').trim().toUpperCase();
    if (!call) continue;
    const mode = LF.modeOf(f);
    const band = (f.BAND ?? '').toLowerCase() || LF.bandOf(num(f.FREQ) * 1e6);
    const e = lookup(call);
    const dxcc = e ? (WAE_PARENT[e.name] ?? e.name) : (f.COUNTRY ?? '').trim();
    const square = MH.isLocator((f.GRIDSQUARE ?? '').trim().slice(0, 4)) ? (f.GRIDSQUARE ?? '').trim().slice(0, 4).toUpperCase() : '';
    const from = MH.toLatLon((f.MY_GRIDSQUARE ?? '').trim() || myGrid);
    const at = MH.toLatLon((f.GRIDSQUARE ?? '').trim());
    const there = at ?? (e ? { lat: e.lat, lon: e.lon } : null);
    const p = from && there ? MH.between(from, there) : null;
    const db = DB_MODES.test(mode);
    out.push({
      id: r.id,
      t,
      call,
      band,
      mode,
      group: LF.modeGroup(mode),
      dxcc,
      iso2: e?.iso2 ?? '',
      cont: e?.continent ?? '',
      cq: num(f.CQZ) || e?.cq || 0,
      itu: num(f.ITUZ) || e?.itu || 0,
      square,
      km: p?.km ?? NaN,
      deg: p?.deg ?? NaN,
      exact: !!at && !!p,
      sent: report(f.RST_SENT, db),
      rcvd: report(f.RST_RCVD, db),
      db,
      prefix: wpxPrefix(call),
      state: (f.STATE ?? '').trim().toUpperCase(),
      name: (f.NAME ?? '').trim(),
      firstCall: false,
      firstDxcc: false,
      firstCont: false,
      firstZone: false,
      firstSquare: false,
      dupe: false,
      confirmed: /^[YV]$/i.test(f.QSL_RCVD ?? '') || /^[YV]$/i.test(f.LOTW_QSL_RCVD ?? ''),
      refs: refsOf(f, false),
      confBy: { paper: /^Y$/i.test(f.QSL_RCVD ?? ''), lotw: /^Y$/i.test(f.LOTW_QSL_RCVD ?? ''), eqsl: /^Y$/i.test(f.EQSL_QSL_RCVD ?? '') },
    });
  }
  out.sort((a, b) => a.t - b.t || a.id - b.id);
  const seen = { call: new Set<string>(), dxcc: new Set<string>(), cont: new Set<string>(), zone: new Set<number>(), square: new Set<string>(), slot: new Set<string>() };
  for (const q of out) {
    const base = baseCall(q.call);
    q.firstCall = !seen.call.has(base);
    seen.call.add(base);
    q.firstDxcc = !!q.dxcc && !seen.dxcc.has(q.dxcc);
    if (q.dxcc) seen.dxcc.add(q.dxcc);
    q.firstCont = !!q.cont && !seen.cont.has(q.cont);
    if (q.cont) seen.cont.add(q.cont);
    q.firstZone = q.cq > 0 && !seen.zone.has(q.cq);
    if (q.cq > 0) seen.zone.add(q.cq);
    q.firstSquare = !!q.square && !seen.square.has(q.square);
    if (q.square) seen.square.add(q.square);
    const slot = `${base}|${q.band}|${q.group}`;
    q.dupe = seen.slot.has(slot);
    seen.slot.add(slot);
  }
  return out;
}

// ---------------------------------------------------------------------------------------------------------------
// What's shown

export interface Filter {
  fromMs: number;
  toMs: number;
  /** '' every band. */
  band: string;
  /** '' every mode; 'DG' 'CW' 'PH' a group; else a mode ("FT8"). */
  mode: string;
}

export function filtered(qs: readonly Q[], f: Filter): Q[] {
  return qs.filter((q) => q.t >= f.fromMs && q.t < f.toMs && (!f.band || q.band === f.band) && (!f.mode || q.mode === f.mode || q.group === f.mode));
}

export type Period = 'all' | '24h' | '7d' | '30d' | '90d' | 'year' | '12m' | 'custom';
export const PERIODS: { id: Period; label: string }[] = [
  { id: 'all', label: 'All' },
  { id: '24h', label: 'Last 24 h' },
  { id: '7d', label: 'Last 7 days' },
  { id: '30d', label: 'Last 30 days' },
  { id: '90d', label: 'Last 90 days' },
  { id: 'year', label: 'This year' },
  { id: '12m', label: 'Last 12 months' },
  { id: 'custom', label: 'Dates…' },
];

const DAY = 86_400_000;
const HOUR = 3_600_000;

/** A period's span, UTC ms [from, to): 'all' the logbook's own, from its first QSO to just after its last. */
export function periodSpan(p: Period, qs: readonly Q[], now: number, custom: { from: string; to: string }): [number, number] {
  const first = qs[0]?.t ?? now;
  const last = qs.at(-1)?.t ?? now;
  switch (p) {
    case '24h':
      return [now - DAY, now + 1];
    case '7d':
      return [now - 7 * DAY, now + 1];
    case '30d':
      return [now - 30 * DAY, now + 1];
    case '90d':
      return [now - 90 * DAY, now + 1];
    case 'year':
      return [Date.UTC(new Date(now).getUTCFullYear(), 0, 1), now + 1];
    case '12m':
      return [now - 365 * DAY, now + 1];
    case 'custom': {
      const a = Date.parse(`${custom.from}T00:00:00Z`);
      const b = Date.parse(`${custom.to}T00:00:00Z`);
      return [Number.isFinite(a) ? a : first, Number.isFinite(b) ? b + DAY : last + 1];
    }
    default:
      return [first, last + 1];
  }
}

// ---------------------------------------------------------------------------------------------------------------
// Time

export type Step = '10m' | 'hour' | 'day' | 'week' | 'month' | 'year';
export const STEPS: { id: Step; label: string }[] = [
  { id: '10m', label: '10 minutes' },
  { id: 'hour', label: 'Hours' },
  { id: 'day', label: 'Days' },
  { id: 'week', label: 'Weeks' },
  { id: 'month', label: 'Months' },
  { id: 'year', label: 'Years' },
];

/** The time step for a span: about 20 to 150 columns (a contest's 48 hours in hours; a year in months... a week in
 *  days). */
export function autoStep(spanMs: number): Step {
  if (spanMs <= 8 * HOUR) return '10m';
  if (spanMs <= 4 * DAY) return 'hour';
  if (spanMs <= 120 * DAY) return 'day';
  if (spanMs <= 3 * 365 * DAY) return 'month';
  return 'year';
}

/** The start of the step `t` is in (UTC; weeks from Monday). */
export function stepStart(t: number, s: Step): number {
  const d = new Date(t);
  switch (s) {
    case '10m':
      return Math.floor(t / 600_000) * 600_000;
    case 'hour':
      return Math.floor(t / HOUR) * HOUR;
    case 'day':
      return Math.floor(t / DAY) * DAY;
    case 'week': {
      const day = Math.floor(t / DAY) * DAY;
      return day - ((d.getUTCDay() + 6) % 7) * DAY;
    }
    case 'month':
      return Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), 1);
    default:
      return Date.UTC(d.getUTCFullYear(), 0, 1);
  }
}

export function stepNext(t: number, s: Step): number {
  const d = new Date(t);
  switch (s) {
    case '10m':
      return t + 600_000;
    case 'hour':
      return t + HOUR;
    case 'day':
      return t + DAY;
    case 'week':
      return t + 7 * DAY;
    case 'month':
      return Date.UTC(d.getUTCFullYear(), d.getUTCMonth() + 1, 1);
    default:
      return Date.UTC(d.getUTCFullYear() + 1, 0, 1);
  }
}

const pad = (n: number) => String(n).padStart(2, '0');
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
export const WEEKDAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];

/** A step's label, short (an axis) or whole (a tooltip, a table). */
export function stepLabel(t: number, s: Step, long = false): string {
  const d = new Date(t);
  const day = `${d.getUTCDate()} ${MONTHS[d.getUTCMonth()]}`;
  const hm = `${pad(d.getUTCHours())}:${pad(d.getUTCMinutes())}`;
  switch (s) {
    case '10m':
      return long ? `${day} ${hm}–${new Date(t + 600_000).toISOString().slice(11, 16)}Z` : hm;
    case 'hour':
      return long ? `${day} ${hm}–${pad((d.getUTCHours() + 1) % 24)}:00Z` : `${pad(d.getUTCHours())}Z`;
    case 'day':
      return long ? `${WEEKDAYS[(d.getUTCDay() + 6) % 7]} ${day} ${d.getUTCFullYear()}` : day;
    case 'week':
      return long ? `Week of ${day} ${d.getUTCFullYear()}` : day;
    case 'month':
      return long ? `${MONTHS[d.getUTCMonth()]} ${d.getUTCFullYear()}` : `${MONTHS[d.getUTCMonth()]}${d.getUTCMonth() === 0 ? ` ${String(d.getUTCFullYear()).slice(2)}` : ''}`;
    default:
      return String(d.getUTCFullYear());
  }
}

export interface Bucket {
  t: number;
  /** QSOs by mode group, in GROUPS order. */
  by: number[];
  n: number;
  /** New stations (first QSO with the call in the logbook) and new DXCC entities. */
  fresh: number;
  dxcc: number;
}

/** Every step of [from, to), the QSOs in each (empty steps too). A span too long for its step is cut to its last
 *  400 steps. */
export function timeline(qs: readonly Q[], from: number, to: number, s: Step): Bucket[] {
  const out: Bucket[] = [];
  const at = new Map<number, Bucket>();
  let t = stepStart(from, s);
  const end = Math.max(to, t + 1);
  for (let i = 0; t < end && i < 5000; i++, t = stepNext(t, s)) {
    const b = { t, by: [0, 0, 0], n: 0, fresh: 0, dxcc: 0 };
    out.push(b);
    at.set(t, b);
  }
  for (const q of qs) {
    const b = at.get(stepStart(q.t, s));
    if (!b) continue;
    b.by[GROUPS.indexOf(q.group)]!++;
    b.n++;
    if (q.firstCall) b.fresh++;
    if (q.firstDxcc) b.dxcc++;
  }
  return out.length > 400 ? out.slice(-400) : out;
}

/** Running totals over time: QSOs, DXCC entities and squares (the logbook's firsts, so a period's start counts what
 *  was worked before it), one point a QSO. */
export function cumulative(all: readonly Q[], shown: readonly Q[]): { t: number; qsos: number; dxcc: number; squares: number }[] {
  if (!shown.length) return [];
  const from = shown[0]!.t;
  let dxcc = 0;
  let squares = 0;
  for (const q of all) {
    if (q.t >= from) break;
    if (q.firstDxcc) dxcc++;
    if (q.firstSquare) squares++;
  }
  const out: { t: number; qsos: number; dxcc: number; squares: number }[] = [];
  let n = 0;
  for (const q of shown) {
    n++;
    if (q.firstDxcc) dxcc++;
    if (q.firstSquare) squares++;
    out.push({ t: q.t, qsos: n, dxcc, squares });
  }
  return out;
}

/** The most QSOs in any `windowMs` (a sliding window), and when it started. */
export function bestRate(qs: readonly Q[], windowMs: number): { n: number; from: number } {
  let best = { n: 0, from: 0 };
  let i = 0;
  for (let j = 0; j < qs.length; j++) {
    while (qs[j]!.t - qs[i]!.t >= windowMs) i++;
    if (j - i + 1 > best.n) best = { n: j - i + 1, from: qs[i]!.t };
  }
  return best;
}

/** Operating time, by contest rules: gaps between QSOs of `breakMs` or more are off time. The breaks, longest
 *  first. */
export function onTime(qs: readonly Q[], breakMs = 30 * 60_000): { onMs: number; breaks: { from: number; to: number }[] } {
  let onMs = 0;
  const breaks: { from: number; to: number }[] = [];
  for (let i = 1; i < qs.length; i++) {
    const gap = qs[i]!.t - qs[i - 1]!.t;
    if (gap >= breakMs) breaks.push({ from: qs[i - 1]!.t, to: qs[i]!.t });
    else onMs += gap;
  }
  breaks.sort((a, b) => b.to - b.from - (a.to - a.from));
  return { onMs, breaks };
}

/** The rate over the last hour at each 10 minutes (QSOs an hour, a rolling 60 minutes). */
export function rollingRate(qs: readonly Q[], from: number, to: number): { t: number; rate: number }[] {
  const out: { t: number; rate: number }[] = [];
  let i = 0;
  let j = 0;
  for (let t = stepStart(from, '10m') + 600_000; t <= to + 600_000 && out.length < 2000; t += 600_000) {
    while (j < qs.length && qs[j]!.t < t) j++;
    while (i < j && qs[i]!.t < t - HOUR) i++;
    out.push({ t, rate: j - i });
  }
  return out;
}

// ---------------------------------------------------------------------------------------------------------------
// Counts

export interface Kpis {
  qsos: number;
  stations: number;
  dxcc: number;
  squares: number;
  continents: string[];
  zones: number;
  prefixes: number;
  dupes: number;
  best: Q | null;
  activeDays: number;
  newStations: number;
  newDxcc: number;
  first: number;
  last: number;
}

export function kpis(qs: readonly Q[]): Kpis {
  const calls = new Set<string>();
  const dx = new Set<string>();
  const sq = new Set<string>();
  const ct = new Set<string>();
  const zn = new Set<number>();
  const px = new Set<string>();
  const days = new Set<number>();
  let best: Q | null = null;
  let dupes = 0;
  let newStations = 0;
  let newDxcc = 0;
  for (const q of qs) {
    calls.add(baseCall(q.call));
    if (q.dxcc) dx.add(q.dxcc);
    if (q.square) sq.add(q.square);
    if (q.cont) ct.add(q.cont);
    if (q.cq) zn.add(q.cq);
    if (q.prefix) px.add(q.prefix);
    days.add(Math.floor(q.t / DAY));
    if (q.exact && (!best || q.km > best.km)) best = q;
    if (q.dupe) dupes++;
    if (q.firstCall) newStations++;
    if (q.firstDxcc) newDxcc++;
  }
  const CONT_ORDER = ['EU', 'AS', 'AF', 'NA', 'SA', 'OC', 'AN'];
  return {
    qsos: qs.length,
    stations: calls.size,
    dxcc: dx.size,
    squares: sq.size,
    continents: [...ct].sort((a, b) => CONT_ORDER.indexOf(a) - CONT_ORDER.indexOf(b)),
    zones: zn.size,
    prefixes: px.size,
    dupes,
    best,
    activeDays: days.size,
    newStations,
    newDxcc,
    first: qs[0]?.t ?? 0,
    last: qs.at(-1)?.t ?? 0,
  };
}

/** Counts of each key, most first (ties by name). */
export function countBy<K extends string | number>(qs: readonly Q[], key: (q: Q) => K | '' | 0 | null): [K, number][] {
  const m = new Map<K, number>();
  for (const q of qs) {
    const k = key(q);
    if (k === '' || k === 0 || k === null) continue;
    m.set(k as K, (m.get(k as K) ?? 0) + 1);
  }
  return [...m].sort((a, b) => b[1] - a[1] || String(a[0]).localeCompare(String(b[0])));
}

/** The bands the QSOs are on, in band order. */
export function bandsOf(qs: readonly Q[]): string[] {
  return [...new Set(qs.map((q) => q.band).filter(Boolean))].sort((a, b) => bandRank(a) - bandRank(b) || a.localeCompare(b));
}

/** A grid of counts: rows × columns. */
export interface Grid {
  rows: string[];
  cols: string[];
  cells: number[][];
}

/** QSOs by band (rows, band order) and mode (columns, most used first). */
export function bandByMode(qs: readonly Q[]): Grid {
  const rows = bandsOf(qs);
  const cols = countBy(qs, (q) => q.mode).map(([m]) => m);
  const cells = rows.map(() => cols.map(() => 0));
  for (const q of qs) {
    const r = rows.indexOf(q.band);
    const c = cols.indexOf(q.mode);
    if (r >= 0 && c >= 0) cells[r]![c]!++;
  }
  return { rows, cols, cells };
}

/** QSOs by band (rows) and UTC hour (columns 00–23): when each band gives QSOs. */
export function bandByHour(qs: readonly Q[]): Grid {
  const rows = bandsOf(qs);
  const cols = Array.from({ length: 24 }, (_, h) => pad(h));
  const cells = rows.map(() => cols.map(() => 0));
  for (const q of qs) {
    const r = rows.indexOf(q.band);
    if (r >= 0) cells[r]![new Date(q.t).getUTCHours()]!++;
  }
  return { rows, cols, cells };
}

/** QSOs by weekday (rows, Monday first) and UTC hour (columns). */
export function weekByHour(qs: readonly Q[]): Grid {
  const cells = WEEKDAYS.map(() => Array.from({ length: 24 }, () => 0));
  for (const q of qs) {
    const d = new Date(q.t);
    cells[(d.getUTCDay() + 6) % 7]![d.getUTCHours()]!++;
  }
  return { rows: WEEKDAYS, cols: Array.from({ length: 24 }, (_, h) => pad(h)), cells };
}

/** A contest's hour-by-hour sheet: each hour with QSOs (rows) by band (columns), and the hour's total. */
export function hourSheet(qs: readonly Q[]): { bands: string[]; hours: { t: number; by: number[]; n: number }[] } {
  const bands = bandsOf(qs);
  const at = new Map<number, { t: number; by: number[]; n: number }>();
  for (const q of qs) {
    const t = stepStart(q.t, 'hour');
    let h = at.get(t);
    if (!h) at.set(t, (h = { t, by: bands.map(() => 0), n: 0 }));
    h.by[bands.indexOf(q.band)]!++;
    h.n++;
  }
  return { bands, hours: [...at.values()].sort((a, b) => a.t - b.t) };
}

/** A contest's summary by band: QSOs, their share, the multipliers each band gave (DXCC, CQ zones, WPX prefixes,
 *  each band's own), and the totals. */
export function bandSummary(qs: readonly Q[]): { band: string; qsos: number; share: number; dxcc: number; zones: number; prefixes: number; dupes: number }[] {
  const rows = bandsOf(qs).map((band) => {
    const on = qs.filter((q) => q.band === band);
    return {
      band,
      qsos: on.length,
      share: qs.length ? on.length / qs.length : 0,
      dxcc: new Set(on.map((q) => q.dxcc).filter(Boolean)).size,
      zones: new Set(on.map((q) => q.cq).filter(Boolean)).size,
      prefixes: new Set(on.map((q) => q.prefix).filter(Boolean)).size,
      dupes: on.filter((q) => q.dupe).length,
    };
  });
  return rows;
}

/** Days with QSOs: day start (UTC ms) to count. */
export function perDay(qs: readonly Q[]): Map<number, number> {
  const m = new Map<number, number>();
  for (const q of qs) {
    const d = Math.floor(q.t / DAY) * DAY;
    m.set(d, (m.get(d) ?? 0) + 1);
  }
  return m;
}

// ---------------------------------------------------------------------------------------------------------------
// Where

export interface Country {
  dxcc: string;
  iso2: string;
  cont: string;
  n: number;
  bands: string[];
  modes: string[];
  first: number;
  last: number;
}

export function countries(qs: readonly Q[]): Country[] {
  const m = new Map<string, Country & { b: Set<string>; m: Set<string> }>();
  for (const q of qs) {
    if (!q.dxcc) continue;
    let c = m.get(q.dxcc);
    if (!c) m.set(q.dxcc, (c = { dxcc: q.dxcc, iso2: q.iso2, cont: q.cont, n: 0, bands: [], modes: [], first: q.t, last: q.t, b: new Set(), m: new Set() }));
    c.n++;
    c.b.add(q.band);
    c.m.add(q.mode);
    c.first = Math.min(c.first, q.t);
    c.last = Math.max(c.last, q.t);
  }
  return [...m.values()]
    .map(({ b, m: ms, ...c }) => ({ ...c, bands: [...b].sort((x, y) => bandRank(x) - bandRank(y)), modes: [...ms].sort() }))
    .sort((a, b) => b.n - a.n || a.dxcc.localeCompare(b.dxcc));
}

/** Distance bands (km), for a histogram: edges, the last open-ended. */
export const KM_EDGES = [0, 500, 1000, 2000, 3000, 5000, 8000, 12000, 16000];
export function kmLabel(i: number): string {
  const a = KM_EDGES[i]!;
  const b = KM_EDGES[i + 1];
  const k = (v: number) => (v >= 1000 ? `${v / 1000}k` : String(v));
  return b === undefined ? `${k(a)}+` : `${k(a)}–${k(b)}`;
}

/** QSOs by distance (their square known) in KM_EDGES' bands. */
export function byDistance(qs: readonly Q[]): number[] {
  const out = KM_EDGES.map(() => 0);
  for (const q of qs) {
    if (!q.exact) continue;
    let i = KM_EDGES.length - 1;
    while (i > 0 && q.km < KM_EDGES[i]!) i--;
    out[i]!++;
  }
  return out;
}

export const COMPASS = ['N', 'NNE', 'NE', 'ENE', 'E', 'ESE', 'SE', 'SSE', 'S', 'SSW', 'SW', 'WSW', 'W', 'WNW', 'NW', 'NNW'];

/** QSOs by bearing from the station (their square known, or their country's middle if `rough`), in 16 sectors from
 *  north. */
export function byBearing(qs: readonly Q[], rough = false): number[] {
  const out = COMPASS.map(() => 0);
  for (const q of qs) {
    if (!Number.isFinite(q.deg) || (!q.exact && !rough)) continue;
    out[Math.round(q.deg / 22.5) % 16]!++;
  }
  return out;
}

/** QSOs by square: count, and the best (longest) of each square's distances. */
export function squares(qs: readonly Q[]): Map<string, number> {
  const m = new Map<string, number>();
  for (const q of qs) if (q.square) m.set(q.square, (m.get(q.square) ?? 0) + 1);
  return m;
}

// ---------------------------------------------------------------------------------------------------------------
// Signals

/** A histogram of reports (dB): steps of `step` dB from `lo` to `hi`. */
export function reportHist(values: readonly number[], lo = -27, hi = 21, step = 3): { from: number; n: number }[] {
  const out: { from: number; n: number }[] = [];
  for (let v = lo; v < hi; v += step) out.push({ from: v, n: 0 });
  for (const v of values) {
    if (!Number.isFinite(v)) continue;
    const i = Math.min(out.length - 1, Math.max(0, Math.floor((v - lo) / step)));
    out[i]!.n++;
  }
  return out;
}

export function median(v: readonly number[]): number {
  const s = v.filter(Number.isFinite).sort((a, b) => a - b);
  if (!s.length) return NaN;
  const m = s.length >> 1;
  return s.length % 2 ? s[m]! : (s[m - 1]! + s[m]!) / 2;
}

/** By band: how much better they heard me than I heard them (dB reports both ways), the median of each QSO's
 *  difference, and how many QSOs. */
export function reportBalance(qs: readonly Q[]): { band: string; diff: number; n: number; rcvd: number; sent: number }[] {
  const both = qs.filter((q) => q.db && Number.isFinite(q.sent) && Number.isFinite(q.rcvd));
  return bandsOf(both)
    .map((band) => {
      const on = both.filter((q) => q.band === band);
      return { band, diff: median(on.map((q) => q.rcvd - q.sent)), n: on.length, rcvd: median(on.map((q) => q.rcvd)), sent: median(on.map((q) => q.sent)) };
    })
    .filter((r) => r.n > 0);
}

// ---------------------------------------------------------------------------------------------------------------
// Stations

export interface Station {
  call: string;
  n: number;
  bands: string[];
  modes: string[];
  first: number;
  last: number;
  name: string;
  dxcc: string;
  iso2: string;
}

export function stations(qs: readonly Q[]): Station[] {
  const m = new Map<string, Station & { b: Set<string>; m: Set<string> }>();
  for (const q of qs) {
    const k = baseCall(q.call);
    let s = m.get(k);
    if (!s) m.set(k, (s = { call: k, n: 0, bands: [], modes: [], first: q.t, last: q.t, name: '', dxcc: q.dxcc, iso2: q.iso2, b: new Set(), m: new Set() }));
    s.n++;
    s.b.add(q.band);
    s.m.add(q.mode);
    s.last = Math.max(s.last, q.t);
    if (q.name) s.name = q.name;
  }
  return [...m.values()]
    .map(({ b, m: ms, ...s }) => ({ ...s, bands: [...b].sort((x, y) => bandRank(x) - bandRank(y)), modes: [...ms].sort() }))
    .sort((a, b) => b.n - a.n || b.last - a.last);
}

/** The logbook's firsts in the QSOs shown: a new DXCC entity, continent or CQ zone, newest first. */
export function firsts(qs: readonly Q[]): { q: Q; what: string[] }[] {
  const out: { q: Q; what: string[] }[] = [];
  for (const q of qs) {
    const what = [q.firstDxcc ? 'DXCC' : '', q.firstCont ? 'continent' : '', q.firstZone ? `zone ${q.cq}` : ''].filter(Boolean);
    if (what.length) out.push({ q, what });
  }
  return out.reverse();
}

// ---------------------------------------------------------------------------------------------------------------
// Awards

/** DXCC entities by band: each entity (rows, most bands first) and the bands it's worked on (band slots). */
export function dxccSlots(qs: readonly Q[]): { bands: string[]; rows: { dxcc: string; iso2: string; on: number[]; slots: number }[]; slots: number } {
  const bands = bandsOf(qs);
  const m = new Map<string, { dxcc: string; iso2: string; on: number[]; slots: number }>();
  for (const q of qs) {
    if (!q.dxcc) continue;
    let r = m.get(q.dxcc);
    if (!r) m.set(q.dxcc, (r = { dxcc: q.dxcc, iso2: q.iso2, on: bands.map(() => 0), slots: 0 }));
    r.on[bands.indexOf(q.band)]!++;
  }
  const rows = [...m.values()];
  for (const r of rows) r.slots = r.on.filter((n) => n > 0).length;
  rows.sort((a, b) => b.slots - a.slots || a.dxcc.localeCompare(b.dxcc));
  return { bands, rows, slots: rows.reduce((s, r) => s + r.slots, 0) };
}

/** The US states worked (STATE of QSOs with the United States, Alaska and Hawaii). */
export function usStates(qs: readonly Q[]): Set<string> {
  const us = new Set(['United States', 'Alaska', 'Hawaii']);
  return new Set(qs.filter((q) => us.has(q.dxcc) && /^[A-Z]{2}$/.test(q.state)).map((q) => q.state));
}

export interface Award {
  id: string;
  name: string;
  /** What counts, said plainly. */
  what: string;
  worked: number;
  confirmed: number;
  /** Out of (0: no total). */
  of: number;
}

/** Award progress, worked and confirmed: DXCC, WAZ, WAC, WAS (with US QSOs), squares, WPX prefixes. */
export function awards(qs: readonly Q[]): Award[] {
  const two = <K>(key: (q: Q) => K | null): [number, number] => {
    const w = new Set<K>();
    const c = new Set<K>();
    for (const q of qs) {
      const k = key(q);
      if (k === null) continue;
      w.add(k);
      if (q.confirmed) c.add(k);
    }
    return [w.size, c.size];
  };
  const US = new Set(['United States', 'Alaska', 'Hawaii']);
  const [dw, dc] = two((q) => q.dxcc || null);
  const [zw, zc] = two((q) => (q.cq >= 1 && q.cq <= 40 ? q.cq : null));
  const [cw, cc] = two((q) => (q.cont && q.cont !== 'AN' ? q.cont : null));
  const [sw, sc] = two((q) => (US.has(q.dxcc) && /^[A-Z]{2}$/.test(q.state) ? q.state : null));
  const [gw, gc] = two((q) => q.square || null);
  const [pw, pc] = two((q) => q.prefix || null);
  const out: Award[] = [
    { id: 'dxcc', name: 'DXCC', what: 'DXCC entities (countries)', worked: dw, confirmed: dc, of: DXCC_TOTAL },
    { id: 'waz', name: 'WAZ', what: 'CQ zones', worked: zw, confirmed: zc, of: 40 },
    { id: 'wac', name: 'WAC', what: 'Continents', worked: cw, confirmed: cc, of: 6 },
  ];
  if (sw) out.push({ id: 'was', name: 'WAS', what: 'US states', worked: sw, confirmed: sc, of: 50 });
  out.push({ id: 'grids', name: 'Squares', what: '4-character grid squares', worked: gw, confirmed: gc, of: 0 });
  out.push({ id: 'wpx', name: 'WPX', what: 'Call prefixes', worked: pw, confirmed: pc, of: 0 });
  return out;
}

/** A reference worked: its QSOs, the bands, the first, whether one is confirmed. */
export interface RefWorked {
  ref: string;
  qsos: number;
  bands: string[];
  first: number;
  last: number;
  confirmed: boolean;
}

/** Whether a QSO confirms a programme's reference: a QSL card or LoTW (Y, not V: a verified card or credit isn't
 *  a confirmation received), and for SIG's eQSL too. */
export function refConfirmed(q: Q, p: Programme): boolean {
  return q.confBy.paper || q.confBy.lotw || (p === 'sig' && q.confBy.eqsl);
}

/** Each programme's references worked (theirs), by reference. */
export function refsWorked(qs: readonly Q[]): Map<Programme, RefWorked[]> {
  const by = new Map<Programme, Map<string, RefWorked>>();
  for (const q of qs)
    for (const p of PROGRAMMES) {
      for (const ref of q.refs[p.id] ?? []) {
        let m = by.get(p.id);
        if (!m) by.set(p.id, (m = new Map()));
        let w = m.get(ref);
        if (!w) m.set(ref, (w = { ref, qsos: 0, bands: [], first: q.t, last: q.t, confirmed: false }));
        w.qsos++;
        if (q.band && !w.bands.includes(q.band)) w.bands.push(q.band);
        w.first = Math.min(w.first, q.t);
        w.last = Math.max(w.last, q.t);
        w.confirmed ||= refConfirmed(q, p.id);
      }
    }
  const out = new Map<Programme, RefWorked[]>();
  for (const [p, m] of by) out.set(p, [...m.values()].sort((a, b) => a.ref.localeCompare(b.ref)));
  return out;
}

// ---------------------------------------------------------------------------------------------------------------
// Export

/** A table as CSV (RFC 4180: a value with a comma, quote or line break quoted, its quotes doubled), CRLF lines. */
export function toCsv(head: readonly string[], rows: readonly (readonly (string | number)[])[]): string {
  const cell = (v: string | number) => {
    const s = typeof v === 'number' ? (Number.isFinite(v) ? String(v) : '') : v;
    return /[",\r\n]/.test(s) || /^\s|\s$/.test(s) ? `"${s.replace(/"/g, '""')}"` : s;
  };
  return [head, ...rows].map((r) => r.map(cell).join(',')).join('\r\n') + '\r\n';
}

/** QSOs as an ADIF file: every field each has (length in UTF-8 bytes, as the server's export counts them). */
export function toAdif(rows: readonly Row[], what: string): string {
  const f = (k: string, v: string) => (v ? `<${k}:${new TextEncoder().encode(v).length}>${v} ` : '');
  const head = `hl2trx logbook: ${what}\n<adif_ver:5>3.1.4 ${f('programid', 'hl2trx')}${f('created_timestamp', new Date().toISOString().slice(0, 19).replace(/[-:]/g, '').replace('T', ' '))}<eoh>\n`;
  return (
    head +
    rows
      .map(
        (r) =>
          Object.keys(r.fields)
            .sort()
            .map((k) => f(k.toLowerCase(), r.fields[k] ?? ''))
            .join('') + '<eor>',
      )
      .join('\n') +
    '\n'
  );
}

/** QSOs as a spreadsheet's rows: the fields most logs have first, then every other field any of them has. */
export function qsoTable(rows: readonly Row[]): { head: string[]; rows: string[][] } {
  const FIRST = ['QSO_DATE', 'TIME_ON', 'CALL', 'BAND', 'FREQ', 'MODE', 'SUBMODE', 'RST_SENT', 'RST_RCVD', 'GRIDSQUARE', 'NAME', 'QTH', 'COUNTRY', 'DXCC', 'CQZ', 'ITUZ', 'STATE', 'STATION_CALLSIGN', 'MY_GRIDSQUARE'];
  const all = new Set<string>();
  for (const r of rows) for (const k of Object.keys(r.fields)) if (r.fields[k]) all.add(k);
  const head = [...FIRST.filter((k) => all.has(k)), ...[...all].filter((k) => !FIRST.includes(k)).sort()];
  return { head, rows: rows.map((r) => head.map((k) => r.fields[k] ?? '')) };
}
