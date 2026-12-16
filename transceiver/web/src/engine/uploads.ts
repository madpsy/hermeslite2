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
    secrets: [{ key: 'web_password', label: 'Website password' }],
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
  /** LoTW's: where the station is (LOTW_STATION). */
  dxcc?: string;
  cq?: string;
  itu?: string;
  state?: string;
  cnty?: string;
  iota?: string;
}

/** A logbook's LoTW settings for where its station is, as LoTW's station location has them: what a QSO's own
 *  MY_ fields don't say (its callsign and grid are the logbook's). */
export const LOTW_STATION: { key: 'dxcc' | 'cq' | 'itu' | 'state' | 'cnty' | 'iota'; label: string; hint: string; title: string }[] = [
  { key: 'dxcc', label: 'DXCC entity', hint: 'its number', title: "The station's DXCC entity, by its number (223 England, 291 USA…): the certificate of that entity signs. Left empty: the callsign's only certificate." },
  { key: 'cq', label: 'CQ zone', hint: '', title: "The station's CQ zone" },
  { key: 'itu', label: 'ITU zone', hint: '', title: "The station's ITU zone" },
  { key: 'state', label: 'State', hint: 'or province…', title: 'US state, Canadian province, Australian state, Russian oblast, Chinese province, Japanese prefecture (01–47) or Finnish kunta, as LoTW has them' },
  { key: 'cnty', label: 'County', hint: 'US only', title: 'US county (Hawaii: its county; empty for Hawaii county)' },
  { key: 'iota', label: 'IOTA', hint: '', title: "The station's IOTA reference (EU-005)" },
];

/** A LoTW callsign certificate the server keeps for an account (its key never leaves the server). */
export interface LotwCert {
  id: number;
  callsign: string;
  dxcc: string;
  name: string;
  valid_from_ms: number;
  valid_to_ms: number;
  /** The QSO dates it signs (YYYY-MM-DD). */
  qso_first: string;
  qso_end: string;
  last_upload_ms: number;
  added_ms: number;
}

/** Whether a certificate may sign now ('expiring': it may, for less than 30 days: renew it). */
export function certState(c: LotwCert, now: number): 'valid' | 'expiring' | 'expired' | 'not yet' {
  if (now <= c.valid_from_ms) return 'not yet';
  if (now >= c.valid_to_ms) return 'expired';
  return c.valid_to_ms - now < 30 * 86_400_000 ? 'expiring' : 'valid';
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
  /** LoTW's: its callsign certificates. */
  certs?: LotwCert[];
}

/** An account's own settings a page may see (the rest are secrets). */
export const ACCOUNT_FIELDS: Record<Svc, { key: string; label: string; hint?: string }[]> = {
  qrz: [],
  clublog: [{ key: 'email', label: 'Email' }],
  eqsl: [
    { key: 'user', label: 'User' },
    { key: 'qth_nickname', label: 'QTH nickname', hint: 'only with several QTHs' },
  ],
  lotw: [{ key: 'web_user', label: 'Website user', hint: 'for confirmations' }],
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
/** A callsign certificate (.p12 as TQSL saves it) given to a LoTW account, with its password if it has one. */
export async function addCert(account: number, file: File, password: string): Promise<{ cert: LotwCert; replaced: boolean; account: Account }> {
  const bytes = new Uint8Array(await file.arrayBuffer());
  let bin = '';
  for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return call(`/api/log/accounts/${account}/lotw-certs`, 'POST', { file_name: file.name, data: btoa(bin), password });
}
export const deleteCert = (account: number, cert: number) => call<{ account: Account }>(`/api/log/accounts/${account}/lotw-certs/${cert}`, 'DELETE');
export const seen = (qso: number, service: string) => call<{ ok: boolean }>(`/api/log/uploads/seen?${q({ qso, service })}`, 'POST');

/** A service's confirmation downloads, for an account (LoTW: a website login several accounts may share). */
export interface Download {
  service: Svc;
  /** LoTW's website login ('' for the others). */
  login: string;
  accounts: number[];
  calls: string[];
  /** The logbooks it's matched against (LoTW: every logbook). */
  books: number[];
  /** Where LoTW's next starts (UTC, 'YYYY-MM-DD HH:MM:SS'; '' from the newest confirmation logged). */
  since: string;
  last_run_ms: number;
  last_ok_ms: number;
  /** How the last went ("Found: 3 QSOs, Updated: 2 QSOs, ..."). */
  result: string;
  error: string;
  /** Why it's stopped (the login refused): '' it isn't. */
  held: string;
  running: boolean;
  /** When the next scheduled one is due (0: none: stopped, or only when asked). */
  next_ms: number;
}

export const downloads = () => call<{ logins: Download[] }>('/api/log/confirm');
/** A download now for an account, from a date (YYYY-MM-DD) if given: its result comes in `downloads`. */
export const downloadNow = (service: Svc, account: number, since?: string) =>
  call<{ started: boolean }>(`/api/log/confirm/${service}?${q(since ? { account, since } : { account })}`, 'POST');

/** What each service's download is, said once in its section. */
export const DOWNLOAD_NOTE: Record<Svc, string> = {
  lotw: 'QSOs confirmed on LoTW are downloaded every hour with the website login, and marked in every logbook (LoTW says which callsign each was made as).',
  eqsl: "eQSLs received are downloaded from the account's inbox every 6 hours and marked in the logbooks that use this account.",
  clublog: 'Club Log matches (QSOs both stations uploaded) are downloaded every day and marked in the logbooks that use this account.',
  qrz: "QRZ.com's confirmations come with its whole logbook, so they're downloaded only when asked, and marked in the logbooks that use this account.",
};

/** What a service's download needs that an account hasn't, said for the page. */
export const DOWNLOAD_NEEDS: Record<Svc, string> = {
  lotw: 'give this account its LoTW website user and password to download confirmations',
  eqsl: 'give this account its eQSL user and password to download eQSLs received',
  clublog: "give this account its Club Log email, password and API key to download matches",
  qrz: "give this account its logbook's API key to download QRZ.com's confirmations",
};

/** A QSO's confirmations (ADIF's received fields: Y, or V for verified), each a letter in the list. */
export const CONFIRMS: { rcvd: string; date: string; name: string; short: string }[] = [
  { rcvd: 'LOTW_QSL_RCVD', date: 'LOTW_QSLRDATE', name: 'LoTW', short: 'L' },
  { rcvd: 'EQSL_QSL_RCVD', date: 'EQSL_QSLRDATE', name: 'eQSL', short: 'E' },
  { rcvd: 'QSL_RCVD', date: 'QSLRDATE', name: 'QSL card', short: '✉' },
  { rcvd: 'QRZCOM_QSO_DOWNLOAD_STATUS', date: 'QRZCOM_QSO_DOWNLOAD_DATE', name: 'QRZ.com', short: 'Q' },
  { rcvd: 'APP_HL2TRX_CLUBLOG_MATCH', date: 'APP_HL2TRX_CLUBLOG_MATCHDATE', name: 'Club Log (matched)', short: 'C' },
];

/** Whether a received field says confirmed. */
export const confirmed = (v: string | undefined) => /^[YV]$/i.test((v ?? '').trim());

/** ADIF's YYYYMMDD as YYYY-MM-DD ('' stays ''). */
export const adifDate = (d: string | undefined) => (d && /^\d{8}$/.test(d) ? `${d.slice(0, 4)}-${d.slice(4, 6)}-${d.slice(6)}` : (d ?? ''));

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
