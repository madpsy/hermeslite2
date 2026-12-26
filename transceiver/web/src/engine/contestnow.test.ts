import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import text from '../../public/cty/cty.dat?raw';
import * as CN from './contestnow';
import * as LB from './logbook';
import * as LF from './logfields';
import * as cty from './cty';
import { saveStation } from './station';

const table = cty.parse(text);
const book = (o: Partial<LB.Book> = {}): LB.Book => ({ id: 1, name: 'WW', station_call: 'M0XYZ', operator: '', my_grid: 'IO91', contest: 'CQ-WW-CW', settings: { exch: '14' }, count: 0, last_ms: 0, ...o }) as LB.Book;
type Q = [call: string, band: string, exch: string, mode?: string, grid?: string];
const index = (qs: Q[], b = 1): LF.Index => ({
  version: 1,
  id: qs.map((_, i) => i + 1),
  book: qs.map(() => b),
  call: qs.map((q) => q[0]),
  at: qs.map((_, i) => 1e12 + i * 60_000),
  band: qs.map((q) => q[1]),
  mode: qs.map((q) => q[3] ?? 'CW'),
  grid: qs.map((q) => q[4] ?? ''),
  conf: qs.map(() => 0),
  state: qs.map(() => ''),
  cqz: qs.map(() => 0),
  exch: qs.map((q) => q[2]),
});
const put = (b: LB.Book, qs: Q[]) => LB.useLog.setState({ books: [b], lookup: LF.lookupOf(index(qs)), call: 'M0XYZ' });
const texts = (v: ReturnType<typeof CN.verdictOf>) => (v?.kind === 'mult' ? v.mults.map((m) => m.text + (m.guess ? '?' : '')) : (v?.kind ?? null));

beforeEach(() => {
  vi.spyOn(cty, 'lookup').mockImplementation((c) => cty.find(table, c));
  CN.useHist.setState({ key: '', h: null, error: '' });
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('the logbook’s score', () => {
  it('as it stands, worked out again only when something changed', () => {
    const b = book();
    put(b, [['DL1ABC', '20m', '14'], ['K1ABC', '20m', '05']]);
    const s = CN.scoreOf(b)!;
    expect([s.qsos, s.points, s.mults, s.total]).toEqual([2, 4, 4, 16]);
    expect(CN.scoreOf(b)).toBe(s);
    LB.useLog.setState({ status: null });
    expect(CN.scoreOf(b)).toBe(s);
    // another station's: other points
    expect(CN.scoreOf(book({ station_call: 'K9XYZ' }))!.points).toBe(3);
    put(b, [['DL1ABC', '20m', '14']]);
    expect(CN.scoreOf(b)!.total).toBe(2);
  });
  it('the session’s station where the logbook has none', () => {
    saveStation({ call: 'K9XYZ', locator: 'EN52' });
    put(book({ station_call: '' }), [['DL1ABC', '20m', '14']]);
    expect(CN.scoreOf(book({ station_call: '' }))!.points).toBe(3);
    saveStation({ call: '', locator: '' });
  });
  it('none for no contest, for one whose rules aren’t here, or without the country table', () => {
    expect([CN.scoreOf(null), CN.scoreOf(book({ contest: '' })), CN.scoreOf(book({ contest: 'JIDX-CW' }))]).toEqual([null, null, null]);
    vi.spyOn(cty, 'lookup').mockReturnValue(null);
    expect(CN.scoreOf(book())).toBeNull();
  });
  it('a QSO just logged counts at once, its exchange with it', async () => {
    const b = book();
    put(b, []);
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ qso: { id: 9, book: 1, fields: { CALL: 'JA1ABC', BAND: '20m', MODE: 'CW', FREQ: '14.02', QSO_DATE: '20261128', TIME_ON: '120000', SRX_STRING: '25', STATE: 'tk' }, created_ms: 1, updated_ms: 1 } })));
    LB.useLog.setState({ draft: { ...LF.EMPTY_DRAFT, f: { CALL: 'JA1ABC', SRX_STRING: '25' }, mode: 'CW', freqHz: 14_020_000 } });
    expect(await LB.logEntry(), LB.useLog.getState().status?.text).toBe(true);
    const s = CN.scoreOf(b)!;
    expect([s.qsos, s.points, s.mults, s.unsure]).toEqual([1, 3, 2, []]);
    expect(LB.useLog.getState().lookup.idx.state).toEqual(['TK']);
  });
});

describe('what a call is expected to send', () => {
  it('what it sent on another band, before the file, before its country’s zone', () => {
    const b = book({ settings: { exch: '14', hist: { file: 'ww.txt', calls: 2, at: 5 } } });
    put(b, [['K1ABC', '40m', '599 05']]);
    expect(CN.expectedOf(b, 'k1abc')).toEqual({ text: '05', from: 'sent on 40m' });
    // (no file yet)
    expect(CN.expectedOf(b, 'W6XYZ')).toBeNull();
    CN.useHist.setState({ key: '1|5', h: { calls: new Map([['W6XYZ', { cqzone: '3' }], ['K1ABC', { cqzone: '4' }]]), skipped: 0 } });
    expect(CN.expectedOf(b, 'W6XYZ')).toEqual({ text: '3', from: 'ww.txt' });
    expect(CN.expectedOf(b, 'K1ABC')!.text).toBe('05');
    expect(CN.expectedOf(b, 'JA1ABC')).toEqual({ text: '25', from: 'Japan’s zone' });
    // the US is in three zones, a ship anywhere; a call half typed is nobody's
    expect([CN.expectedOf(b, 'K2ABC'), CN.expectedOf(b, 'G3ABC/MM'), CN.expectedOf(b, 'JA'), CN.expectedOf(null, 'JA1ABC')]).toEqual([null, null, null, null]);
    // another logbook's file isn't this one's
    CN.useHist.setState({ key: '2|5' });
    expect(CN.expectedOf(b, 'W6XYZ')).toBeNull();
  });
  it('a locator as logged; never a serial number', () => {
    const d = book({ contest: 'WW-DIGI' });
    put(d, [['K1ABC', '40m', '', 'FT8', 'FN42aa']]);
    expect(CN.expectedOf(d, 'K1ABC')).toEqual({ text: 'FN42', from: 'sent on 40m' });
    const w = book({ contest: 'CQ-WPX-CW' });
    put(w, [['K1ABC', '40m', '123']]);
    expect(CN.expectedOf(w, 'K1ABC')).toBeNull();
  });
});

describe('what working it would be', () => {
  it('by its country now, by its zone as expected until it’s sent', () => {
    const b = book();
    put(b, [['DL1ABC', '20m', '14']]);
    expect(texts(CN.verdictOf(b, 'JA1ABC', '20m', 'CW'))).toEqual(['zone 25?', 'Japan']);
    expect(texts(CN.verdictOf(b, 'JA1ABC', '20m', 'CW', '25'))).toEqual(['zone 25', 'Japan']);
    expect(texts(CN.verdictOf(b, 'DL2ABC', '20m', 'CW'))).toBe('qso');
    expect(texts(CN.verdictOf(b, 'DL1ABC', '20m', 'CW'))).toBe('dupe');
    expect(texts(CN.verdictOf(b, 'DL1ABC', '20m', 'SSB'))).toBe('none');
    expect(CN.verdictOf(book({ contest: 'JIDX-CW' }), 'JA1ABC', '20m', 'CW')).toBeNull();
  });
  it('the mark on a decoded call: only what’s certain; never over a dupe or a call worked, nor outside a contest', () => {
    const b = book();
    put(b, [['DL1ABC', '20m', '14'], ['ZL1ABC', '20m', '32'], ['EA1ABC', '20m', '14']]);
    expect(LB.markNow('JA1ABC', '20m', 'CW')).toBe('mult');
    expect(LB.markNow('DL1ABC', '20m', 'CW')).toBe('dupe');
    expect(LB.markNow('DL2ABC', '20m', 'CW')).toBeNull();
    // Canary Islands: a new country in a zone only expected
    expect(LB.markNow('EA8ABC', '20m', 'CW')).toBe('mult');
    // (a W6 would be a new zone, but its call doesn't say so)
    put(b, [['K1ABC', '20m', '05']]);
    expect(LB.markNow('W6XYZ', '20m', 'CW')).toBeNull();
    // nor where only a file says so
    const f = book({ settings: { hist: { file: 'ww.txt', calls: 1, at: 5 } } });
    put(f, [['K1ABC', '20m', '05']]);
    CN.useHist.setState({ key: '1|5', h: { calls: new Map([['W6XYZ', { cqzone: '3' }]]), skipped: 0 } });
    expect(texts(CN.verdictOf(f, 'W6XYZ', '20m', 'CW'))).toEqual(['zone 3?']);
    expect(LB.markNow('W6XYZ', '20m', 'CW')).toBeNull();
    // the mode isn't the contest's
    expect(LB.markNow('JA1ABC', '20m', 'FT8')).toBeNull();
    put(book({ contest: '' }), []);
    expect(LB.markNow('JA1ABC', '20m', 'CW')).toBeNull();
    put(book({ contest: 'JIDX-CW' }), []);
    expect(LB.markNow('JA1ABC', '20m', 'CW')).toBeNull();
  });
  it('dupes by the contest’s rule unless chosen: once a band in CQ WW whatever the mode, once in the Sweepstakes', () => {
    expect([LB.dupeRule(book()), LB.dupeRule(book({ contest: 'ARRL-SS-CW' })), LB.dupeRule(book({ contest: 'JIDX-CW' })), LB.dupeRule(book({ contest: '' })), LB.dupeRule(book({ settings: { dupe: 'none' } })), LB.dupeRule(null)]).toEqual(['band', 'once', 'band-mode', 'none', 'none', 'none']);
    // (the RSGB's: PSK63 and RTTY each once)
    expect(['RSGB-80M-CC', 'RSGB-AFS-CONTEST-DATA', 'JIDX-CW'].map((contest) => LB.dupeRule(book({ contest })))).toEqual(['band-each', 'band-each', 'band-mode']);
    expect(LB.dupesIn(book({ contest: 'RSGB-80M-CC', settings: { dupe: 'once', dupe_h: 12 } }), 5)).toEqual({ rule: 'once', hours: 12, at: 5 });
  });
});

describe('a call history kept with the logbook', () => {
  it('read once, again when another is given; why not when it can’t be', async () => {
    const f = vi.fn(async (_u: string) => new Response('K1ABC,Bob,,,05'));
    vi.stubGlobal('fetch', f);
    const b = book({ settings: { hist: { file: 'a.txt', calls: 1, at: 7 } } });
    await CN.readHistory(b);
    await CN.readHistory(b);
    expect([f.mock.calls.length, f.mock.calls[0]![0], CN.useHist.getState().h!.calls.size]).toEqual([1, '/api/log/books/1/history', 1]);
    await CN.readHistory(book({ settings: { hist: { file: 'b.txt', calls: 1, at: 8 } } }));
    expect(f).toHaveBeenCalledTimes(2);
    await CN.readHistory(book());
    expect(CN.useHist.getState()).toMatchObject({ key: '', h: null });
    vi.stubGlobal('fetch', async () => new Response('', { status: 404 }));
    await CN.readHistory(b);
    expect(CN.useHist.getState()).toMatchObject({ h: null, error: 'the server said 404' });
  });
  it('put and taken away: the file first, then the logbook’s settings, the rest of them kept', async () => {
    const seen: string[] = [];
    let refuse = 0;
    vi.stubGlobal('fetch', async (u: string, i?: RequestInit) => {
      if (refuse) return new Response('', { status: refuse });
      if (i?.method) seen.push(`${i.method} ${u} ${u.endsWith('history') ? (i.body ? await (i.body as Blob).text() : '') : JSON.stringify(JSON.parse(String(i.body)).settings)}`);
      return new Response(JSON.stringify(u.endsWith('index') ? LF.EMPTY_INDEX : { books: [], version: 1, scp: {} }));
    });
    vi.spyOn(Date, 'now').mockReturnValue(99);
    await CN.putHistory(book(), { name: 'x.txt', text: 'K1ABC,Bob', calls: 1 });
    await CN.putHistory(book({ settings: { exch: '14', hist: { file: 'x.txt', calls: 1, at: 99 } } }), null);
    expect(seen).toEqual(['PUT /api/log/books/1/history K1ABC,Bob', 'PUT /api/log/books/1 {"exch":"14","hist":{"file":"x.txt","calls":1,"at":99}}', 'DELETE /api/log/books/1/history ', 'PUT /api/log/books/1 {"exch":"14"}']);
    refuse = 413;
    await expect(CN.putHistory(book(), { name: 'x.txt', text: 'x', calls: 1 })).rejects.toThrow('8 MB');
    expect(seen.length).toBe(4);
  });
});
