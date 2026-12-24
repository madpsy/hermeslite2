// The other loggers in the uploads window, and the lookup sources and country file in Radios, as they're drawn from
// what the server says; and the page's side of each: what's asked, and what's said of the answer.

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {} });
  g.document = { baseURI: 'https://hl2trx.local:8443/' };
});

import { renderToStaticMarkup } from 'react-dom/server';
import type { Book } from '../engine/logbook';
import * as P from '../engine/prefs';
import * as Q from '../engine/qrz';
import * as U from '../engine/uploads';
import { versionDate } from './CountryFile';
import { Lookups } from './Qrz';
import { Logger, LoggerForm, Loggers } from './Uploads';

const text = (el: React.ReactElement) =>
  renderToStaticMarkup(el)
    .replace(/<[^>]+>/g, ' ')
    .replace(/&#x27;/g, "'")
    .replace(/\s+/g, ' ')
    .trim();

const book = { id: 1, name: 'Home', station_call: 'G4ABC' } as Book;
const none = (): U.ServiceView => ({ config: { enabled: false, delay_s: 10, account: null }, counts: { sent: 0, pending: 0, failed: 0, changed: 0, unsent: 0 }, failed: [] }) as unknown as U.ServiceView;
const view = (over: Partial<Record<U.Svc, Partial<U.ServiceView>>> = {}, accounts: Partial<U.Account>[] = []): U.View => ({
  services: Object.fromEntries(U.ALL.map(({ key }) => [key, { ...none(), ...over[key] }])) as U.View['services'],
  accounts: accounts.map((a) => ({ id: 1, callsign: '', label: '', config: {}, secrets: {}, held: '', last_ok_ms: 0, last_error: '', books: [1], ...a }) as U.Account),
  here: '192.168.1.20',
});
const refresh = async () => {};
const byKey = (k: string) => U.LOGGERS.find((l) => l.key === k)!;

describe('adding a logger', () => {
  it('none set up: a list to pick from, every one in it, and no more', () => {
    const t = renderToStaticMarkup(<Loggers book={book} view={view()} refresh={refresh} />);
    for (const l of U.LOGGERS) expect(t).toContain(`<option value="${l.key}">`);
    expect(t).not.toContain('<form');
  });
  it('one set up is out of the list, and shown', () => {
    const v = view({ n3fjp: { config: { enabled: true, delay_s: 10, account: 1 } } as U.ServiceView }, [{ service: 'n3fjp', config: { host: '192.168.1.20', port: '1100' } }]);
    const t = renderToStaticMarkup(<Loggers book={book} view={v} refresh={refresh} />);
    expect(t).not.toContain('<option value="n3fjp">');
    expect(t).toContain('To 192.168.1.20 port 1100');
  });
  it("starts with what works: the computer the page is on, each program's own port; the callsign for HRDLog", () => {
    expect(U.starting(byKey('n3fjp'), '192.168.1.20', 'G4ABC')).toEqual({ host: '192.168.1.20', port: '1100' });
    expect(U.starting(byKey('dxkeeper'), '', 'G4ABC')).toEqual({ host: '127.0.0.1', port: '52000' });
    expect(U.starting(byKey('adif'), '', '')).toEqual({ host: '127.0.0.1', port: '2333', proto: 'udp' });
    expect(U.starting(byKey('hrdlog'), '', 'G4ABC')).toEqual({ callsign: 'G4ABC', code: '' });
    const t = renderToStaticMarkup(<LoggerForm book={book} l={byKey('n3fjp')} view={view()} v={null} acc={null} onDone={refresh as never} onCancel={() => {}} />);
    expect(t).toContain('value="192.168.1.20"');
    expect(t).toContain('value="1100"');
    expect(t).toContain('Add N3FJP');
  });
  it('a secret is typed as one, and says it is kept, never what it is', () => {
    const acc = { id: 1, service: 'cloudlog', callsign: '', config: { url: 'https://x.org', station_id: '3' }, secrets: { api_key: true }, books: [1] } as unknown as U.Account;
    const t = renderToStaticMarkup(<LoggerForm book={book} l={byKey('cloudlog')} view={view()} v={none()} acc={acc} onDone={refresh as never} onCancel={() => {}} />);
    expect(t).toMatch(/type="password"[^>]*placeholder="kept[^>]*value=""/);
    expect(t).toContain('value="3"');
  });
  it('HRDLog says its code goes unencrypted', () => {
    expect(text(<LoggerForm book={book} l={byKey('hrdlog')} view={view()} v={null} acc={null} onDone={refresh as never} onCancel={() => {}} />)).toMatch(/unencrypted/);
  });
  it('one another logbook uses can be taken as it is, unless it is for another callsign', () => {
    const v = view({}, [
      { id: 7, service: 'n3fjp', config: { host: '10.0.0.5', port: '1100' }, books: [2] },
      { id: 8, service: 'hrdlog', callsign: 'M0XYZ', books: [2] },
    ]);
    const form = (k: string) => text(<LoggerForm book={book} l={byKey(k)} view={v} v={null} acc={null} onDone={refresh as never} onCancel={() => {}} />);
    expect(form('n3fjp')).toContain('10.0.0.5 port 1100');
    expect(form('hrdlog')).not.toContain('M0XYZ');
  });
});

describe('a logger set up', () => {
  const shown = (key: U.LoggerSvc, over: Partial<U.ServiceView>, acc: Partial<U.Account> = {}) => {
    const v = view({ [key]: { ...over, config: { enabled: true, delay_s: 10, account: 1, ...over.config } as never } }, [{ service: key, config: { host: 'shack', port: '1100' }, ...acc }]);
    return text(<Logger book={book} l={byKey(key)} v={v.services[key]} view={v} refresh={refresh} />);
  };
  const counts = (c: object) => ({ ...none().counts, ...c });
  it('one that never answers has had QSOs sent, one that does has accepted them', () => {
    expect(shown('n1mm', { counts: counts({ sent: 5 }) })).toContain('5 sent');
    expect(shown('cloudlog', { counts: counts({ sent: 5 }) })).toContain('5 accepted');
  });
  it('failed ones to retry; those that may be there to look for first, apart', () => {
    const f = (id: number, unsure: boolean) => ({ id, qso: id, kind: 'send', call: `K${id}ABC`, start_ms: 1e12, band: '20m', error: 'cut off', unsure }) as U.Failed;
    const t = shown('n3fjp', { counts: counts({ failed: 3 }), failed: [f(1, true), f(2, false), f(3, false)] });
    expect(t).toContain('1 to check · 2 failed');
    expect(t).toContain('Send again');
    expect(t).toContain('Retry all failed');
    // (only what may be there: nothing to retry in one go)
    const u = shown('n3fjp', { counts: counts({ failed: 2 }), failed: [f(1, true), f(2, true)] });
    expect(u).not.toContain('Retry all failed');
    expect(u).not.toContain('2 failed');
  });
  it('stopped, and why, with the way on; off, nothing offered to send', () => {
    expect(shown('n3fjp', {}, { held: 'update N3FJP' })).toMatch(/Stopped: .*update N3FJP.* Start again/);
    expect(shown('n3fjp', { counts: counts({ unsent: 9 }) })).toContain('Send the 9 not sent');
    expect(shown('n3fjp', { counts: counts({ unsent: 9 }), config: { enabled: false } as never })).not.toContain('Send the 9 not sent');
  });
});

describe('the marks and the session’s switch', () => {
  it('each has a mark of its own', () => {
    const short = U.ALL.map((s) => U.SHORT[s.key]);
    expect(short.every(Boolean)).toBe(true);
    expect(new Set(short).size).toBe(U.ALL.length);
  });
  it("says sent, accepted, or may not have arrived", () => {
    const t = (s: string, state: U.Up['state']) => U.upTitle(s, { state, at: 0 } as unknown as U.Up);
    expect(t('n1mm', 'sent')).toMatch(/never says/);
    expect(t('wavelog', 'sent')).toMatch(/accepted/);
    expect(t('qrz', 'sent')).toMatch(/sent/);
    expect(t('n3fjp', 'unsure')).toMatch(/may not have arrived/);
  });
  it('the switch for one is kept', () => {
    P.put('logUploadsOff', ['n3fjp', 'cloudlog']);
    expect(P.get('logUploadsOff')).toEqual(['n3fjp', 'cloudlog']);
    P.put('logUploadsOff', []);
  });
});

describe('where calls are looked up', () => {
  const src = (key: Q.SourceKey, o: Partial<Q.Source> = {}): Q.Source => ({ key, on: true, user: '', passwordSet: false, able: key === 'callook', ...o });
  // (a store drawn on its own gives its first state)
  const first = Q.useQrz.getInitialState();
  const drawn = (sources: Q.Source[]) => {
    const was = first.account;
    first.account = { user: '', passwordSet: false, sources };
    const t = text(<Lookups />);
    first.account = was;
    return t;
  };
  beforeEach(() => vi.stubGlobal('fetch', vi.fn(async () => ({ ok: false }))));
  afterEach(() => vi.unstubAllGlobals());

  it('each in order, with what it wants; the accounts only of those asked', () => {
    const t = drawn([src('hamqth'), src('qrz', { on: false }), src('callook')]);
    expect(t.indexOf('HamQTH')).toBeLessThan(t.indexOf('QRZ.com'));
    expect(t).toMatch(/HamQTH needs an account/);
    expect(t).toMatch(/QRZ\.com not asked/);
    expect(t).toMatch(/callook\.info on/);
  });
  it('ready with any that can be asked; the page’s own many lookups only with an account', () => {
    const a = (...sources: Q.Source[]): Q.Account => ({ user: '', passwordSet: false, sources });
    expect(Q.ready(a(src('callook')))).toBe(true);
    expect(Q.signedIn(a(src('callook')))).toBe(false);
    expect(Q.signedIn(a(src('callook'), src('hamqth', { able: true, user: 'g4abc' })))).toBe(true);
    expect(Q.ready(a(src('callook', { on: false }), src('qrz')))).toBe(false);
    expect(Q.ready(a(src('qrz', { on: false, able: true })))).toBe(false);
  });
  it('the order saved as it is shown, and an account to its own source', async () => {
    const f = vi.fn(async (_u: string, _o?: RequestInit) => ({ ok: true, json: async () => ({ user: '', password_set: false, sources: [{ key: 'callook', on: false, user: '', password_set: false, able: true }, { key: 'new', on: true }] }) }));
    vi.stubGlobal('fetch', f);
    expect(await Q.saveOrder([src('callook', { on: false }), src('qrz')])).toBeNull();
    expect([f.mock.calls[0]![0], f.mock.calls[0]![1]!.body]).toEqual(['/api/qrz/order', '[{"key":"callook","on":false},{"key":"qrz","on":true}]']);
    // (one this page doesn't know: left out)
    expect(Q.useQrz.getState().account!.sources!.map((s) => s.key)).toEqual(['callook']);
    await Q.saveAccount('g4abc', 'pw', 'hamqth');
    expect(f.mock.calls[1]![0]).toBe('/api/qrz?source=hamqth');
  });
  it('none has it: which were asked', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => ({ ok: true, json: async () => ({ found: false, asked: ['HamQTH', 'callook.info'] }) })));
    await Q.lookup('K9ZZZ');
    expect(Q.useQrz.getState().current).toEqual({ call: 'K9ZZZ', state: 'none', asked: ['HamQTH', 'callook.info'] });
  });
});

describe('the country file', () => {
  it('its version as a day', () => {
    expect(versionDate('20261221')).toBe('21 December 2026');
    expect([versionDate(''), versionDate('x')]).toEqual(['unknown', 'x']);
  });
});
