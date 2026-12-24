// The contest being logged: its score as it stands (contest.ts, from the page's index of the logbook), what a call would
// be in it, and what it's expected to send: what it sent on another band, else what the logbook's call history file says
// (callhist.ts), else the zone its country is in.

import { useEffect, useSyncExternalStore } from 'react';
import { create } from 'zustand';
import * as C from './contest';
import * as H from './callhist';
import * as cty from './cty';
import * as grids from './grids';
import * as LB from './logbook';
import * as LF from './logfields';
import { loadStation, onStation } from './station';

/** A call history file as kept with a logbook (its settings' `hist`; the file itself apart). */
export interface HistInfo {
  file: string;
  calls: number;
  at: number;
}
export const histOf = (b: LB.Book | null): HistInfo | null => (LB.settingsOf(b).hist as HistInfo | undefined) ?? null;

interface HistState {
  /** Whose is read (its logbook and when it was given), and it. */
  key: string;
  h: H.History | null;
  /** Why it couldn't be read. */
  error: string;
}
export const useHist = create<HistState>(() => ({ key: '', h: null, error: '' }));

const histUrl = (book: number) => `/api/log/books/${book}/history`;

/** The logbook's call history read, if it has one that isn't here yet. */
export async function readHistory(b: LB.Book | null): Promise<void> {
  const i = histOf(b);
  const key = b && i ? `${b.id}|${i.at}` : '';
  if (useHist.getState().key === key) return;
  useHist.setState({ key, h: null, error: '' });
  if (!key) return;
  try {
    const r = await fetch(histUrl(b!.id), { cache: 'no-store' });
    if (!r.ok) throw new Error(`the server said ${r.status}`);
    const h = H.parse(await r.text());
    if (useHist.getState().key === key) useHist.setState({ h });
  } catch (e) {
    if (useHist.getState().key === key) useHist.setState({ error: String((e as Error)?.message ?? e) });
  }
}

/** A file kept as a logbook's call history (null: none any more). */
export async function putHistory(b: LB.Book, file: { name: string; text: string; calls: number } | null): Promise<void> {
  const r = await fetch(histUrl(b.id), file ? { method: 'PUT', body: new Blob([file.text], { type: 'text/plain' }) } : { method: 'DELETE' });
  if (!r.ok) throw new Error(((await r.json().catch(() => null)) as { error?: string } | null)?.error ?? (r.status === 413 ? 'the file is too big (8 MB at most)' : `the server said ${r.status}`));
  const { hist: _, ...settings } = LB.settingsOf(b);
  if (file) settings.hist = { file: file.name, calls: file.calls, at: Date.now() } satisfies HistInfo;
  await LB.updateBook(b.id, { name: b.name, station_call: b.station_call, operator: b.operator, my_grid: b.my_grid, contest: b.contest, settings });
}

// ---------------------------------------------------------------------------------------------------------------
// The score

/** The country table in (asked for if not). */
export const ctyReady = (): boolean => !!cty.lookup('K1ABC');

let last: { idx: LF.Index; key: string; s: C.Score | null } | null = null;

/** The score of a logbook as it stands: null when its contest's rules aren't here (or it's no contest's, or the country
 *  table isn't in yet). Kept until the logbook, its settings or the station changes. */
export function scoreOf(b: LB.Book | null, st = LB.useLog.getState()): C.Score | null {
  const r = b ? C.rulesOf(b.contest) : null;
  if (!b || !r || !ctyReady()) return null;
  const me = loadStation();
  const call = b.station_call || me.call;
  const grid = b.my_grid || me.locator;
  const sent = LB.settingsOf(b).exch ?? '';
  const key = `${b.id}|${b.contest}|${call}|${grid}|${sent}`;
  if (last?.idx !== st.lookup.idx || last.key !== key)
    last = { idx: st.lookup.idx, key, s: C.score(r, C.meOf(call, grid, sent, cty.lookup), C.contactsOf(st.lookup.idx, b.id), cty.lookup) };
  return last.s;
}

let ctyIn = 0;
const onCty = (f: () => void) => {
  const a = cty.onReady(() => {
    ctyIn = 1;
    f();
  });
  const b = onStation(f);
  return () => {
    a();
    b();
  };
};

const look = () => `${ctyIn}|${loadStation().call}|${loadStation().locator}`;

/** The contest logbook in use and its score. Null: the logbook in use isn't a contest's. `score` null: not known. */
export function useContest(): { book: LB.Book; score: C.Score | null } | null {
  useSyncExternalStore(onCty, look, look);
  const book = LB.useLog((s) => LB.activeBook(s));
  const score = LB.useLog((s) => scoreOf(LB.activeBook(s), s));
  const at = histOf(book)?.at;
  useEffect(() => void readHistory(book), [book?.id, at]);
  return book?.contest ? { book, score } : null;
}

/** What a station is expected to send, and what says so: null nothing does (or a serial number, new each time). */
export function expectedOf(b: LB.Book | null, call: string, st = LB.useLog.getState()): { text: string; from: string } | null {
  const c = call.trim().toUpperCase();
  if (!b || c.length < 3) return null;
  const r = C.rulesOf(b.contest);
  if (/^CQ-WPX-/i.test(b.contest)) return null;
  const at = cty.lookup(c);
  const w = r && r.dupe !== 'once' ? LF.workedOf(st.lookup, c).filter((x) => x.book === b.id) : [];
  for (const x of w) {
    const i = st.lookup.idx.id.indexOf(x.id);
    const said = H.byGrid(b.contest) ? st.lookup.idx.grid[i]?.slice(0, 4) : st.lookup.idx.exch?.[i];
    // (another year's isn't this one's: a state may stay, a power may not)
    const text = said ? C.words(said).join(' ') : '';
    if (text) return { text, from: `sent on ${x.band}` };
  }
  const h = useHist.getState();
  const rec = h.h && h.key.startsWith(`${b.id}|`) ? H.find(h.h, c) : null;
  const text = rec ? H.expected(b.contest, rec, at) : '';
  if (text) return { text, from: histOf(b)?.file ?? 'the call history' };
  // (the US is in three zones, and its calls don't say which)
  if (/^CQ-WW-/i.test(b.contest) && at && at.name !== 'United States' && at.name !== 'Canada' && !/\/(MM|AM)$/.test(c)) return { text: String(at.cq).padStart(2, '0'), from: `${at.name}’s zone` };
  return null;
}

/** What working a call now would be, in the contest being logged: null not known (no contest, no rules here, no call). */
export function verdictOf(b: LB.Book | null, call: string, band: string, mode: string, exch = '', grid = '', st = LB.useLog.getState()): C.Verdict | null {
  const s = scoreOf(b, st);
  if (!s) return null;
  const e = exch.trim() || (H.byGrid(b!.contest) && grid.trim()) ? '' : (expectedOf(b, call, st)?.text ?? '');
  return C.verdict(s, { call, band, mode, exch, grid }, cty.lookup, e);
}

// A decoded call that would be a new multiplier, for the marks on calls (logbook.ts, `markNow`): only what's certain
// (its country or prefix, or the locator it was heard sending), not what it's expected to send.
LB.setMultHook((b, call, band, mode, st) => {
  const v = verdictOf(b, call, band, mode, '', H.byGrid(b.contest) ? grids.gridOf(call) : '', st);
  return v?.kind === 'mult' && v.mults.some((m) => !m.guess);
});
