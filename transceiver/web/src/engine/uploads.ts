// A logbook's uploads to QRZ.com's logbook, Club Log, eQSL and LoTW: the server sends them (server/src/upload), from
// work it keeps with the QSOs; this is the page's side: the settings (which the server never gives back the secrets
// of: only whether each is set), what's been sent, what failed, and the session's own switches (its QSOs not sent
// to a service it has switched off, whatever the logbook says).

import * as P from './prefs';

export type Svc = 'qrz' | 'clublog' | 'eqsl' | 'lotw';

export const SERVICES: { key: Svc; name: string; secrets: { key: string; label: string }[] }[] = [
  { key: 'qrz', name: 'QRZ.com logbook', secrets: [{ key: 'api_key', label: 'API key' }] },
  {
    key: 'clublog',
    name: 'Club Log',
    secrets: [
      { key: 'password', label: 'Password' },
      { key: 'app_key', label: 'API key' },
    ],
  },
  { key: 'eqsl', name: 'eQSL', secrets: [{ key: 'password', label: 'Password' }] },
  {
    key: 'lotw',
    name: 'LoTW',
    secrets: [
      { key: 'cert_password', label: 'Certificate password' },
      { key: 'web_password', label: 'Website password' },
    ],
  },
];

export const SHORT: Record<string, string> = { qrz: 'Q', clublog: 'C', eqsl: 'E', lotw: 'L' };
export const NAME: Record<string, string> = Object.fromEntries(SERVICES.map((s) => [s.key, s.name]));

export interface Counts {
  sent: number;
  pending: number;
  failed: number;
  unsent: number;
  changed: number;
}

export interface Failed {
  id: number;
  qso: number | null;
  kind: 'send' | 'delete';
  call: string;
  start_ms: number;
  band: string;
  error: string;
}

/** A logbook's settings for a service: on or off, the account it uses, how long QSOs wait. */
export interface BookConfig {
  enabled: boolean;
  delay_s: number;
  delete_remote?: boolean;
  account: number | null;
}

export interface ServiceView {
  config: BookConfig;
  counts: Counts;
  failed: Failed[];
}

/** An account at a service, for a callsign (the server keeps its secrets: only whether each is set). */
export interface Account {
  id: number;
  service: Svc;
  callsign: string;
  label: string;
  config: Record<string, string>;
  secrets: Record<string, boolean>;
  /** Why it's stopped ('': it isn't). */
  held: string;
  last_ok_ms: number;
  last_error: string;
  /** The logbooks using it. */
  books: number[];
}

/** An account's own settings a page may see (the rest are secrets). */
export const ACCOUNT_FIELDS: Record<Svc, { key: string; label: string; hint?: string }[]> = {
  qrz: [],
  clublog: [{ key: 'email', label: 'Email' }],
  eqsl: [
    { key: 'user', label: 'User' },
    { key: 'qth_nickname', label: 'QTH nickname', hint: 'only with several QTHs' },
  ],
  lotw: [
    { key: 'tqsl', label: 'TQSL' },
    { key: 'location', label: 'Station location' },
    { key: 'web_user', label: 'Website user', hint: 'for Test only' },
  ],
};

/** An account as a choice: its callsign, and its name if it has one. */
export function accountName(a: Account): string {
  return a.label ? `${a.callsign} · ${a.label}` : a.callsign;
}

/** Whether an account may serve a logbook: the same callsign, or the logbook one for any. */
export function fits(a: Account, bookCall: string): boolean {
  return !bookCall.trim() || a.callsign.toUpperCase() === bookCall.trim().toUpperCase();
}

export interface View {
  services: Record<Svc, ServiceView>;
  accounts: Account[];
  /** Where the server found TQSL (null: not found). */
  tqsl: string | null;
  /** TQSL's station locations (null: couldn't be read). */
  locations: string[] | null;
}

/** A service switched on that's stopped, or has given up on QSOs (every page is told, with the logbooks). */
export interface Problem {
  book: number;
  service: string;
  /** Why it was stopped ('': it isn't). */
  held: string;
  failed: number;
}

/** Why a service stopped, without what's said around it already (its name before, "stopped" after). */
export function heldText(service: string, held: string): string {
  const name = NAME[service] ?? service;
  let t = held.replace(/:\s*stopped( until it's put right)?\.?$/i, '').trim();
  if (t.startsWith(`${name}: `)) t = t.slice(name.length + 2);
  return t;
}

/** A problem said in a line. */
export function problemText(p: Problem): string {
  const name = NAME[p.service] ?? p.service;
  const failed = p.failed ? `${p.failed} QSO${p.failed === 1 ? '' : 's'} failed to upload to ${name}` : '';
  if (!p.held) return failed;
  return `${name} uploads stopped: ${heldText(p.service, p.held)}${failed ? `; ${failed}` : ''}`;
}

/** A QSO's upload to one service, as the list shows it. */
export interface Up {
  state: 'sent' | 'changed' | 'pending' | 'stopped' | 'failed';
  at?: number;
  error?: string;
}

async function call<T>(path: string, method = 'GET', body?: unknown): Promise<T> {
  const r = await fetch(path, {
    method,
    cache: 'no-store',
    headers: body === undefined ? undefined : { 'content-type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const j = (await r.json().catch(() => ({}))) as T & { error?: string };
  if (!r.ok) throw new Error(j.error ?? `the server said ${r.status}`);
  return j;
}

const q = (p: Record<string, string | number>) => new URLSearchParams(Object.entries(p).map(([k, v]) => [k, String(v)])).toString();

export const load = (book: number) => call<View>(`/api/log/uploads?${q({ book })}`);
export const save = (book: number, service: Svc, config: Partial<BookConfig>) => call<ServiceView>(`/api/log/uploads?${q({ book, service })}`, 'PUT', config);
export const createAccount = (body: Record<string, unknown>) => call<Account>('/api/log/accounts', 'POST', body);
export const updateAccount = (id: number, body: Record<string, unknown>) => call<Account>(`/api/log/accounts/${id}`, 'PUT', body);
export const deleteAccount = (id: number) => call<{ unlinked: number }>(`/api/log/accounts/${id}`, 'DELETE');
/** An account's settings as typed tried with the service (an account kept: `id`; else a new one, `body.service`). */
export const testAccount = (id: number | null, body: Record<string, unknown>) => call<{ ok: boolean; message: string }>(`/api/log/accounts/test${id === null ? '' : `?${q({ id })}`}`, 'POST', body);
export const retry = (book: number, service: Svc, job?: number) => call<{ retried: number }>(`/api/log/uploads/retry?${q(job === undefined ? { book, service } : { book, service, job })}`, 'POST');
export const queue = (book: number, service: Svc) => call<{ queued: number }>(`/api/log/uploads/queue?${q({ book, service })}`, 'POST');
export const drop = (book: number, service: Svc, job: number) => call<{ ok: boolean }>(`/api/log/uploads/drop?${q({ book, service, job })}`, 'POST');
export const mark = (qso: number, service: string) => call<{ ok: boolean }>(`/api/log/uploads/mark?${q({ qso, service })}`, 'POST');
export const seen = (qso: number, service: string) => call<{ ok: boolean }>(`/api/log/uploads/seen?${q({ qso, service })}`, 'POST');

/** The services this session doesn't send its QSOs to: with each QSO it logs. */
export function sessionOff(): string[] {
  return P.get('logUploadsOff');
}

/** A QSO's upload as a few words: for its mark's title. */
export function upTitle(service: string, u: Up): string {
  const when = u.at ? ` ${new Date(u.at).toISOString().slice(0, 16).replace('T', ' ')} UTC` : '';
  const name = NAME[service] ?? service;
  switch (u.state) {
    case 'sent':
      return `${name}: sent${when}`;
    case 'changed':
      return `${name}: sent${when}, and changed since (it can't be sent again: put it right there, then click this to clear the mark)`;
    case 'pending':
      return `${name}: waiting to go${u.error ? ` (last try: ${u.error})` : ''}`;
    case 'stopped':
      return `${name}: waiting, but uploads to it are stopped: ${heldText(service, u.error ?? '')} (Uploads… to put it right)`;
    case 'failed':
      return `${name}: failed: ${u.error ?? ''} (Uploads… to retry)`;
  }
}
