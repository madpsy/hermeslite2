// Many QSOs at once: chosen in the log's list, then a field set on all of them, moved or copied to another logbook,
// deleted, exported; duplicates found and merged; what was changed and deleted, and its undoing. The server does each
// as one transaction (server/crates/station/src/logedit.rs), and first tries it (`dry`): what the page says will
// happen is what happened there. The words for all of it are here.

import { api, json, refresh, useLog, wipe, type QsoRow } from './logbook';
import type { Cond } from './logfilter';
import * as LF from './logfields';
import * as U from './uploads';

type Fields = LF.Fields;

// ---------------------------------------------------------------------------------------------------------------
// The QSOs chosen

/** Some by number, or every one that matches but a few. */
export type Chosen = { all: false; ids: ReadonlySet<number> } | { all: true; except: ReadonlySet<number> };
export const NONE: Chosen = { all: false, ids: new Set() };

export const isChosen = (c: Chosen, id: number): boolean => (c.all ? !c.except.has(id) : c.ids.has(id));

/** How many, of the `total` that match. */
export const howMany = (c: Chosen, total: number): number => (c.all ? Math.max(0, total - c.except.size) : c.ids.size);

export function choose(c: Chosen, ids: readonly number[], on: boolean): Chosen {
  const s = new Set(c.all ? c.except : c.ids);
  for (const id of ids) {
    if (on !== c.all) s.add(id);
    else s.delete(id);
  }
  return c.all ? { all: true, except: s } : { all: false, ids: s };
}

/** The rows from one to another (either way round), both in it. */
export function between(rows: readonly { id: number }[], a: number, b: number): number[] {
  const i = rows.findIndex((r) => r.id === a);
  const j = rows.findIndex((r) => r.id === b);
  if (i < 0 || j < 0) return [b];
  return rows.slice(Math.min(i, j), Math.max(i, j) + 1).map((r) => r.id);
}

/** The QSOs chosen as the server is told them. */
export type Select = { ids: number[] } | { book: number; q: string; filter: Cond[]; except: number[] };
export const selectOf = (c: Chosen, book: number, q: string, filter: Cond[]): Select => (c.all ? { book, q, filter, except: [...c.except] } : { ids: [...c.ids] });

/** Fewer: these left out of it too. */
export const leaveOut = (s: Select, ids: readonly number[]): Select =>
  'ids' in s ? { ids: s.ids.filter((x) => !ids.includes(x)) } : { ...s, except: [...new Set([...s.except, ...ids])] };

// ---------------------------------------------------------------------------------------------------------------
// A batch

export type Action =
  | { kind: 'set'; set: Fields; only_empty: boolean }
  | { kind: 'move'; to: number }
  | { kind: 'copy'; to: number }
  | { kind: 'delete' }
  | { kind: 'merge'; groups: number[][] };

export interface Why {
  id: number;
  qso: string;
  start_ms: number;
  why: string;
}

export interface Change {
  id: number;
  qso: string;
  start_ms: number;
  was: Record<string, string | null>;
  is: Record<string, string | null>;
}

export type EffectKind = 'replace' | 'again' | 'changed' | 'has' | 'delete';

export interface Outcome {
  asked: number;
  changed: number;
  same: number;
  skipped: number;
  skips: Why[];
  refused: number;
  problems: Why[];
  uploads: Record<string, Partial<Record<EffectKind, number>>>;
  sample: Change[];
  stamp: string;
  what: string;
  batch: number | null;
}

/** What it would do: tried on the server, nothing kept. */
export const tryIt = (of: Select, act: Action): Promise<Outcome> => api<Outcome>('/api/log/batch', json('POST', { of, act, dry: true }));

/** Done, as it was tried (refused if a QSO has changed since); said in the log window, with its Undo. */
export async function doIt(of: Select, act: Action, tried: Outcome): Promise<Outcome> {
  const out = await api<Outcome>('/api/log/batch', json('POST', { of, act, stamp: tried.stamp, dry: false }));
  leaveEdit(of);
  say(out.batch === null ? 'Nothing to change: they were as you wanted already' : `${cap(out.what)}.`, out.batch);
  void refresh();
  return out;
}

/** A QSL card sent or come, today: the fields that say so. */
export const cardFields = (which: 'sent' | 'received', now = Date.now()): Fields => {
  const day = new Date(now).toISOString().slice(0, 10).replace(/-/g, '');
  return which === 'sent' ? { QSL_SENT: 'Y', QSLSDATE: day } : { QSL_RCVD: 'Y', QSLRDATE: day };
};
export const CARD = { sent: 'Mark it sent', received: 'Mark it received' };

/** ... marked on a QSO (undone as any other change). */
export async function markCard(id: number, which: 'sent' | 'received'): Promise<void> {
  const of: Select = { ids: [id] };
  const act: Action = { kind: 'set', set: cardFields(which), only_empty: false };
  try {
    await doIt(of, act, await tryIt(of, act));
  } catch (e) {
    say(`Not marked: ${(e as Error).message}`, null, true);
  }
}

/** The QSO being edited, if a batch may have changed or taken it: not saved over that. */
function leaveEdit(of: Select): void {
  const id = useLog.getState().draft.editing?.id;
  if (id !== undefined && (!('ids' in of) || of.ids.includes(id))) wipe();
}

const cap = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);
export const nQsos = (n: number): string => `${n.toLocaleString('en')} QSO${n === 1 ? '' : 's'}`;

/** What it means for the services the QSOs are uploaded to, a line each ([] nothing). `now`: what's being done. */
export function uploadLines(u: Outcome['uploads']): { text: string; warn: boolean }[] {
  const out: { text: string; warn: boolean }[] = [];
  for (const s of U.SERVICES) {
    const e = u[s.key];
    if (!e) continue;
    if (e.replace) out.push({ text: `${s.name}: ${nQsos(e.replace)} sent again, in place of ${e.replace === 1 ? 'the one' : 'those'} there`, warn: true });
    if (e.again) out.push({ text: `${s.name}: ${nQsos(e.again)} sent again (it keeps the old ${e.again === 1 ? 'one' : 'ones'} too: nothing sent there can be taken back)`, warn: true });
    if (e.delete) out.push({ text: `${s.name}: ${nQsos(e.delete)} deleted there too`, warn: true });
    if (e.changed) out.push({ text: `${s.name}: ${nQsos(e.changed)} stay${e.changed === 1 ? 's' : ''} there as sent before (put right there by hand if it matters)`, warn: true });
  }
  return out;
}

/** The confirm button's words. */
export function verb(act: Action, n: number): string {
  switch (act.kind) {
    case 'set':
      return `Change ${nQsos(n)}`;
    case 'move':
      return `Move ${nQsos(n)}`;
    case 'copy':
      return `Copy ${nQsos(n)}`;
    case 'delete':
      return `Delete ${nQsos(n)}`;
    case 'merge':
      return `Merge ${act.groups.length} ${act.groups.length === 1 ? 'set' : 'sets'}`;
  }
}

/** What it will do to how many, in a line. */
export function summary(act: Action, o: Outcome): string {
  const bits: string[] = [];
  switch (act.kind) {
    case 'set':
      bits.push(o.changed ? `Changes ${o.changed === o.asked ? `all ${nQsos(o.changed)}` : `${o.changed.toLocaleString('en')} of ${nQsos(o.asked)}`}` : 'Changes nothing');
      if (o.same) bits.push(act.only_empty ? `${o.same.toLocaleString('en')} left as they are` : `${o.same.toLocaleString('en')} have this already`);
      break;
    case 'move':
    case 'copy':
      bits.push(`${act.kind === 'move' ? 'Moves' : 'Copies'} ${o.changed === o.asked ? `all ${nQsos(o.changed)}` : `${o.changed.toLocaleString('en')} of ${nQsos(o.asked)}`}`);
      if (o.same) bits.push(`${o.same.toLocaleString('en')} are in that logbook`);
      if (o.skipped) bits.push(`${o.skipped.toLocaleString('en')} left out: the same QSO is in that logbook already`);
      break;
    case 'delete':
      bits.push(`Deletes ${nQsos(o.changed)}`);
      break;
    case 'merge':
      bits.push(`${nQsos(o.asked)} become ${act.groups.length.toLocaleString('en')}`);
      break;
  }
  if (o.refused) bits.push(`${o.refused.toLocaleString('en')} can’t be changed so`);
  return bits.join('; ');
}

/** The chosen QSOs as a file to save. */
export async function exportChosen(of: Select, format: 'adi' | 'adx'): Promise<{ blob: Blob; name: string }> {
  const r = await fetch('/api/log/export', { ...json('POST', { of, format }), headers: { 'content-type': 'application/json' } });
  if (!r.ok) throw new Error(((await r.json().catch(() => ({}))) as { error?: string }).error ?? `the server said ${r.status}`);
  const name = /filename="?([^";]+)"?/.exec(r.headers.get('content-disposition') ?? '')?.[1] ?? `hl2trx-QSOs.${format}`;
  return { blob: await r.blob(), name };
}

// ---------------------------------------------------------------------------------------------------------------
// What was done, and its undoing

/** Said in the log window until the next thing: with Undo where it can be. */
export function say(text: string, batch: number | null = null, bad = false): void {
  useLog.setState((s) => ({ done: { text, batch, bad, n: (s.done?.n ?? 0) + 1 } }));
}
export const unsay = (): void => useLog.setState({ done: null });

export interface Undone {
  undone: number;
  refused: number;
  why: Why[];
}

/** An undo's or a restore's result, said. */
export function undoneText(r: Undone, did = 'Undone'): string {
  const left = r.refused ? `${nQsos(r.refused)} left as ${r.refused === 1 ? 'it is' : 'they are'}: ${reasons(r.why)}` : '';
  if (!r.undone) return left ? `Nothing ${did.toLowerCase()}. ${left}` : `Nothing left to be ${did.toLowerCase()}`;
  return `${did}: ${nQsos(r.undone)}${left ? `. ${left}` : ''}`;
}
/** Why some were left, each reason once, the first with its QSO. */
function reasons(why: readonly Why[]): string {
  const by = new Map<string, Why[]>();
  for (const w of why) by.set(w.why, [...(by.get(w.why) ?? []), w]);
  return [...by].slice(0, 3).map(([t, w]) => `${w[0]!.qso}${w.length > 1 ? ` and ${w.length - 1} more` : ''}: ${t}`).join('; ');
}

export async function undo(batch: number): Promise<Undone> {
  const r = await api<Undone>('/api/log/undo', json('POST', { batch }));
  say(undoneText(r), null, r.refused > 0);
  void refresh();
  return r;
}

export interface Batch {
  id: number;
  at_ms: number;
  book: number;
  kind: string;
  what: string;
  /** QSOs in it, and those it can still be undone for. */
  n: number;
  left: number;
}
export const history = (): Promise<Batch[]> => api<{ changes: Batch[] }>('/api/log/history').then((r) => r.changes);

export interface Trashed {
  id: number;
  book: number;
  book_name: string;
  book_there: boolean;
  fields: Fields;
  deleted_ms: number;
}
export const deleted = (q: string): Promise<{ qsos: Trashed[]; total: number; kept_ms: number }> => api(`/api/log/deleted?${new URLSearchParams({ q })}`);

export async function restore(ids: number[], into: number | null): Promise<Undone> {
  const r = await api<Undone>('/api/log/restore', json('POST', into === null ? { ids } : { ids, into }));
  say(undoneText(r, 'Restored'), null, r.refused > 0);
  void refresh();
  return r;
}

// ---------------------------------------------------------------------------------------------------------------
// Duplicates

export interface Duplicates {
  qsos: QsoRow[];
  /** The one to keep, as suggested. */
  keep: number;
  /** Every field the same: an import's copies. */
  exact: boolean;
}
export const duplicates = (book: number, minutes: number): Promise<{ groups: Duplicates[]; total: number }> => api(`/api/log/duplicates?${new URLSearchParams({ book: String(book), minutes: String(minutes) })}`);

/** The fields a set of duplicates differ in, or that say something of them: those shown side by side first. */
const FIRST = ['UTC', 'TIME_OFF', 'BAND', 'FREQ', 'MODE', 'SUBMODE', 'RST_SENT', 'RST_RCVD', 'GRIDSQUARE', 'NAME', 'QTH', 'COMMENT', 'NOTES'];
export function sideBySide(qsos: readonly QsoRow[]): { k: string; v: string[]; differ: boolean }[] {
  // (its time and mode in one line each, as the log's list has them)
  const said = (q: QsoRow, k: string) => {
    if (k === 'UTC') {
      const t = LF.fromAdif(q.fields.QSO_DATE ?? '', q.fields.TIME_ON ?? '');
      return t ? new Date(t).toISOString().slice(0, 19).replace('T', ' ') : '';
    }
    return (k === 'MODE' ? LF.modeOf(q.fields) : (q.fields[k] ?? '')).trim();
  };
  const keys = new Set(['UTC', ...qsos.flatMap((q) => Object.keys(q.fields))]);
  const at = (k: string) => (FIRST.includes(k) ? FIRST.indexOf(k) : FIRST.length);
  return [...keys]
    .filter((k) => !['CALL', 'QSO_DATE', 'TIME_ON', 'SUBMODE'].includes(k))
    .map((k) => {
      const v = qsos.map((q) => said(q, k));
      return { k, v, differ: new Set(v.map((x) => x.toUpperCase())).size > 1 };
    })
    .filter((r) => r.differ || ['UTC', 'BAND', 'MODE'].includes(r.k))
    .sort((a, b) => at(a.k) - at(b.k) || a.k.localeCompare(b.k));
}

/** The groups as merged: the one to keep first in each. */
export const mergeGroups = (g: readonly { qsos: readonly { id: number }[]; keep: number }[]): number[][] => g.map((d) => [d.keep, ...d.qsos.map((q) => q.id).filter((id) => id !== d.keep)]);

// ---------------------------------------------------------------------------------------------------------------
// The ADIF copies

export interface Copies {
  on: boolean;
  dir: string;
  keep: number;
  suggested: string | null;
  error: string | null;
  last: { book: number; name: string; file: string; at_ms: number; qsos: number }[];
}
export const copies = (): Promise<Copies> => api<Copies>('/api/log/copies');
export const saveCopies = (c: Pick<Copies, 'on' | 'dir' | 'keep'>): Promise<Copies> => api<Copies>('/api/log/copies', json('PUT', c));
export const copyNow = (): Promise<Copies> => api<Copies>('/api/log/copies/now', { method: 'POST' });

/** Confirmations that came for a call in the log and fitted none of its QSOs (their band, mode and time). */
export interface Unmatched {
  service: string;
  call: string;
  station: string;
  band: string;
  mode: string;
  time_s: number;
}
export const unmatched = (): Promise<Unmatched[]> => api<{ unmatched: Unmatched[] }>('/api/log/unmatched').then((r) => r.unmatched);
