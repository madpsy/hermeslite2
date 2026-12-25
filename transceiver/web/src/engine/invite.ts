// One-time links: another device signed in by a link or its QR code, without the password. The code is after the
// address's "#", which browsers send to nobody (so it's in no log, and no preview of the link uses it up); the page it
// opens hands it over. (No store here: the start page, which shows it, comes before a session is loaded.)

/** Where a link may lead. */
export interface Pages {
  /** This network's address of the server; null: it serves no other device. */
  home: string | null;
  /** The internet link, while it's up. */
  internet: string | null;
  /** The page asking came by the internet link. */
  via: boolean;
  /** Or by a proxy, whose address is this page's. */
  proxied: boolean;
}
export interface Made {
  id: string;
  code: string;
  left_s: number;
  pages: Pages;
}
export interface Who {
  ip: string;
  agent: string;
  country: string;
  tunnel: boolean;
}
export type State = { state: 'waiting'; left_s: number; pages: Pages } | { state: 'used'; who: Who } | { state: 'gone' };

export class NeedsPassword extends Error {}

async function call<T>(path: string, method: string, body?: object): Promise<T> {
  const r = await fetch(`/api/invite${path}`, { method, cache: 'no-store', headers: { 'content-type': 'application/json' }, body: body && JSON.stringify(body) });
  if (r.ok) return (r.status === 204 ? undefined : await r.json()) as T;
  const e = (await r.json().catch(() => null)) as { error?: string; needs?: string } | null;
  const why = e?.error ?? `the server said ${r.status}`;
  throw e?.needs === 'password' ? new NeedsPassword(why) : new Error(why);
}

export const make = (o: { replaces?: string; password?: string } = {}) => call<Made>('', 'POST', o);
export const state = (id: string) => call<State>(`/${id}`, 'GET');
/** Given up; or used, the device it signed in signed out. */
export const end = (id: string) => call<void>(`/${id}`, 'DELETE');

export type Place = 'home' | 'internet';

/** The addresses to choose from, the one to start with first. */
export function places(p: Pages, origin: string): { place: Place; url: string }[] {
  const home = p.proxied ? origin : p.home;
  const l: { place: Place; url: string }[] = [];
  if (home) l.push({ place: 'home', url: home });
  if (p.internet) l.push({ place: 'internet', url: p.internet });
  return p.via ? l.reverse() : l;
}

/** The link to copy: the device it's opened on asks before signing in, since whatever carries it (a mail's or a chat's
 *  scanner) may open it first. */
export const linkOf = (url: string, code: string) => `${url.replace(/\/+$/, '')}/#in=${code}`;
/** The QR code's: scanned by who's at the screen, it signs in at once. */
export const qrOf = (url: string, code: string) => `${url.replace(/\/+$/, '')}/#qr=${code}`;

export interface Arrived {
  code: string;
  /** Whether to ask first. */
  ask: boolean;
}

/** The code in an address's "#..." (null: none). */
export function codeIn(hash: string): Arrived | null {
  const m = /^#(in|qr)=([A-Za-z0-9]{8,64})$/.exec(hash);
  return m ? { code: m[2]!, ask: m[1] === 'in' } : null;
}

/** The code this page was opened with, taken out of the address (and so out of the history) at once. */
export function take(loc: Pick<Location, 'hash' | 'pathname' | 'search'>, hist: Pick<History, 'replaceState'>): Arrived | null {
  const a = codeIn(loc.hash);
  if (a) hist.replaceState(null, '', loc.pathname + loc.search);
  return a;
}

/** The code handed over: signed in, or why not. */
export async function use(code: string): Promise<'in' | 'gone' | 'refused'> {
  const r = await fetch('/api/login', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ code }) });
  return r.ok ? 'in' : r.status === 410 ? 'gone' : 'refused';
}

/** How long it still works, in words. */
export function left(s: number): string {
  if (s >= 90) return `${Math.round(s / 60)} min left`;
  return s >= 60 ? '1 min left' : `${Math.max(0, Math.ceil(s))} s left`;
}
