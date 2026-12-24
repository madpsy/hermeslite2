// An activation through the page: begun from its reference, on each QSO logged however it's logged, counted, its dupes,
// its files, stopped; and the station's own spot, which only ever goes to a stand-in here.

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {} });
});
import { renderToStaticMarkup } from 'react-dom/server';
import { useStore } from '../store';
import * as Act from '../engine/activation';
import * as LB from '../engine/logbook';
import { EMPTY_INDEX, lookupOf, type Fields } from '../engine/logfields';
import * as N from '../engine/notify';
import { saveStation } from '../engine/station';
import { Mode } from '../wire/gen/control_pb';
import { ActChip, ActDialog, ActStrip, SpotMe } from './Activation';
import * as actctl from './actctl';

const NOON = Date.UTC(2026, 11, 24, 12, 0);
const BOOK = { id: 7, name: 'Main', station_call: 'M0ABC', settings: {}, count: 0 } as unknown as LB.Book;
let rows: { id: number; book: number; fields: Fields }[] = [];
let calls: { url: string; method: string; body: unknown; init?: RequestInit }[] = [];
let potaSays: () => Promise<Response> | Response = () => new Response('[]');
let logDown = false;
let stopRun = () => {};

const seed = (o: object) => {
  useStore.setState(o as never);
  Object.assign(useStore.getInitialState(), o);
};
const page = (el: React.ReactElement) => {
  // (rendered on its own, React reads the stores' first state)
  Object.assign(actctl.useAct.getInitialState(), actctl.useAct.getState());
  return renderToStaticMarkup(el).replace(/<!-- -->/g, '').replace(/&#x27;/g, '’');
};
const settle = async () => {
  for (let i = 0; i < 20; i++) await Promise.resolve();
};
const toasts = () => N.useNotify.getState().toasts.map((t) => t.note);
const posts = () => calls.filter((c) => c.url === actctl.SPOT_ME);

beforeEach(() => {
  vi.useFakeTimers({ now: NOON, toFake: ['Date', 'setInterval', 'clearInterval'] });
  rows = [];
  calls = [];
  logDown = false;
  potaSays = () => new Response('[]');
  // (the server's logbook, and POTA, stood in for: anything else asked is a mistake)
  vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
    const method = init?.method ?? 'GET';
    const body = typeof init?.body === 'string' ? JSON.parse(init.body) : undefined;
    calls.push({ url, method, body, init });
    if (url === actctl.SPOT_ME) return potaSays();
    if (logDown) return new Response('{"error":"the disk is full"}', { status: 500 });
    if (url.startsWith('/api/log/qsos') && method === 'POST') {
      const q = { id: rows.length + 1, book: body.book, fields: body.fields, created_ms: 0, updated_ms: 0 };
      rows.push(q);
      return new Response(JSON.stringify({ qso: q }));
    }
    if (url.startsWith('/api/log/qsos')) {
      const q = new URL(url, 'http://x').searchParams;
      return new Response(JSON.stringify({ qsos: rows.filter((r) => String(r.book) === q.get('book') && JSON.stringify(r.fields).includes(q.get('q')!)) }));
    }
    throw new Error(`asked: ${url}`);
  });
  Act.save(Act.NONE);
  saveStation({ call: 'M0ABC', locator: 'IO91' });
  LB.useLog.setState({ books: [BOOK], lookup: lookupOf(EMPTY_INDEX), version: 1, draft: { ...LB.useLog.getState().draft, f: {} }, call: 'M0ABC' });
  N.useNotify.setState({ toasts: [] });
  seed({ access: 'full', spots: [], receivers: { 1: { receiverId: 1, params: { freqMhz: 14_285_000_000n, mode: Mode.USB, lowHz: 100, highHz: 2700 } } }, selectedRx: 1, txRx: null, decoders: {}, radios: [], bound: null, xvtr: '' });
  stopRun = actctl.run();
});
afterEach(() => {
  stopRun();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const work = async (call: string, o: Fields = {}) => {
  await LB.logQso({ CALL: call, BAND: '20m', MODE: 'SSB', QSO_DATE: '20261224', TIME_ON: '1201', ...o });
  await actctl.refresh();
};

describe('an activation', () => {
  it('begun, counted, stopped, gone on with', async () => {
    expect(page(<ActChip />)).toBe('');
    expect(page(<ActStrip book={BOOK} onChange={() => {}} onDone={() => {}} />)).toBe('');
    expect(actctl.start('Acadia')).toMatch(/isn’t a reference/);
    expect(actctl.start('gb-0001')).toBeNull();
    await settle();
    expect(page(<ActChip />)).toContain('POTA 0/10');
    for (const c of ['K1ABC', 'K1ABC', 'W2XYZ']) await work(c);
    expect(rows[0]!.fields).toMatchObject({ MY_POTA_REF: 'GB-0001', MY_SIG: 'POTA', MY_SIG_INFO: 'GB-0001' });
    expect(page(<ActChip />)).toContain('POTA 2/10');
    const strip = page(<ActStrip book={BOOK} onChange={() => {}} onDone={() => {}} />);
    expect(strip).toContain('2 of 10 QSOs today');
    expect(strip).not.toContain('valid');
    expect(strip).toContain('href="/api/log/activation?book=7&amp;prog=pota&amp;ref=GB-0001&amp;day=20261224"');

    actctl.stop();
    expect(page(<ActChip />)).toBe('');
    expect(toasts()[0]).toMatchObject({ title: 'Activation of GB-0001 stopped', actions: [{ label: 'Go on with it' }] });
    await work('N3AAA');
    expect(rows[3]!.fields.MY_POTA_REF).toBeUndefined();
    // (its file is still to be had)
    expect(page(<ActDialog book={BOOK} onClose={() => {}} />)).toMatch(/Last time: GB-0001 on 2026-12-24.*ADIF GB-0001 \(3 QSOs\)/);
    await N.runAction(toasts()[0]!.actions[0]!, toasts()[0]!, { full: true, now: Date.now(), ask: () => true });
    await settle();
    expect(page(<ActChip />)).toContain('POTA 2/10');
  });

  it('valid at ten, and what’s left of the others shown first', async () => {
    actctl.start('GB-0001 G/LD-001');
    for (let i = 0; i < 10; i++) await work(`K${i}ABC`, i ? {} : { POTA_REF: 'US-0001' });
    const strip = page(<ActStrip book={BOOK} onChange={() => {}} onDone={() => {}} />);
    expect(strip).toContain('10 of 10 QSOs today ✓ valid · 1 park to park');
    expect(strip).toContain('10 of 4 stations today ✓ valid');
    expect(strip).toContain('ADIF GB-0001');
    expect(strip).toContain('ADIF G/LD-001');
  });

  it('left on past the UTC midnight: said, and the count begun again', async () => {
    actctl.start('GB-0001');
    await work('K1ABC');
    vi.setSystemTime(Date.UTC(2026, 11, 25, 0, 1));
    expect(page(<ActChip />)).toContain('Still on: POTA 0/10');
    expect(page(<ActStrip book={BOOK} onChange={() => {}} onDone={() => {}} />)).toMatch(/On since 2026-12-24 \(UTC\).*Still here/);
    actctl.goOn();
    await settle();
    expect(page(<ActChip />)).not.toContain('Still on');
  });

  it('the logbook out of reach: said, the last count kept', async () => {
    actctl.start('GB-0001');
    await work('K1ABC');
    logDown = true;
    await actctl.refresh();
    expect(page(<ActStrip book={BOOK} onChange={() => {}} onDone={() => {}} />)).toMatch(/1 of 10.*couldn’t be read: the disk is full/);
  });

  it('without a logbook it isn’t begun', () => {
    LB.useLog.setState({ books: [] });
    expect(actctl.start('GB-0001')).toMatch(/No logbook/);
    expect(Act.current().on).toBe(false);
  });

  it('who was worked before counts as new, who was on this activation as a dupe', async () => {
    const lookup = (at: number) => lookupOf({ ...EMPTY_INDEX, version: 2, id: [1], book: [7], call: ['K1ABC'], at: [at], band: ['20m'], mode: ['SSB'], grid: [''] } as never);
    LB.useLog.setState({ lookup: lookup(NOON - 86_400_000 * 30) });
    expect(LB.markNow('K1ABC', '20m', 'SSB')).toBe('b4');
    actctl.start('GB-0001');
    expect(LB.markNow('K1ABC', '20m', 'SSB')).toBeNull();
    LB.useLog.setState({ lookup: lookup(NOON + 1000) });
    vi.setSystemTime(NOON + 5000);
    expect(LB.markNow('K1ABC', '20m', 'SSB')).toBe('dupe');
    expect(LB.markNow('K1ABC', '40m', 'SSB')).toBe('book');
    actctl.stop();
    expect(LB.markNow('K1ABC', '20m', 'SSB')).toBe('b4');
  });

  it('typed into the entry and logged: the same, over the logbook’s own reference; edited: left as it was', async () => {
    LB.useLog.setState({ books: [{ ...BOOK, settings: { my_refs: { MY_POTA_REF: 'GB-0009', MY_IOTA: 'EU-005' } } } as LB.Book] });
    actctl.start('GB-0001');
    LB.wipe();
    LB.setField('CALL', 'K1ABC');
    expect(await LB.logEntry()).toBe(true);
    expect(rows[0]!.fields).toMatchObject({ CALL: 'K1ABC', MY_POTA_REF: 'GB-0001', MY_SIG_INFO: 'GB-0001', MY_IOTA: 'EU-005' });
  });
});

describe('the other station’s reference, from the spot it was worked from', () => {
  const spot = (o: object) => ({ source: 'cluster', call: 'K1ABC', hz: 14_285_000, mode: 'SSB', comment: '', spotter: '', timeMs: NOON, expiresMs: NOON + 1e6, argb: 0, ...o });
  it.each([
    ['SOTA’s', { source: 'sota', ref: 'W1/HA-001' }, { SOTA_REF: 'W1/HA-001' }],
    ['WWFF’s', { source: 'wwff', ref: 'KFF-0001' }, { WWFF_REF: 'KFF-0001' }],
    ['POTA’s, on a summit too', { source: 'pota', ref: 'US-0001', also: { sota: 'W1/HA-001' } }, { POTA_REF: 'US-0001', SOTA_REF: 'W1/HA-001' }],
    ['the cluster’s, naming one', { also: { sota: 'W1/HA-001' } }, { SOTA_REF: 'W1/HA-001' }],
    ['one gone', { source: 'sota', ref: 'W1/HA-001', expiresMs: NOON - 1 }, {}],
  ])('%s', async (_, o, want) => {
    seed({ spots: [spot(o)] });
    const refs = (f: Fields) => Object.fromEntries(Object.entries(f).filter(([k]) => /^(POTA|SOTA|WWFF)_REF$/.test(k)));
    await work('K1ABC');
    expect(refs(rows[0]!.fields)).toEqual(want);
    // (and shown in the entry as the call is, gone with it)
    LB.wipe();
    LB.setField('CALL', 'K1ABC');
    expect(refs(LB.useLog.getState().draft.f)).toEqual(want);
    LB.setField('CALL', 'K1AB');
    expect(refs(LB.useLog.getState().draft.f)).toEqual({});
  });
  it('the programme’s own feed before a comment, the operator’s before both', () => {
    seed({ spots: [spot({ also: { sota: 'W1/HA-009' }, timeMs: NOON + 5 }), spot({ source: 'sota', ref: 'W1/HA-001' })] });
    LB.wipe();
    LB.setField('CALL', 'K1ABC');
    expect(LB.useLog.getState().draft.f.SOTA_REF).toBe('W1/HA-001');
    LB.setField('SOTA_REF', 'W1/HA-002');
    LB.setField('CALL', 'K1AB');
    expect(LB.useLog.getState().draft.f.SOTA_REF).toBe('W1/HA-002');
  });
});

describe('spotting myself on POTA', () => {
  const spot = () => (actctl.mySpot('hi') as { spot: Act.SelfSpot }).spot;
  it('nothing is sent by starting, showing or opening it; what’s shown is what’s sent, once', async () => {
    actctl.start('GB-0001 GB-0002');
    page(<ActStrip book={BOOK} onChange={() => {}} onDone={() => {}} />);
    expect(page(<SpotMe a={Act.current()} onClose={() => {}} />)).toContain('M0ABC at GB-0001 on 14285 kHz SSB: 2-fer: GB-0001 GB-0002');
    await settle();
    expect(posts()).toEqual([]);

    let answer!: (r: Response) => void;
    potaSays = () => new Promise((r) => (answer = r));
    const first = actctl.sendSpot(spot());
    expect(await actctl.sendSpot(spot())).toBe('Being sent already');
    answer(new Response('[]'));
    expect(await first).toBeNull();
    expect(posts()).toHaveLength(1);
    expect(posts()[0]).toMatchObject({ method: 'POST', body: { activator: 'M0ABC', spotter: 'M0ABC', frequency: '14285', reference: 'GB-0001', mode: 'SSB', comments: 'hi' }, init: { headers: { 'content-type': 'application/json' } } });
    expect(toasts().at(-1)!.title).toBe('Spotted on POTA: M0ABC at GB-0001, 14285 kHz SSB');
  });
  it('refused, out of reach, or no answer: said, and not tried again by itself', async () => {
    actctl.start('GB-0001');
    for (const [say, why] of [
      [() => new Response('POTA didn’t take it (400)', { status: 502 }), /didn’t take it \(400\)/],
      [() => new Response('', { status: 403 }), /server didn’t take it \(403\)/],
      [() => Promise.reject(new Error('Failed to fetch')), /may have been posted/],
    ] as [() => Promise<Response> | Response, RegExp][]) {
      potaSays = say;
      calls = [];
      expect(await actctl.sendSpot(spot())).toMatch(why);
      expect(posts()).toHaveLength(1);
    }
  });
  it('the frequency on the air: the transmitter’s in split, a transverter’s', () => {
    actctl.start('GB-0001');
    useStore.setState({ receivers: { ...useStore.getState().receivers, 2: { receiverId: 2, params: { freqMhz: 28_300_000_000n, mode: Mode.USB } } }, txRx: 2 } as never);
    expect(spot().frequency).toBe('28300');
    useStore.setState({ radios: [{ radioId: 1, transverters: [{ name: '2m', rfHz: 144e6, ifHz: 28e6, widthHz: 2e6 }] }], bound: 1, xvtr: '2m' } as never);
    expect(spot().frequency).toBe('144300');
  });
  it('not offered for a summit or an area, nor signed out, nor without a callsign', () => {
    actctl.start('G/LD-001 GFF-0001');
    expect(page(<ActStrip book={BOOK} onChange={() => {}} onDone={() => {}} />)).not.toContain('Spot me');
    actctl.start('GB-0001');
    expect(page(<ActStrip book={BOOK} onChange={() => {}} onDone={() => {}} />)).toContain('Spot me');
    saveStation({ call: '', locator: '' });
    const none = page(<SpotMe a={Act.current()} onClose={() => {}} />);
    expect(none).toMatch(/callsign isn’t set.*Set it…/);
    expect(none).not.toContain('Send this spot');
    seed({ access: 'listen' });
    expect(actctl.mySpot('')).toEqual({ error: 'Sign in to spot yourself' });
    seed({ access: 'full', receivers: {}, selectedRx: null });
    expect(actctl.mySpot('')).toEqual({ error: expect.stringMatching(/No radio in use/) });
    expect(page(<SpotMe a={Act.current()} onClose={() => {}} />)).not.toContain('Send this spot');
  });
});
