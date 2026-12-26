// The logbooks on this page: the station's, from the server (server/src/logbook.rs: every session and page shares
// them, and each hears at once when one changes), the one this session logs into (a pref), the index of every QSO
// that the entry looks calls up in as they're typed, and the entry itself (engine/logfields.ts reckons it).
//
// The entry's call is the CW and RTTY windows' call box too: one call, typed in either, as a contest logger's entry
// window is the keyer's. A QSO is logged by the entry (Enter), by the decoders' sequencing (FT8, FT4: logQso), or
// by the CW and RTTY windows' Log (into the entry, to finish and log).

import { create } from 'zustand';
import * as LF from './logfields';
import * as P from './prefs';
import * as M from './cwmem';
import * as V from './vfos';
import * as vfo from './vfo';
import * as qsolog from './qsolog';
import { label as decoderLabel } from './decoders/spec';
import { kv } from './kv';
import { loadStation, movedTo, onStation } from './station';
import * as report from './report';
import * as Q from './qrz';
import * as windows from './windows';
import * as U from './uploads';
import * as C from './contest';
import { Mode } from '../wire/gen/control_pb';
import { notify, useStore } from '../store';
import { refOf, type Spot } from './spots';
import { PROG_OF, THEIR_REFS, type Prog } from './refdir';
import * as Act from './activation';
import type { Cond } from './logfilter';

export interface Book {
  id: number;
  name: string;
  station_call: string;
  operator: string;
  my_grid: string;
  contest: string;
  settings: BookSettings;
  created_ms: number;
  count: number;
  last_ms: number;
}

/** A logbook's own settings (any more go here: the server keeps them as they are). */
export interface BookSettings {
  dupe?: LF.DupeRule;
  /** How far back a QSO makes a dupe, hours (none, 0: the whole logbook). */
  dupe_h?: number;
  /** The exchange sent ("#": the serial). */
  exch?: string;
  [k: string]: unknown;
}

export interface QsoRow {
  id: number;
  book: number;
  fields: LF.Fields;
  created_ms: number;
  updated_ms: number;
  /** Its uploads, per service (none: not sent anywhere). */
  up?: Record<string, U.Up>;
}

/** The Super Check Partial list's state, as the server keeps it (server/src/scp.rs). */
export interface ScpInfo {
  count: number;
  release: string;
  at_ms: number;
  from: '' | 'fetched' | 'file' | 'off';
  error: string;
}

interface LogState {
  books: Book[];
  scpInfo: ScpInfo | null;
  /** Its calls (sorted), as read for scpInfo's at_ms. */
  scp: string[];
  lookup: LF.Lookup;
  /** The logbooks' version as last read (the server's: it moves at every change). */
  version: number;
  /** The logbook can't be used here (signed out, or a page that may only listen): why. */
  denied: string | null;
  draft: LF.Draft;
  /** The edited QSO's revision as read (a save over another page's change is refused). */
  editingRev: number | null;
  /** ...and the QSO as read. */
  editingRow: QsoRow | null;
  /** The last thing logging said (an error, a warning). */
  status: { text: string; bad: boolean } | null;
  /** The last change made to the QSOs logged (one's edit, many's, a delete), with its number to undo it by. */
  done: { text: string; batch: number | null; bad: boolean; n: number } | null;
  /** The ADIF copies' last failure (engine/logbatch.ts): '' none. */
  copiesError: string;
  /** Uploads stopped, or with QSOs given up on, in any logbook (`U.Problem`). */
  uploads: U.Problem[];
  /** The session's callsign (its station's), kept here so what depends on it follows a change. */
  call: string;
}

export const useLog = create<LogState>(() => ({
  books: [],
  scpInfo: null,
  scp: [],
  lookup: LF.lookupOf(LF.EMPTY_INDEX),
  version: 0,
  denied: null,
  draft: LF.EMPTY_DRAFT,
  editingRev: null,
  editingRow: null,
  status: null,
  done: null,
  copiesError: '',
  uploads: [],
  call: loadStation().call,
}));

// ---------------------------------------------------------------------------------------------------------------
// The server

export async function api<T>(path: string, init?: RequestInit): Promise<T> {
  const r = await fetch(path, { cache: 'no-store', ...init, headers: init?.body && typeof init.body === 'string' ? { 'content-type': 'application/json' } : undefined });
  const j = (await r.json().catch(() => ({}))) as T & { error?: string };
  if (!r.ok) throw new Error(j.error ?? `the server said ${r.status}`);
  return j;
}
export const json = (method: string, body: unknown): RequestInit => ({ method, body: JSON.stringify(body) });

/** The logbook this session logs into: the pref's, else the first. */
export function activeBook(st: LogState = useLog.getState()): Book | null {
  const want = P.get('logBook');
  const chosen = st.books.find((b) => b.id === want);
  if (chosen && forSession(chosen, st.call)) return chosen;
  // (the session's callsign changed, or none chosen: its callsign's logbook, else one for any callsign)
  return st.books.find((b) => b.station_call && forSession(b, st.call)) ?? st.books.find((b) => forSession(b, st.call)) ?? chosen ?? st.books[0] ?? null;
}

/** Whether a session of this callsign may log into a logbook: one of its callsign, or one for any (none of its own). */
export function forSession(b: Book, call: string): boolean {
  const its = (b.station_call ?? '').trim().toUpperCase();
  const mine = call.trim().toUpperCase();
  return !its || !mine || its === mine;
}

export function setActive(id: number): void {
  P.put('logBook', id);
  const st = useLog.getState();
  const d = st.draft;
  const f = { ...d.f };
  // (its exchange in place of the other's, unless one was typed)
  if (!d.editing && (f.STX_STRING ?? '') === filledStx) {
    filledStx = stxNow(st);
    if (filledStx) f.STX_STRING = filledStx;
    else delete f.STX_STRING;
  }
  useLog.setState({ draft: { ...d, f } });
}

export const settingsOf = (b: Book | null): BookSettings => (b?.settings && typeof b.settings === 'object' ? b.settings : {});
/** The references a logbook puts on its QSOs (this station's own). */
const myRefsOf = (b: Book | null): Record<string, string> => (settingsOf(b).my_refs as Record<string, string> | undefined) ?? {};
/** When a call is a dupe in it: as chosen, else as its contest's rules say (the RSGB's: once on each data mode), else
 * once a band and mode in a contest. */
export const dupeRule = (b: Pick<Book, 'contest' | 'settings'> | null): LF.DupeRule =>
  settingsOf(b as Book | null).dupe ?? (b?.contest ? (C.rulesOf(b.contest)?.dupe ?? (LF.isRsgb(b.contest) ? 'band-each' : 'band-mode')) : 'none');
/** ... and how far back, from `at`. */
export const dupesIn = (b: Pick<Book, 'contest' | 'settings'> | null, at = Date.now()): LF.Dupes => ({ rule: dupeRule(b), hours: Number(settingsOf(b as Book | null).dupe_h) || 0, at });
/** A contest logbook: the exchange fields shown. */
export const isContest = (b: Book | null): boolean => !!b?.contest || !!settingsOf(b).exch;

let refreshing: Promise<void> | null = null;
let again = false;

/** The logbooks and the index read again (one at a time; a change meanwhile reads once more after). */
export function refresh(): Promise<void> {
  if (refreshing) {
    again = true;
    return refreshing;
  }
  refreshing = (async () => {
    try {
      const [b, got] = await Promise.all([api<{ books: Book[]; version: number; scp: ScpInfo; uploads?: U.Problem[]; copies_error?: string | null }>('/api/log/books'), api<LF.Index>('/api/log/index')]);
      // (a server from before the grids: none)
      const idx: LF.Index = { ...got, grid: got.grid ?? got.id.map(() => '') };
      const was = useLog.getState().scpInfo;
      const before = useLog.getState().uploads;
      useLog.setState({ books: b.books, lookup: LF.lookupOf(idx), version: idx.version, denied: null, scpInfo: b.scp, uploads: b.uploads ?? [], copiesError: b.copies_error ?? '' });
      announceUploads(before, b.uploads ?? []);
      freshenStx();
      // (the list read again only when it has changed: it's large)
      if (b.scp.at_ms !== was?.at_ms || b.scp.count !== was?.count) await readScp();
      await migrateOld();
    } catch (e) {
      useLog.setState({ denied: (e as Error).message });
    } finally {
      refreshing = null;
      if (again) {
        again = false;
        void refresh();
      }
    }
  })();
  return refreshing;
}

let uploadsRead = false;

/** The active logbook's uploads gone wrong, said as they happen: a service stopped (and at load, one that is), more
 * QSOs given up on. */
function announceUploads(before: U.Problem[], now: U.Problem[]): void {
  const b = activeBook();
  const first = !uploadsRead;
  uploadsRead = true;
  if (!b) return;
  for (const p of now.filter((x) => x.book === b.id)) {
    const was = before.find((x) => x.book === p.book && x.service === p.service);
    const name = U.NAME[p.service] ?? p.service;
    if (p.held && p.held !== was?.held) notify(`${name} uploads of ${b.name} stopped: ${U.heldText(p.service, p.held)} (Log → Uploads…)`);
    else if (!first && p.failed > (was?.failed ?? 0)) notify(`${p.failed - (was?.failed ?? 0)} QSO(s) of ${b.name} failed to upload to ${name} (Log → Uploads… for why)`);
  }
}

/** The active logbook's upload problems (a stable list while they don't change). */
export function uploadProblems(st: LogState = useLog.getState()): U.Problem[] {
  const b = activeBook(st);
  return b ? st.uploads.filter((p) => p.book === b.id) : [];
}

async function readScp(): Promise<void> {
  const r = await fetch('/api/log/scp', { cache: 'no-store' });
  if (!r.ok) return;
  const t = await r.text();
  useLog.setState({ scp: t ? t.split('\n').filter(Boolean) : [] });
}

/** The Super Check Partial list fetched now (from supercheckpartial.com, and daily after). */
export async function fetchScp(): Promise<ScpInfo> {
  const i = await api<ScpInfo>('/api/log/scp/fetch', { method: 'POST' });
  await refresh();
  return i;
}

/** A list of one's own (a file: one call a line), kept instead (not fetched over). */
export async function uploadScp(file: Blob): Promise<ScpInfo> {
  const i = await api<ScpInfo>('/api/log/scp', { method: 'PUT', body: file });
  await refresh();
  return i;
}

/** No list (and none fetched until asked). */
export async function clearScp(): Promise<void> {
  await api('/api/log/scp', { method: 'DELETE' });
  await refresh();
}

/** As `useMark`, now (not a hook). */
export const markNow = (call: string, band: string, mode: string): LF.Mark => markIn(useLog.getState(), call, band, mode);

/** Whether a call would be a new multiplier in the contest being logged (contestnow.ts sets it). */
let multHook: ((b: Book, call: string, band: string, mode: string, st: LogState) => boolean) | null = null;
export function setMultHook(f: typeof multHook): void {
  multHook = f;
}

/** (while activating: against this activation's QSOs, by its programme's rule; whoever was worked before counts anew) */
function markIn(s: LogState, call: string, band: string, mode: string): LF.Mark {
  const b = activeBook(s);
  if (!b || !call) return null;
  const worked = LF.workedOf(s.lookup, call);
  const a = Act.current();
  if (a.on) {
    if (Act.dupe(worked, b.id, a, band, mode, Date.now())) return 'dupe';
    return Act.inThis(worked, b.id, a, Date.now()).length ? 'book' : null;
  }
  const m = LF.markOf(worked, b.id, band, mode, dupesIn(b));
  return m !== 'dupe' && m !== 'b4' && b.contest && band && multHook?.(b, call, band, mode, s) ? 'mult' : m;
}

/** How a decoded call stands against the logbook this session logs into, on this band and mode (null: new). */
export function useMark(call: string, band: string, mode: string): LF.Mark {
  return useLog((s) => markIn(s, call, band, mode));
}

const listeners = new Set<(v: number) => void>();
/** Told each change of the logbooks (on any page): the version. */
export function onChange(f: (v: number) => void): () => void {
  listeners.add(f);
  return () => listeners.delete(f);
}

/** The logbooks' version as the server announces it (on the receive connection, as it opens and at each change on
 * any page): read again if it has moved. */
export function seen(v: number): void {
  if (v !== useLog.getState().version) void refresh().then(() => listeners.forEach((f) => f(v)));
}

let started = false;
/** Following the logbooks (once, by the main window): read now (and at each version the server announces: seen);
 * the entry's call kept with the CW and RTTY windows'. */
export function start(): void {
  if (started) return;
  started = true;
  void refresh();
  // The session's callsign changed: its logbook follows (one of its callsign's), said if it's another.
  onStation(() => {
    const call = loadStation().call;
    if (call === useLog.getState().call) return;
    const was = activeBook();
    useLog.setState({ call });
    const now = activeBook();
    if (now && was && now.id !== was.id) notify(`This session is ${call || 'no callsign'} now: logging into ${now.name}`);
    else if (callMismatch()) notify(callMismatch()!);
  });
  // The entry's call looked up on QRZ.com once it stops changing (however it came: typed here or in the CW or RTTY
  // window, a click on a decoded call or a spot), its name, QTH, grid... filled in.
  let lastCall = '';
  let qrzTimer: ReturnType<typeof setTimeout> | undefined;
  useLog.subscribe((s) => {
    const c = (s.draft.f.CALL ?? '').trim().toUpperCase();
    if (c === lastCall) return;
    lastCall = c;
    clearTimeout(qrzTimer);
    if (!s.draft.editing && LF.lookupable(c)) qrzTimer = setTimeout(() => void fillDraft(c), 700);
  });
  // The one call: the CW, RTTY and PSK call boxes into the entry (a new QSO), the entry's into theirs.
  let had = M.BOOKS.map((b) => M.getCall(b));
  M.subscribeCall(() => {
    const now = M.BOOKS.map((b) => M.getCall(b));
    const changed = now.find((c, i) => c !== had[i]) ?? null;
    had = now;
    const d = useLog.getState().draft;
    if (changed !== null && !d.editing && (d.f.CALL ?? '') !== changed) useLog.setState({ draft: { ...d, f: withCall(d.f, changed, false) } });
  });
}

// ---------------------------------------------------------------------------------------------------------------
// The radio: the frequency and mode a QSO is logged with unless the entry says

/** The transmitting receiver's frequency (its dial: Hz, 0 none) and mode: its decoder's if one is open on it (FT8,
 * CW, RTTY), else its demodulator's. */
export function tuned(st: ReturnType<typeof useStore.getState> = useStore.getState()): { hz: number; mode: string } {
  const id = V.txReceiver(Object.keys(st.receivers).map(Number), st.selectedRx, st.txRx);
  if (id === null) return { hz: 0, mode: '' };
  const p = st.receivers[id]?.params;
  const dec = st.decoders[id];
  const decMode = dec && dec.kind !== 'wspr' && dec.kind !== 'fst4w' && dec.shown ? decoderLabel(dec) : '';
  return { hz: vfo.dialHz(p), mode: decMode || demodMode(p?.mode) };
}

function demodMode(m: Mode | undefined): string {
  switch (m) {
    case Mode.USB:
      return 'USB';
    case Mode.LSB:
      return 'LSB';
    case Mode.CWU:
    case Mode.CWL:
      return 'CW';
    case Mode.AM:
    case Mode.SAM:
      return 'AM';
    case Mode.FM:
      return 'FM';
    case Mode.RADE:
      // (ADIF's DIGITALVOICE, submode FREEDV: logfields)
      return 'FREEDV';
    default:
      return '';
  }
}

// ---------------------------------------------------------------------------------------------------------------
// The entry

/** The exchange sent as last filled in (the logbook's, with its serial then): moved on with the serial (another
 * operator logging into the same logbook) until typed over. */
let filledStx = '';

/** The logbook's exchange with its next serial, or ''. */
function stxNow(st: LogState): string {
  const b = activeBook(st);
  const exch = settingsOf(b).exch ?? '';
  return exch && b ? LF.exchangeSent(exch, LF.nextSerial(st.lookup.idx, b.id)) : '';
}

/** A fresh entry: empty, the frequency and mode the radio's (as it is when logged), the sent exchange the logbook's
 * with its next serial. */
function resetDraft(): LF.Draft {
  const f: LF.Fields = {};
  filled = {};
  filledStx = stxNow(useLog.getState());
  if (filledStx) f.STX_STRING = filledStx;
  return { ...LF.EMPTY_DRAFT, f };
}

/** The serial moved on (a QSO logged here or on another page): the entry's exchange with it, unless typed over. */
function freshenStx(): void {
  const st = useLog.getState();
  const d = st.draft;
  if (d.editing || (d.f.STX_STRING ?? '') !== filledStx) return;
  const now = stxNow(st);
  if (now === filledStx) return;
  filledStx = now;
  useLog.setState({ draft: { ...d, f: { ...d.f, STX_STRING: now } } });
}

/** The references last filled in from spots, by field: replaced as the call changes, until typed over. */
let filled: LF.Fields = {};

/** The reference a call is activating in a programme, as spots (not gone yet) say: its own feed's before one a
 *  comment names, the newest first; '' none. */
export function spotRefOf(spots: readonly Spot[], prog: Prog, call: string, now: number): string {
  const c = call.trim().toUpperCase();
  if (!c) return '';
  const better = (a: Spot, b: Spot) => (a.source === prog) === (b.source === prog) ? a.timeMs > b.timeMs : a.source === prog;
  let best: Spot | null = null;
  for (const s of spots) if (s.call === c && s.expiresMs > now && refOf(s, prog) && (!best || better(s, best))) best = s;
  return best ? refOf(best, prog) : '';
}

/** The park a call is activating (`spotRefOf`). */
export const potaRefOf = (spots: readonly Spot[], call: string, now: number): string => spotRefOf(spots, 'pota', call, now);

/** A new QSO's fields with its call changed, however it came (typed, the CW/RTTY call box, a keyer's QSO): the park,
 *  summit and area filled in from spots follow the call (the operator's own left alone). */
function withCall(fields: LF.Fields, call: string, editing: boolean): LF.Fields {
  const f: LF.Fields = { ...fields, CALL: call };
  if (editing) return f;
  for (const { key } of THEIR_REFS) {
    if ((f[key] ?? '') !== (filled[key] ?? '')) continue;
    const ref = spotRefOf(useStore.getState().spots, PROG_OF[key]!, call, Date.now());
    filled[key] = ref;
    if (ref) f[key] = ref;
    else delete f[key];
  }
  return f;
}

export function setField(k: string, v: string): void {
  const d = useLog.getState().draft;
  const f = k === 'CALL' ? withCall(d.f, v, d.editing !== null) : { ...d.f, [k]: v };
  useLog.setState({ draft: { ...d, f }, status: null });
  if (k === 'CALL' && !d.editing) {
    for (const b of M.BOOKS) M.setCall(v, b);
  }
}

export function setDraft(p: Partial<LF.Draft>): void {
  useLog.setState((s) => ({ draft: { ...s.draft, ...p }, status: null }));
}

/** The entry wiped (Esc, Alt+W): a new QSO, the call boxes cleared too. */
export function wipe(): void {
  const d = useLog.getState().draft;
  useLog.setState({ draft: resetDraft(), editingRev: null, editingRow: null, status: null });
  if (!d.editing) {
    for (const b of M.BOOKS) M.setCall('', b);
  }
}

/** A QSO into the entry to edit. */
export function edit(r: QsoRow): void {
  useLog.setState({ draft: LF.draftOf(r.id, r.book, r.fields), editingRev: r.updated_ms, editingRow: r, status: null });
}

/** The report from what the transmitting receiver heard in the last few seconds (RST), or ''. */
export function heardRst(): string {
  const st = useStore.getState();
  const id = V.txReceiver(Object.keys(st.receivers).map(Number), st.selectedRx, st.txRx);
  return id === null ? '' : (report.heardReport(id, vfo.rxHz(st.receivers[id]?.params))?.rst ?? '');
}

/** The station a session's QSOs and messages go out as: the logbook's own call and locator where it has them (a
 * contest call, a portable locator), else the session's. */
export function myStation(session: { call: string; locator: string }, st: LogState = useLog.getState()): { call: string; locator: string } {
  const b = activeBook(st);
  // (the session's callsign is the station's: a logbook of another refuses its QSOs; its locator, the logbook's if it has one)
  return { call: session.call || b?.station_call || '', locator: movedTo() || b?.my_grid || session.locator };
}

/** The session's callsign, when the logbook is another's: why its QSOs can't be logged into it (null: they can). */
export function callMismatch(st: LogState = useLog.getState()): string | null {
  const b = activeBook(st);
  const mine = st.call.trim().toUpperCase();
  const its = (b?.station_call ?? '').trim().toUpperCase();
  return b && mine && its && mine !== its
    ? `This session is ${mine}, and ${b.name} is ${its}'s logbook: its QSOs can't be logged into it. Choose (or make) a logbook for ${mine}, or change the session's callsign.`
    : null;
}

/** Told when the logbook's station changes (another logbook chosen, or its call or locator changed). */
export function onBookStation(f: () => void): () => void {
  const key = (s: LogState) => {
    const b = activeBook(s);
    return `${b?.station_call ?? ''}|${b?.my_grid ?? ''}`;
  };
  let last = key(useLog.getState());
  return useLog.subscribe((s) => {
    const k = key(s);
    if (k !== last) {
      last = k;
      f();
    }
  });
}

/** What the entry is logged with besides it. */
export function context(now = Date.now()): LF.Context {
  const st = useLog.getState();
  const b = activeBook(st);
  const t = tuned();
  const me = loadStation();
  return {
    now,
    radioHz: t.hz,
    radioMode: t.mode,
    myCall: me.call,
    myGrid: me.locator,
    bookCall: b?.station_call ?? '',
    bookGrid: b?.my_grid ?? '',
    exch: settingsOf(b).exch ?? '',
    myRefs: myRefsOf(b),
    serial: b ? LF.nextSerial(st.lookup.idx, b.id) : 1,
    heardRst: heardRst(),
  };
}

let logging = false;

/** The entry logged (a new QSO into the active logbook, or the edited one saved): true if it was. */
export async function logEntry(): Promise<boolean> {
  if (logging) return false;
  const st = useLog.getState();
  const d = st.draft;
  const b = activeBook(st);
  if (!b && !d.editing) {
    useLog.setState({ status: { text: st.denied ?? 'no logbook', bad: true } });
    return false;
  }
  const r = LF.qsoFields(d, context());
  if ('error' in r) {
    useLog.setState({ status: { text: r.error, bad: true } });
    return false;
  }
  logging = true;
  try {
    // (QRZ.com's name, QTH, grid... where the entry has none: a new QSO's; filled in later if it's slow)
    let got = true;
    if (!d.editing) ({ fields: r.fields, got } = await withQrzGot(Act.stamp(r.fields, Act.current(), myRefsOf(b))));
    const out = d.editing
      ? await api<{ qso: QsoRow; warning?: string; batch?: number | null }>(`/api/log/qsos/${d.editing.id}`, json('PUT', { book: d.editing.book, fields: r.fields, if_updated: st.editingRev }))
      : await api<{ qso: QsoRow; warning?: string; batch?: number | null }>('/api/log/qsos', json('POST', { book: b!.id, fields: r.fields, uploads_off: U.sessionOff(), session: kv.session?.id ?? '' }));
    addToIndex(out.qso);
    if (!d.editing) logged(out.qso);
    if (!got) void qrzLater(out.qso);
    const what = `${d.editing ? 'Saved' : 'Logged'} ${out.qso.fields.CALL} ${out.qso.fields.BAND ?? ''} ${LF.modeOf(out.qso.fields)}`.trim();
    useLog.setState({ status: out.warning ? { text: `${what}: ${out.warning}`, bad: true } : { text: what, bad: false } });
    if (out.batch) useLog.setState((s) => ({ done: { text: `${what}.`, batch: out.batch!, bad: false, n: (s.done?.n ?? 0) + 1 } }));
    wipeAfter(d);
    return true;
  } catch (e) {
    useLog.setState({ status: { text: (e as Error).message, bad: true } });
    return false;
  } finally {
    logging = false;
  }
}

function wipeAfter(d: LF.Draft) {
  const status = useLog.getState().status;
  wipe();
  useLog.setState({ status, draft: resetDraft() });
}

/** Told each new QSO logged from this page (the entry, a decoder's, the CW or RTTY window's): the QSO as kept, its
 * logbook. (ui/qsonotify.ts posts it as a notification.) */
/** Told of every QSO this page logs (a recording running keeps whose it is). */
const loggedSubs = new Set<(q: QsoRow) => void>();
export function onQso(f: (q: QsoRow) => void): () => void {
  loggedSubs.add(f);
  return () => void loggedSubs.delete(f);
}
let loggedHook: ((q: QsoRow, book: Book | null) => void) | null = null;
export function onLogged(f: ((q: QsoRow, book: Book | null) => void) | null): void {
  loggedHook = f;
}
function logged(q: QsoRow): void {
  for (const f of loggedSubs) f(q);
  loggedHook?.(q, useLog.getState().books.find((b) => b.id === q.book) ?? null);
}

/** A QSO kept: into the index at once (the dupes and serials know it before the server's word comes back). */
function addToIndex(q: QsoRow) {
  const st = useLog.getState();
  const idx = st.lookup.idx;
  const i = idx.id.indexOf(q.id);
  const at = LF.fromAdif(q.fields.QSO_DATE ?? '', q.fields.TIME_ON ?? '');
  const n: LF.Index = { ...idx, id: [...idx.id], book: [...idx.book], call: [...idx.call], at: [...idx.at], band: [...idx.band], mode: [...idx.mode], grid: [...idx.grid], conf: [...(idx.conf ?? idx.id.map(() => 0))], state: [...(idx.state ?? idx.id.map(() => ''))], cqz: [...(idx.cqz ?? idx.id.map(() => 0))], exch: [...(idx.exch ?? idx.id.map(() => ''))] };
  const confirmed = /^[YV]$/i.test(q.fields.QSL_RCVD ?? '') || /^[YV]$/i.test(q.fields.LOTW_QSL_RCVD ?? '') ? 1 : 0;
  const row = [q.id, q.book, q.fields.CALL ?? '', at, q.fields.BAND ?? '', LF.modeOf(q.fields), q.fields.GRIDSQUARE ?? '', confirmed] as const;
  const put = (j: number) => {
    n.id[j] = row[0];
    n.book[j] = row[1];
    n.call[j] = row[2];
    n.at[j] = row[3];
    n.band[j] = row[4];
    n.mode[j] = row[5];
    n.grid[j] = row[6];
    n.conf![j] = row[7];
    n.state![j] = (q.fields.STATE ?? '').trim().toUpperCase();
    n.cqz![j] = Number(q.fields.CQZ) || 0;
    n.exch![j] = q.fields.SRX_STRING ?? q.fields.SRX ?? '';
  };
  put(i >= 0 ? i : n.id.length);
  useLog.setState({ lookup: LF.lookupOf(n) });
  freshenStx();
}

/** The lookup's record for a call (QRZ.com's or another source's: the server's, kept a week), or null: not set, not
 * found, or not within `ms`. */
async function qrzFound(call: string, ms: number): Promise<Q.Found | null> {
  if (!LF.lookupable(call)) return null;
  return Promise.race([Q.record(call), new Promise<null>((ok) => setTimeout(() => ok(null), ms))]);
}

const qrzRecord = async (call: string, ms: number) => (await qrzFound(call, ms))?.record ?? null;

/** A QSO's fields with QRZ.com's added where they're empty (waiting for it a few seconds at most). */
export async function withQrz(f: LF.Fields, ms = 3000): Promise<LF.Fields> {
  return (await withQrzGot(f, ms)).fields;
}

/** As withQrz, and whether QRZ.com's record came in time. */
async function withQrzGot(f: LF.Fields, ms = 3000): Promise<{ fields: LF.Fields; got: boolean }> {
  const r = await qrzRecord(f.CALL ?? '', ms);
  return r ? { fields: LF.qrzInto(f, r), got: true } : { fields: f, got: false };
}

/** A QSO logged without QRZ.com's record (it didn't come in the few seconds logging waits: a call QRZ.com's server
 * hadn't been asked about lately can take longer): filled in when it comes (a minute at most), unless the QSO was
 * changed meanwhile (the server refuses the update then, and it's left as it is). Nothing without an account. */
export async function qrzLater(row: QsoRow, put = (id: number, body: object) => api<{ qso: QsoRow }>(`/api/log/qsos/${id}`, json('PUT', body))): Promise<boolean> {
  const call = row.fields.CALL ?? '';
  if (!LF.lookupable(call) || !Q.ready(Q.useQrz.getState().account)) return false;
  const r = await qrzRecord(call, 60_000);
  if (!r) return false;
  const fields = LF.qrzInto(row.fields, r);
  if (Object.keys(fields).every((k) => fields[k] === row.fields[k])) return false;
  try {
    const out = await put(row.id, { book: row.book, fields, if_updated: row.updated_ms, auto: true });
    addToIndex(out.qso);
    return true;
  } catch {
    return false;
  }
}

/** The entry's call looked up now (the lookup window follows it, if open): QRZ.com's name, QTH, grid... into its
 * empty fields, if the call is still the one. */
export async function fillDraft(call: string): Promise<void> {
  const c = call.trim().toUpperCase();
  if (!LF.lookupable(c) || useLog.getState().draft.editing) return;
  Q.clicked(c);
  const r = await qrzRecord(c, 10_000);
  const d = useLog.getState().draft;
  if (!r || d.editing || (d.f.CALL ?? '').trim().toUpperCase() !== c) return;
  useLog.setState({ draft: { ...d, f: LF.qrzInto(d.f, r) } });
}

/** QRZ.com's name, QTH, grid... into the entry's empty fields on asking (a QSO being edited too: one logged with no
 * account then, or before QRZ.com answered), to be saved as any change: what it did, said. */
export async function qrzIntoDraft(): Promise<string> {
  const d0 = useLog.getState().draft;
  const c = (d0.f.CALL ?? '').trim().toUpperCase();
  if (!LF.lookupable(c)) return 'No call to look up';
  if (!Q.ready(Q.useQrz.getState().account)) return 'No lookup account (Radios → Callsign lookup)';
  const got0 = await qrzFound(c, 10_000);
  const r = got0?.record;
  const d = useLog.getState().draft;
  if ((d.f.CALL ?? '').trim().toUpperCase() !== c) return '';
  if (!r) return `The lookup has nothing for ${c} (or didn't answer)`;
  const who = Q.SOURCES[got0?.source ?? 'qrz'].name;
  const f = LF.qrzInto(d.f, r);
  const got = Object.keys(f).filter((k) => f[k] !== d.f[k]);
  if (!got.length) return `${who}: nothing new for ${c} (its fields already filled)`;
  useLog.setState({ draft: { ...d, f } });
  const QRZ_NAMES: Record<string, string> = { COUNTRY: 'country', DXCC: 'DXCC', CQZ: 'CQ zone', ITUZ: 'ITU zone', STATE: 'state' };
  const name = (k: string) => QRZ_NAMES[k] ?? LF.ENTRY.find((e) => e.adif === k)?.label ?? k;
  return `${who}: ${got.map(name).join(', ')}${d.editing ? ' (Save keeps them)' : ''}`;
}

/** A QSO's references as the entry would give it: this station's (the activation's, else the logbook's own), and the
 *  park, summit and area the call is activating as spots say, where it doesn't give them. */
export function withRefs(fields: LF.Fields, b: Book | null, spots: readonly Spot[], now: number): LF.Fields {
  const f = { ...fields };
  const mine = myRefsOf(b);
  LF.stampMyRefs(f, mine);
  if (f.POTA_REF) f.POTA_REF = LF.normalizePotaRefs(f.POTA_REF);
  for (const { key } of THEIR_REFS) {
    if (f[key]) continue;
    const ref = spotRefOf(spots, PROG_OF[key]!, f.CALL ?? '', now);
    if (ref) f[key] = ref;
  }
  return Act.stamp(f, Act.current(), mine);
}

/** A QSO from elsewhere (the decoders' sequencing) logged into the active logbook as it is: true if it was. */
export async function logQso(fields: LF.Fields): Promise<boolean> {
  const q = await withQrzGot(withRefs(fields, activeBook(), useStore.getState().spots, Date.now()));
  fields = q.fields;
  const b = activeBook();
  if (!b) {
    notify(`Not logged (${useLog.getState().denied ?? 'no logbook'}): ${fields.CALL ?? ''}`);
    return false;
  }
  try {
    const out = await api<{ qso: QsoRow; warning?: string }>('/api/log/qsos', json('POST', { book: b.id, fields, uploads_off: U.sessionOff(), session: kv.session?.id ?? '' }));
    addToIndex(out.qso);
    logged(out.qso);
    if (!q.got) void qrzLater(out.qso);
    // (the QSO itself is the "QSO logged" notification's: a warning said here)
    if (out.warning) notify(`Logged ${fields.CALL} in ${b.name}: ${out.warning}`);
    return true;
  } catch (e) {
    notify(`Not logged ${fields.CALL ?? ''}: ${(e as Error).message}`);
    return false;
  }
}

/** The CW, RTTY or PSK window's QSO into the entry to finish (the report received, their exchange) and log: the call, the
 * report and serial sent, the mode, the receiver's frequency. The log window opened. */
export function fromKeyer(p: { call: string; mode: string; rstSent: string; serial: number | null }): void {
  const st = useLog.getState();
  const d = st.draft.editing ? resetDraft() : st.draft;
  const f: LF.Fields = withCall(d.f, p.call, false);
  if (p.rstSent) f.RST_SENT = p.rstSent;
  if (p.serial !== null && !settingsOf(activeBook(st)).exch) f.STX_STRING = String(p.serial).padStart(3, '0');
  useLog.setState({ draft: { ...d, f, mode: p.mode, freqHz: 0 }, status: null });
  openHook?.();
}

/** The CW, RTTY or PSK window's QSO logged straight into the active logbook (its Log, with "log here" on): the call, the
 * reports, the exchange received; the frequency, mode, time, report and serial sent as the entry would have them.
 * True if it was. */
export async function logFromKeyer(p: { call: string; mode: string; rstSent: string; rstRcvd: string; srx: string; serial: number | null; extra?: LF.Fields }): Promise<boolean> {
  const st = useLog.getState();
  const b = activeBook(st);
  const c = context();
  const exch = settingsOf(b).exch ?? '';
  const f: LF.Fields = { ...p.extra, CALL: p.call, RST_SENT: p.rstSent, RST_RCVD: p.rstRcvd, SRX_STRING: p.srx };
  if (exch) f.STX_STRING = LF.exchangeSent(exch, c.serial);
  else if (p.serial !== null) f.STX_STRING = String(p.serial).padStart(3, '0');
  const r = LF.qsoFields({ ...LF.EMPTY_DRAFT, f, mode: p.mode }, c);
  if ('error' in r) {
    notify(`Not logged: ${r.error}`);
    return false;
  }
  if (b) {
    const worked = LF.workedOf(st.lookup, r.fields.CALL ?? '');
    const a = Act.current();
    const dupe = a.on ? Act.dupe(worked, b.id, a, r.fields.BAND ?? '', p.mode, Date.now(), potaRefOf(useStore.getState().spots, r.fields.CALL ?? '', Date.now())) : LF.dupeOf(worked, b.id, r.fields.BAND ?? '', p.mode, dupesIn(b));
    if (dupe) notify(`${r.fields.CALL} is a dupe (${dupe.band} ${dupe.mode}): logged all the same`);
  }
  const ok = await logQso(r.fields);
  // (the entry had the same call: done with it)
  const d = useLog.getState().draft;
  if (ok && !d.editing && (d.f.CALL ?? '').trim().toUpperCase() === (r.fields.CALL ?? '')) wipe();
  return ok;
}

/** The log window (engine/windows.ts). */
export const WIN = 'log';

/** A call clicked elsewhere (a spot): into the entry while the log window is open (a new QSO, not one being edited). */
export function clicked(call: string): void {
  const st = useLog.getState();
  if (!windows.isOpen(WIN) || st.draft.editing || !call.trim()) return;
  setField('CALL', call.trim().toUpperCase());
}

/** Set by the log window's module: opens (or brings forward) the window. */
export let openHook: (() => void) | null = null;
export function setOpenHook(f: () => void): void {
  openHook = f;
}

// ---------------------------------------------------------------------------------------------------------------
// The list, the logbooks, import and export

export async function qsos(book: number, search: string, limit = 200, before?: { at: number; id: number }): Promise<QsoRow[]> {
  return (await qsosWhere(book, search, [], limit, before)).qsos;
}

/** A page of the QSOs that match a filter (engine/logfilter.ts) and have `search` in them, latest first; `total`
 * how many do (with the first page). */
export async function qsosWhere(book: number, search: string, filter: readonly Cond[], limit = 200, before?: { at: number; id: number }): Promise<{ qsos: QsoRow[]; total: number | null }> {
  const q = new URLSearchParams({ book: String(book), q: search, limit: String(limit) });
  if (filter.length) q.set('f', JSON.stringify(filter));
  if (before) {
    q.set('before', String(before.at));
    q.set('before_id', String(before.id));
  }
  const r = await api<{ qsos: QsoRow[]; total?: number | null }>(`/api/log/qsos?${q}`);
  return { qsos: r.qsos, total: r.total ?? null };
}

/** A QSO deleted (kept a month among those deleted; said, with its Undo). */
export async function removeQso(id: number): Promise<void> {
  const st = useLog.getState();
  const call = st.draft.editing?.id === id ? (st.draft.f.CALL ?? '') : '';
  const r = await api<{ batch?: number | null }>(`/api/log/qsos/${id}`, { method: 'DELETE' });
  useLog.setState({ done: { text: `Deleted ${call || 'the QSO'}.`, batch: r.batch ?? null, bad: false, n: (st.done?.n ?? 0) + 1 } });
  if (st.draft.editing?.id === id) wipe();
  void refresh();
}

export type BookIn = Pick<Book, 'name' | 'station_call' | 'operator' | 'my_grid' | 'contest' | 'settings'>;

export async function createBook(b: BookIn): Promise<number> {
  const r = await api<{ id: number }>('/api/log/books', json('POST', b));
  await refresh();
  return r.id;
}

export async function updateBook(id: number, b: BookIn): Promise<void> {
  await api(`/api/log/books/${id}`, json('PUT', b));
  await refresh();
}

/** A logbook deleted with its QSOs: `confirm` is its name, typed. */
export async function deleteBook(id: number, confirm: string): Promise<number> {
  const r = await api<{ deleted: number }>(`/api/log/books/${id}?confirm=${encodeURIComponent(confirm)}`, { method: 'DELETE' });
  await refresh();
  return r.deleted;
}

export interface Imported {
  records: number;
  added: number;
  duplicates: number;
  invalid: [number, string][];
}

const importRaw = (book: number, file: Blob) => api<Imported>(`/api/log/import?book=${book}`, { method: 'POST', body: file });

export async function importFile(book: number, file: Blob): Promise<Imported> {
  const r = await importRaw(book, file);
  await refresh();
  return r;
}

export const exportUrl = (book: number, format: 'adi' | 'adx'): string => `/api/log/export?book=${book}&format=${format}`;

/** A contest logged in a logbook, with the days it has QSOs on (YYYYMMDD). */
export interface Contest {
  contest: string;
  days: string[];
}

export const cabrilloContests = (book: number) => api<{ contests: Contest[] }>(`/api/log/cabrillo/contests?book=${book}`);

/** A Cabrillo log's choices, kept in its logbook's settings (`cabrillo`): the header's fields by name. */
export type CabrilloSettings = Record<string, string>;

/** A contest's Cabrillo log to download: from a day to a day (YYYY-MM-DD, '' for all), with the header's fields. */
export function cabrilloUrl(book: number, contest: string, from: string, to: string, head: CabrilloSettings): string {
  const p = new URLSearchParams({ book: String(book), contest });
  if (from) p.set('from', from);
  if (to) p.set('to', to);
  for (const [k, v] of Object.entries(head)) if (v.trim()) p.set(k, v.trim());
  return `/api/log/cabrillo?${p.toString()}`;
}

/** The QSOs the FT sequencing kept in this session before there were logbooks: into the active logbook, once. */
let migrating = false;
async function migrateOld(): Promise<void> {
  const old = qsolog.loadOld();
  const b = activeBook();
  if (!old.length || !b || migrating) return;
  migrating = true;
  try {
    // (kept until they're in: another page of the session doing the same adds nothing twice, the import skips them)
    const r = await importRaw(b.id, new Blob([qsolog.adif(old)], { type: 'text/plain' }));
    qsolog.clearOld();
    notify(`The ${old.length} QSOs logged before are in the logbook ${b.name} now (${r.added} added)`);
    setTimeout(() => void refresh(), 0);
  } catch (e) {
    notify(`The QSOs logged before couldn't be moved to the logbook (they're kept to try again): ${(e as Error).message}`);
  } finally {
    migrating = false;
  }
}
