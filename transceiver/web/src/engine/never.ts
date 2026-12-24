// The never-answer list: callsigns and prefixes the operator has said the run is never to call or answer, for as long
// as they're on it. The run, the answering of callers to a CQ, the queue and the hunt all pass them over; a
// double-click by the operator still works, and that QSO is seen through to its end. Nothing goes on it or comes off it
// by itself (the run's own ignore list, candidates.ts, is another thing: stations that hear me and never answer).

import { create } from 'zustand';
import { baseCallsign } from './ftseq';

export interface Never {
  /** A base callsign ("K1ABC": it with any /P or prefix too), or a prefix with a star ("UA9*"). */
  p: string;
  /** When it went on, ms. */
  at: number;
}

const KEY = 'hl2trx.ftNever';

/** What's typed as an entry: a callsign (its base call), or a prefix: with a star, or anything that isn't a whole
 *  callsign ("UA9", "VP8/"). '' when it's neither. */
export function entryOf(typed: string): string {
  const s = typed.trim().toUpperCase().replace(/[<>]/g, '');
  const body = s.replace(/\*+$/, '');
  if (!/^[A-Z0-9][A-Z0-9/]{0,14}$/.test(body)) return '';
  const base = baseCallsign(body);
  // (a whole callsign: a prefix with a number in it, then letters to the end)
  if (s === body && /^[A-Z0-9]{0,3}\d[A-Z0-9]{0,3}[A-Z]$/.test(base) && /[A-Z]/.test(base.slice(0, -1))) return base;
  return `${body}*`;
}

/** Entries typed together (spaces, commas or lines between), and those that aren't any. */
export function entriesOf(typed: string): { ok: string[]; bad: string[] } {
  const ok: string[] = [];
  const bad: string[] = [];
  for (const t of typed.split(/[\s,;]+/).filter(Boolean)) {
    const e = entryOf(t);
    if (!e) bad.push(t);
    else if (!ok.includes(e)) ok.push(e);
  }
  return { ok, bad };
}

/** The entry of `list` a call matches, or null: its base call, or a prefix the call as sent starts with. */
export function matchIn(list: readonly Never[], call: string): Never | null {
  const c = call.trim().toUpperCase().replace(/[<>]/g, '');
  if (!c) return null;
  const base = baseCallsign(c);
  return list.find((n) => (n.p.endsWith('*') ? c.startsWith(n.p.slice(0, -1)) : n.p === base)) ?? null;
}

export function load(): Never[] {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? '[]') as unknown;
    if (!Array.isArray(v)) return [];
    const out: Never[] = [];
    for (const x of v as Partial<Never>[]) {
      const p = typeof x?.p === 'string' ? entryOf(x.p) : '';
      if (p && !out.some((o) => o.p === p)) out.push({ p, at: typeof x.at === 'number' && Number.isFinite(x.at) ? x.at : 0 });
    }
    return out;
  } catch {
    return [];
  }
}

export function save(list: readonly Never[]): void {
  try {
    localStorage.setItem(KEY, JSON.stringify(list));
  } catch {
    // (refused: kept for this page)
  }
}

export const useNever = create<{ list: Never[] }>(() => ({ list: typeof localStorage === 'undefined' ? [] : load() }));

function put(list: Never[]): void {
  useNever.setState({ list });
  save(list);
}

/** On the list from now (what's typed: calls and prefixes). The ones that couldn't be read. */
export function add(typed: string, now = Date.now()): string[] {
  const { ok, bad } = entriesOf(typed);
  const list = useNever.getState().list;
  const fresh = ok.filter((p) => !list.some((n) => n.p === p));
  if (fresh.length) put([...list, ...fresh.map((p) => ({ p, at: now }))]);
  return bad;
}

export function remove(ps: readonly string[]): void {
  put(useNever.getState().list.filter((n) => !ps.includes(n.p)));
}

/** Whether the run is never to answer or call it. */
export const isNever = (call: string): boolean => matchIn(useNever.getState().list, call) !== null;
