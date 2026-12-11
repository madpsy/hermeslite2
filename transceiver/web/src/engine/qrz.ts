// QRZ.com lookups, from the server (server/src/qrz.rs: it holds the account, asks QRZ, keeps records and pictures a
// week). The page never asks QRZ itself. Here: the account as the server describes it (the user name, whether a
// password is kept: never the password), the lookup window's state, and a record laid out for showing.

import { create } from 'zustand';
import * as MH from './maidenhead';

export interface Found {
  record: Record<string, string>;
  /** What QRZ said besides (a free account: part of the record). */
  note?: string;
  /** The picture's type, if the server keeps one. */
  image?: string;
  /** When QRZ was asked (ms). */
  at_ms: number;
}

export interface Entry {
  call: string;
  state: 'loading' | 'found' | 'none' | 'error';
  found?: Found;
  error?: string;
}

export interface Account {
  user: string;
  passwordSet: boolean;
}

interface QrzState {
  /** The account (null: not known, or this page may not use lookups). */
  account: Account | null;
  /** The lookup window's element to draw into: undefined closed, null loading. */
  win: HTMLElement | null | undefined;
  /** The "set your QRZ.com account" note is showing. */
  need: boolean;
  current: Entry | null;
  /** Calls looked up this visit, newest first. */
  history: string[];
}

export const useQrz = create<QrzState>(() => ({ account: null, win: undefined, need: false, current: null, history: [] }));

/** Lookups can be made: an account with a password. */
export const ready = (a: Account | null): boolean => !!a?.user && a.passwordSet;

export async function loadAccount(): Promise<void> {
  try {
    const r = await fetch('/api/qrz', { cache: 'no-store' });
    const j = r.ok ? ((await r.json()) as { user: string; password_set: boolean }) : null;
    useQrz.setState({ account: j ? { user: j.user, passwordSet: j.password_set } : null });
  } catch {
    useQrz.setState({ account: null });
  }
}

/** The account saved: an empty password keeps the kept one (same user); an empty user removes the account. */
export async function saveAccount(user: string, password: string): Promise<string | null> {
  try {
    const r = await fetch('/api/qrz', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ user, password }) });
    if (!r.ok) return `the server said ${r.status}`;
    const j = (await r.json()) as { user: string; password_set: boolean };
    useQrz.setState({ account: { user: j.user, passwordSet: j.password_set } });
    return null;
  } catch {
    return 'the server can’t be reached';
  }
}

export interface TestResult {
  ok: boolean;
  sub_exp?: string;
  count?: string;
  error?: string;
}

/** A login tried (typed values, or the kept ones where empty). */
export async function testAccount(user: string, password: string): Promise<TestResult> {
  try {
    const r = await fetch('/api/qrz/test', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ user, password }) });
    if (!r.ok) return { ok: false, error: `the server said ${r.status}` };
    return (await r.json()) as TestResult;
  } catch {
    return { ok: false, error: 'the server can’t be reached' };
  }
}

/** What a subscription expiry says, for showing. */
export function subscription(subExp: string | undefined): string {
  if (!subExp) return '';
  return /non-?subscriber/i.test(subExp) ? 'no XML subscription: lookups give part of a record' : `XML subscription until ${subExp}`;
}

let asked = 0;

/** A call looked up into the window (a later lookup's answer wins over an earlier one's). */
export async function lookup(raw: string, fresh = false): Promise<void> {
  const call = raw.trim().toUpperCase();
  if (!call) return;
  const n = ++asked;
  const st = useQrz.getState();
  useQrz.setState({ current: { call, state: 'loading' }, history: [call, ...st.history.filter((c) => c !== call)].slice(0, 30) });
  let e: Entry;
  try {
    const r = await fetch(`/api/qrz/lookup?call=${encodeURIComponent(call)}${fresh ? '&fresh=1' : ''}`, { cache: 'no-store' });
    const j = (await r.json().catch(() => ({}))) as { found?: boolean; result?: Found; error?: string };
    e = !r.ok
      ? { call, state: 'error', error: j.error ?? `the server said ${r.status}` }
      : j.found && j.result
        ? { call, state: 'found', found: j.result }
        : { call, state: 'none' };
  } catch {
    e = { call, state: 'error', error: 'the server can’t be reached' };
  }
  if (n === asked) useQrz.setState({ current: e });
}

/** The window is open. */
export const windowOpen = (): boolean => useQrz.getState().win !== undefined;

/** A call clicked anywhere (a decoder, the spots): looked up too while the window is open. */
/** A call's record, for filling in (the logbook's entry): from the server's (kept a week), the window left as it is;
 * null if there's none or it couldn't be had. */
export async function record(call: string): Promise<Found | null> {
  if (!ready(useQrz.getState().account) || !call.trim()) return null;
  try {
    const r = await fetch(`/api/qrz/lookup?call=${encodeURIComponent(call.trim().toUpperCase())}`, { cache: 'no-store' });
    const j = (await r.json().catch(() => ({}))) as { found?: boolean; result?: Found };
    return r.ok && j.found && j.result ? j.result : null;
  } catch {
    return null;
  }
}

export function clicked(call: string): void {
  if (windowOpen() && call.trim()) void lookup(call);
}

export const imageUrl = (call: string, atMs: number): string => `/api/qrz/image?call=${encodeURIComponent(call)}&t=${atMs}`;

export interface Row {
  label: string;
  value: string;
  /** A link for it. */
  href?: string;
}

const yes = (v: string | undefined) => (v === '1' || v?.toUpperCase() === 'Y' ? 'yes' : v === '0' || v?.toUpperCase() === 'N' ? 'no' : '');

/** A record laid out: the name, the address lines, and the rest as labelled rows (only what QRZ gave). `myLoc`: the
 * station's locator, for the distance and bearing; `now`: for the local time and age. */
export function layout(r: Record<string, string>, myLoc: string, now = Date.now()): { name: string; address: string[]; rows: Row[] } {
  const g = (k: string) => (r[k] ?? '').trim();
  const name = g('name_fmt') || [g('fname'), g('name')].filter(Boolean).join(' ');
  const nick = g('nickname');
  const address = [g('attn'), g('addr1'), g('addr2'), [g('state'), g('zip')].filter(Boolean).join(' '), g('country')].filter(Boolean);
  const rows: Row[] = [];
  const add = (label: string, value: string, href?: string) => {
    if (value) rows.push(href ? { label, value, href } : { label, value });
  };
  if (nick) add('Nickname', nick);
  // Where: the locator (or the position), and from here
  const grid = g('grid');
  const there = whereIs(r);
  const here = MH.toLatLon(myLoc);
  add('Locator', grid);
  if (there && here) {
    const p = MH.between(here, there);
    add('From here', `${Math.round(p.km).toLocaleString('en-GB')} km at ${Math.round(p.deg)}°`);
  }
  add('Country', [g('land') || g('country'), g('dxcc') && `DXCC ${g('dxcc')}`].filter(Boolean).join(' · '));
  add('Zones', [g('cqzone') && `CQ ${g('cqzone')}`, g('ituzone') && `ITU ${g('ituzone')}`].filter(Boolean).join(' · '));
  add('County', g('county'));
  add('IOTA', g('iota'));
  // Local time: from the standard offset QRZ has (the operator's own entry, whole hours; whether summer time is on
  // now isn't known, so it's said rather than guessed)
  const off = g('GMTOffset');
  if (off !== '' && Number.isFinite(Number(off))) {
    const h = Number(off);
    const t = new Date(now + h * 3600_000).toISOString().slice(11, 16);
    const dst = yes(g('DST')) === 'yes' ? ', an hour on in summer' : '';
    add('Local time', `${t} (UTC${h >= 0 ? '+' : ''}${h}${g('TimeZone') ? `, ${g('TimeZone')}` : ''}${dst})`);
  }
  add('Licence', [g('class') && `class ${g('class')}`, g('efdate') && `from ${g('efdate')}`, g('expdate') && `to ${g('expdate')}`].filter(Boolean).join(', '));
  add('QSL', [g('qslmgr') && `via ${g('qslmgr')}`, yes(g('lotw')) === 'yes' && 'LoTW', yes(g('eqsl')) === 'yes' && 'eQSL', yes(g('mqsl')) === 'yes' && 'by post'].filter(Boolean).join(' · '));
  add('Email', g('email'), g('email') ? `mailto:${g('email')}` : undefined);
  const url = g('url');
  add('Web', url, /^https?:\/\//i.test(url) ? url : undefined);
  const born = Number(g('born'));
  if (born > 1900) add('Born', `${born} (${new Date(now).getUTCFullYear() - born})`);
  add('Also', g('aliases'));
  add('Trustee', g('trustee'));
  add('Updated', g('moddate'));
  return { name, address, rows };
}

/** How old a lookup is, for showing: "just now", "3 h ago", "2 days ago". */
export function age(atMs: number, now = Date.now()): string {
  const s = Math.max(0, (now - atMs) / 1000);
  if (s < 90) return 'just now';
  if (s < 5400) return `${Math.round(s / 60)} min ago`;
  if (s < 129_600) return `${Math.round(s / 3600)} h ago`;
  return `${Math.round(s / 86_400)} days ago`;
}

/** Where a record says the station is: its position, else its locator's middle; null for neither. */
export function whereIs(r: Record<string, string>): MH.LatLon | null {
  const lat = Number(r.lat);
  const lon = Number(r.lon);
  if ((r.lat ?? '') !== '' && (r.lon ?? '') !== '' && Number.isFinite(lat) && Number.isFinite(lon) && (lat !== 0 || lon !== 0)) return { lat, lon };
  return r.grid ? MH.toLatLon(r.grid) : null;
}

/** The great circle from `a` to `b` as points (`n` + 1), longitudes kept continuous (no jump at ±180, so a map draws
 * one line). */
export function greatCircle(a: MH.LatLon, b: MH.LatLon, n = 64): [number, number][] {
  const rad = Math.PI / 180;
  const v = (p: MH.LatLon) => [Math.cos(p.lat * rad) * Math.cos(p.lon * rad), Math.cos(p.lat * rad) * Math.sin(p.lon * rad), Math.sin(p.lat * rad)];
  const [x1, y1, z1] = v(a);
  const [x2, y2, z2] = v(b);
  const d = Math.acos(Math.max(-1, Math.min(1, x1! * x2! + y1! * y2! + z1! * z2!)));
  const out: [number, number][] = [];
  let last = a.lon;
  for (let i = 0; i <= n; i++) {
    const t = i / n;
    const [s1, s2] = d < 1e-9 ? [1 - t, t] : [Math.sin((1 - t) * d) / Math.sin(d), Math.sin(t * d) / Math.sin(d)];
    const x = s1 * x1! + s2 * x2!;
    const y = s1 * y1! + s2 * y2!;
    const z = s1 * z1! + s2 * z2!;
    const lat = Math.atan2(z, Math.hypot(x, y)) / rad;
    let lon = Math.atan2(y, x) / rad;
    while (lon - last > 180) lon -= 360;
    while (lon - last < -180) lon += 360;
    last = lon;
    out.push([lat, lon]);
  }
  return out;
}
