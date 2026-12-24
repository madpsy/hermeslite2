// Activating: a POTA park (or several at once), a SOTA summit, a WWFF area. While it's on, each QSO logged carries this
// station's reference(s) as ADIF has them, a dupe is what the programme calls one, and the QSOs count towards a valid
// activation: 10 in a UTC day for a park, 4 different stations in one for a summit, 44 in all for an area.
//
// The rules, without the page or the server: ui/actctl.ts reads the logbook's QSOs, ui/Activation.tsx shows it.

import * as LF from './logfields';
import { baseCall, splitRefs } from './logstats';
import type { Prog } from './refdir';

export const PROG_NAME: Record<Prog, string> = { pota: 'POTA', sota: 'SOTA', wwff: 'WWFF' };
/** QSOs (SOTA: stations) that make an activation valid. */
export const NEED: Record<Prog, number> = { pota: 10, sota: 4, wwff: 44 };
const PROGS: Prog[] = ['pota', 'sota', 'wwff'];
const DAY = 86_400_000;

export interface Activation {
  on: boolean;
  /** This station's references: any number of parks, one summit, one area ('' none). */
  pota: string[];
  sota: string;
  wwff: string;
  /** When it began (ms), 0 never. */
  startedMs: number;
}
export const NONE: Activation = { on: false, pota: [], sota: '', wwff: '', startedMs: 0 };

/** One reference being activated. */
export interface Mine {
  prog: Prog;
  ref: string;
}
export const mine = (a: Activation): Mine[] => [
  ...a.pota.map((ref) => ({ prog: 'pota' as const, ref })),
  ...(a.sota ? [{ prog: 'sota' as const, ref: a.sota }] : []),
  ...(a.wwff ? [{ prog: 'wwff' as const, ref: a.wwff }] : []),
];

/** A reference's programme, by its shape: G/LD-001 a summit, GFF-0001 an area, US-0001 a park. Null: none of them. */
export function progOf(ref: string): Prog | null {
  if (/^[A-Z0-9]{1,8}\/[A-Z0-9]{2}-\d{3}$/.test(ref)) return 'sota';
  if (/^[A-Z0-9]{1,4}FF-\d{4}$/.test(ref)) return 'wwff';
  if (/^[A-Z0-9]{1,4}-\d{4,5}$/.test(ref)) return 'pota';
  return null;
}

/** References typed ("us-0001, us-0002 g/ld-001"), or why they can't be activated. */
export function parseRefs(text: string): { refs: Pick<Activation, 'pota' | 'sota' | 'wwff'> } | { error: string } {
  const out = { pota: [] as string[], sota: '', wwff: '' };
  for (const r of text.toUpperCase().split(/[\s,;]+/).filter(Boolean)) {
    const p = progOf(r);
    if (!p) return { error: `${r} isn’t a reference: a park is like US-0001, a summit G/LD-001, a WWFF area GFF-0001` };
    if (p === 'pota') {
      if (!out.pota.includes(r)) out.pota.push(r);
    } else if (out[p] && out[p] !== r) return { error: `One ${p === 'sota' ? 'summit' : 'WWFF area'} at a time: ${out[p]} or ${r}` };
    else out[p] = r;
  }
  return out.pota.length || out.sota || out.wwff ? { refs: out } : { error: 'Your reference first: a park (US-0001), a summit (G/LD-001) or a WWFF area (GFF-0001)' };
}

export const refsText = (a: Activation): string => mine(a).map((m) => m.ref).join(', ');

const dayOf = (ms: number) => Math.floor(ms / DAY) * DAY;

/** Begun (or gone on with: the same references on the same UTC day keep what was worked then). */
export function begin(was: Activation, refs: Pick<Activation, 'pota' | 'sota' | 'wwff'>, now: number): Activation {
  const same = refsText(was) === refsText({ ...NONE, ...refs }) && was.startedMs > 0 && dayOf(was.startedMs) === dayOf(now);
  return { on: true, ...refs, startedMs: same ? was.startedMs : now };
}

/** Left on by mistake, perhaps: begun on an earlier UTC day. */
export const stale = (a: Activation, now: number): boolean => a.on && dayOf(now) > dayOf(a.startedMs);

// ---- kept (for the session)

const KEY = 'hl2trx.activation';

export function load(): Activation {
  try {
    const j = JSON.parse(localStorage.getItem(KEY) ?? 'null') as Partial<Activation> | null;
    if (!j || typeof j !== 'object') return NONE;
    const r = parseRefs([...(Array.isArray(j.pota) ? j.pota : []), j.sota ?? '', j.wwff ?? ''].join(' '));
    if ('error' in r) return NONE;
    const startedMs = Number.isFinite(j.startedMs) ? Number(j.startedMs) : 0;
    return { on: j.on === true, ...r.refs, startedMs };
  } catch {
    return NONE;
  }
}

let now_: Activation | null = null;
const listeners = new Set<() => void>();
/** The activation as it is. */
export const current = (): Activation => (now_ ??= load());
export function save(a: Activation): void {
  now_ = a;
  try {
    localStorage.setItem(KEY, JSON.stringify(a));
  } catch {
    /* (storage blocked: kept for the page) */
  }
  for (const f of listeners) f();
}
export function onActivation(f: () => void): () => void {
  listeners.add(f);
  return () => listeners.delete(f);
}

// ---- the QSOs

const MY: Record<Prog, string> = { pota: 'MY_POTA_REF', sota: 'MY_SOTA_REF', wwff: 'MY_WWFF_REF' };
const THEIRS: Record<Prog, string> = { pota: 'POTA_REF', sota: 'SOTA_REF', wwff: 'WWFF_REF' };

/** A new QSO with this station's references on it, over the logbook's own (`book`: its my_refs), not over any the
 * operator gave. MY_SIG and MY_SIG_INFO, which name one programme: the parks', else the area's, else the summit's.
 * Not one dated before the day it began (an old QSO being put in). */
export function stamp(fields: LF.Fields, a: Activation, book: Record<string, string> = {}): LF.Fields {
  if (!a.on) return fields;
  const at = LF.fromAdif(fields.QSO_DATE ?? '', fields.TIME_ON ?? '');
  if (Number.isFinite(at) && at < dayOf(a.startedMs)) return fields;
  const f = { ...fields };
  const refs: Record<Prog, string> = { pota: a.pota.join(','), sota: a.sota, wwff: a.wwff };
  for (const p of PROGS) {
    const own = LF.normalizePotaRefs(book[MY[p]]);
    if (refs[p] && (!f[MY[p]] || f[MY[p]] === own)) f[MY[p]] = refs[p];
  }
  const sig = a.pota.length ? 'pota' : a.wwff ? 'wwff' : 'sota';
  if (!f.MY_SIG && !f.MY_SIG_INFO) Object.assign(f, { MY_SIG: PROG_NAME[sig], MY_SIG_INFO: refs[sig] });
  return f;
}

/** A mode as the programmes tell them apart: each data mode its own, both sidebands one. */
const modeKey = (m: string) => (/^(USB|LSB)$/.test(m.toUpperCase()) ? 'SSB' : m.toUpperCase());

/** Whether a QSO was made at one of this station's references. */
export const at = (f: LF.Fields, m: Mine): boolean => splitRefs(f[MY[m.prog]]).includes(m.ref);

export interface Tally {
  prog: Prog;
  ref: string;
  need: number;
  /** What counts towards it: today's (UTC), WWFF's every day's. */
  count: number;
  today: number;
  /** Today's with a station at a reference of the same programme. */
  p2p: number;
}

/** How the logbook's QSOs count for a reference, on `now`'s UTC day: a station again on another band, in another mode
 * (or, for a park, at another park); for a summit once a day whatever it's on. */
export function tally(rows: readonly LF.Fields[], m: Mine, now: number): Tally {
  const day = LF.adifTime(now).date;
  const seen = new Map<string, Set<string>>();
  let p2p = 0;
  for (const f of rows) {
    if (!at(f, m)) continue;
    const theirs = splitRefs(f[THEIRS[m.prog]]);
    const date = f.QSO_DATE ?? '';
    if (date === day && theirs.length) p2p++;
    const call = (f.CALL ?? '').toUpperCase();
    const key = m.prog === 'sota' ? `${date}|${baseCall(call)}` : `${date}|${call}|${(f.BAND ?? '').toUpperCase()}|${modeKey(LF.modeOf(f))}`;
    // (a park's station counts once for each of its parks; no park beside one, nothing more)
    const had = seen.get(key) ?? new Set<string>();
    seen.set(key, had);
    if (m.prog === 'pota') for (const t of theirs) had.add(t);
  }
  let count = 0;
  let today = 0;
  for (const [k, had] of seen) {
    const n = Math.max(1, had.size);
    if (k.startsWith(`${day}|`)) today += n;
    count += n;
  }
  return { prog: m.prog, ref: m.ref, need: NEED[m.prog], count: m.prog === 'wwff' ? count : today, today, p2p };
}

/** The QSOs of this activation among a station's (since it began, on this UTC day). */
export const inThis = (worked: readonly LF.Worked[], book: number, a: Activation, now: number): LF.Worked[] => {
  const since = Math.max(a.startedMs, dayOf(now));
  return worked.filter((w) => w.book === book && w.at >= since);
};

/** The parks today's QSOs were logged with, by QSO (the index of the logbooks hasn't them; ui/actctl.ts puts them here). */
let parks: ReadonlyMap<number, string> = new Map();
export const setParks = (m: ReadonlyMap<number, string>): void => void (parks = m);

/** The QSO that makes another with the station now add nothing for any of the references: the band and mode worked
 * already (a summit alone: the station), unless it's at a park (`theirs`) it wasn't at then. Null: it counts. */
export function dupe(worked: readonly LF.Worked[], book: number, a: Activation, band: string, mode: string, now: number, theirs = ''): LF.Worked | null {
  const here = inThis(worked, book, a, now);
  if (!a.pota.length && !a.wwff) return here[0] ?? null;
  const same = here.filter((w) => w.band === band && modeKey(w.mode) === modeKey(mode));
  if (!same.length) return null;
  if (a.pota.length) {
    const had = same.flatMap((w) => splitRefs(parks.get(w.id)));
    if (splitRefs(theirs).some((p) => !had.includes(p))) return null;
  }
  return same[0]!;
}

// ---- POTA's own spots: this station's

export interface SelfSpot {
  activator: string;
  spotter: string;
  /** kHz. */
  frequency: string;
  reference: string;
  mode: string;
  comments: string;
}

/** This station's spot for POTA, or why there can't be one yet. */
export function selfSpot(a: Activation, call: string, hz: number, mode: string, comments: string): { spot: SelfSpot } | { error: string } {
  const c = call.trim().toUpperCase();
  if (!a.pota.length) return { error: 'No park is being activated' };
  if (!c) return { error: 'Your callsign isn’t set' };
  if (!LF.bandOf(hz)) return { error: 'The transmitter isn’t on an amateur band' };
  if (!mode) return { error: 'No mode: open a receiver first' };
  return { spot: { activator: c, spotter: c, frequency: String(Math.round(hz / 100) / 10), reference: a.pota[0]!, mode: modeKey(mode), comments: comments.trim().slice(0, 200) } };
}

/** The comment offered: the other parks, which a spot has no place for. */
export const spotComment = (a: Activation): string => (a.pota.length > 1 ? `${a.pota.length}-fer: ${a.pota.join(' ')}` : '');
