import { afterEach, describe, expect, it, vi } from 'vitest';
import * as Q from './qrz';
import * as LB from './logbook';
import * as P from './prefs';

const book = (id: number, station_call: string) => ({ id, name: `B${id}`, station_call }) as LB.Book;

describe("a session's logbook, by its callsign", () => {
  const books = [book(1, ''), book(2, 'MM3NDH'), book(3, 'GM9PSY')];
  const st = (call: string) => ({ ...LB.useLog.getState(), books, call });

  it('only its own callsign’s logbooks, or one for any callsign', () => {
    expect(books.map((b) => LB.forSession(b, 'MM3NDH'))).toEqual([true, true, false]);
    expect(books.map((b) => LB.forSession(b, 'mm3ndh '))).toEqual([true, true, false]);
    expect(books.map((b) => LB.forSession(b, ''))).toEqual([true, true, true]);
  });

  it('the chosen one while it is the session’s; else its callsign’s', () => {
    P.put('logBook', 3);
    expect(LB.activeBook(st('GM9PSY'))?.id).toBe(3);
    expect(LB.activeBook(st('MM3NDH'))?.id).toBe(2);
    expect(LB.activeBook(st('K1ABC'))?.id).toBe(1);
    expect(LB.callMismatch(st('GM9PSY'))).toBeNull();
    // none of its callsign, none for any: the chosen, said why it can't be logged into
    const only = [book(3, 'GM9PSY')];
    expect(LB.activeBook({ ...st('K1ABC'), books: only })?.id).toBe(3);
    expect(LB.callMismatch({ ...st('K1ABC'), books: only })).toContain('K1ABC');
  });
});

describe("QRZ.com into the entry on asking (a QSO being edited, logged without its record)", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    Q.useQrz.setState({ account: null });
    LB.useLog.setState({ draft: { f: {}, mode: '', freqHz: 0, when: '', editing: null } });
  });
  const qrzSays = (record: Record<string, string> | null) =>
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify(record ? { found: true, result: { record } } : { found: false }), { status: 200 }));
  const editing = (f: Record<string, string>) =>
    LB.useLog.setState({ draft: { f, mode: 'FT8', freqHz: 0, when: '', editing: { id: 7, book: 2, updated_ms: 1000 } as never } });

  it('fills the empty fields, keeps the rest, and says what it did', async () => {
    editing({ CALL: 'K1ABC', GRIDSQUARE: 'FN42', NAME: 'Jo' });
    expect(await LB.qrzIntoDraft()).toMatch(/account/);
    Q.useQrz.setState({ account: { user: 'MM3NDH', passwordSet: true } });
    qrzSays({ fname: 'JOHN', name: 'SMITH', addr2: 'Boston', grid: 'FN42ab', country: 'United States', cqzone: '5' });
    expect(await LB.qrzIntoDraft()).toBe('QRZ.com: Grid, QTH, country, CQ zone (Save keeps them)');
    expect(LB.useLog.getState().draft.f).toMatchObject({ CALL: 'K1ABC', NAME: 'Jo', QTH: 'Boston', GRIDSQUARE: 'FN42ab', COUNTRY: 'United States', CQZ: '5' });
    expect(await LB.qrzIntoDraft()).toMatch(/nothing new/);
    qrzSays(null);
    editing({ CALL: 'K1XYZ' });
    expect(await LB.qrzIntoDraft()).toMatch(/has nothing for K1XYZ/);
  });
});

describe('a QSO logged before QRZ.com answered', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    Q.useQrz.setState({ account: null });
  });
  const row = (fields: Record<string, string>): LB.QsoRow => ({ id: 7, book: 2, fields, created_ms: 1, updated_ms: 1000 });
  const qrzSays = (record: Record<string, string> | null) =>
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify(record ? { found: true, result: { record } } : { found: false }), { status: 200 }));

  it('is filled in when the record comes, the QSO as it was logged (its revision)', async () => {
    Q.useQrz.setState({ account: { user: 'MM3NDH', passwordSet: true } });
    qrzSays({ fname: 'JOHN', name: 'SMITH', addr2: 'Boston', grid: 'FN42ab', country: 'United States' });
    const sent: { id: number; body: Record<string, unknown> }[] = [];
    const put = async (id: number, body: object) => (sent.push({ id, body: body as Record<string, unknown> }), { qso: row({ CALL: 'K1ABC' }) });
    expect(await LB.qrzLater(row({ CALL: 'K1ABC', GRIDSQUARE: 'FN42', RST_SENT: '-10' }), put)).toBe(true);
    expect(sent).toHaveLength(1);
    expect(sent[0]!.id).toBe(7);
    expect(sent[0]!.body).toMatchObject({ book: 2, if_updated: 1000, fields: { CALL: 'K1ABC', RST_SENT: '-10', NAME: 'John Smith', QTH: 'Boston', GRIDSQUARE: 'FN42ab', COUNTRY: 'United States' } });
  });

  it('is left alone with nothing new, no record, no account, or the QSO changed meanwhile', async () => {
    const put = vi.fn(async () => ({ qso: row({}) }));
    // no account: not even asked
    qrzSays({ grid: 'FN42' });
    expect(await LB.qrzLater(row({ CALL: 'K1ABC' }), put)).toBe(false);
    Q.useQrz.setState({ account: { user: 'MM3NDH', passwordSet: true } });
    // not found
    qrzSays(null);
    expect(await LB.qrzLater(row({ CALL: 'K1ABC' }), put)).toBe(false);
    // nothing it hasn't already
    qrzSays({ grid: 'FN42' });
    expect(await LB.qrzLater(row({ CALL: 'K1ABC', GRIDSQUARE: 'FN42' }), put)).toBe(false);
    expect(put).not.toHaveBeenCalled();
    // changed meanwhile: the server refuses, and that's the end of it
    qrzSays({ grid: 'FN42' });
    expect(await LB.qrzLater(row({ CALL: 'K1ABC' }), async () => Promise.reject(new Error('changed by another page')))).toBe(false);
  });
});

describe("a call's park from POTA's spots", () => {
  const spot = (call: string, ref: string, timeMs: number, expiresMs: number, source = 'pota') =>
    ({ source, call, hz: 14_250_000, mode: 'SSB', comment: '', spotter: '', timeMs, expiresMs, argb: 0, ref }) as Parameters<typeof LB.potaRefOf>[0][number];
  it('the newest spot of the call not gone yet; none from another source', () => {
    const spots = [spot('K1ABC', 'US-0001', 100, 1000), spot('K1ABC', 'us-0002', 200, 1000), spot('K1ABC', 'US-0003', 300, 400), spot('K2ABC', 'US-0004', 100, 1000, 'cluster')];
    expect(LB.potaRefOf(spots, ' k1abc', 500)).toBe('US-0002');
    expect(LB.potaRefOf(spots, 'K2ABC', 500)).toBe('');
    expect(LB.potaRefOf(spots, '', 500)).toBe('');
  });
});

describe("the park filled in from POTA's spots follows the call, however it changes", () => {
  it('typed, then a keyer\'s QSO with another call: its park, or none; one typed by the operator stays', async () => {
    const { useStore } = await import('../store');
    const now = Date.now();
    const spots = [{ source: 'pota', call: 'K1ABC', hz: 14_074_000, mode: 'CW', comment: '', spotter: '', timeMs: now, expiresMs: now + 3_600_000, argb: 0, ref: 'US-0001' }];
    useStore.setState({ spots } as never);
    LB.wipe();
    LB.setField('CALL', 'K1ABC');
    expect(LB.useLog.getState().draft.f.POTA_REF).toBe('US-0001');
    LB.fromKeyer({ call: 'W2XYZ', mode: 'CW', rstSent: '599', serial: null });
    expect(LB.useLog.getState().draft.f).toMatchObject({ CALL: 'W2XYZ' });
    expect(LB.useLog.getState().draft.f.POTA_REF).toBeUndefined();
    LB.fromKeyer({ call: 'K1ABC', mode: 'CW', rstSent: '599', serial: null });
    expect(LB.useLog.getState().draft.f.POTA_REF).toBe('US-0001');
    LB.setField('POTA_REF', 'US-0009');
    LB.fromKeyer({ call: 'W2XYZ', mode: 'CW', rstSent: '599', serial: null });
    expect(LB.useLog.getState().draft.f.POTA_REF).toBe('US-0009');
    LB.wipe();
  });
});

describe("a QSO logged from elsewhere (the FT sequencing) with the entry's references", () => {
  it("the logbook's own, the call's park from POTA's spots; none given over", () => {
    const b = { ...book(1, ''), settings: { my_refs: { MY_SOTA_REF: 'g/ld-001', MY_SIG: 'Castles' } } } as LB.Book;
    const spots = [{ source: 'pota', call: 'K1ABC', hz: 14_074_000, mode: 'FT8', comment: '', spotter: '', timeMs: 1, expiresMs: 1e15, argb: 0, ref: 'US-0001' }] as Parameters<typeof LB.withRefs>[2];
    expect(LB.withRefs({ CALL: 'K1ABC' }, b, spots, 1000)).toEqual({ CALL: 'K1ABC', MY_SOTA_REF: 'G/LD-001', POTA_REF: 'US-0001' });
    expect(LB.withRefs({ CALL: 'K1ABC', POTA_REF: 'US-0009', MY_SOTA_REF: 'X' }, b, spots, 1000)).toEqual({ CALL: 'K1ABC', POTA_REF: 'US-0009', MY_SOTA_REF: 'X' });
    // (the call's parks normalised, as they're kept)
    expect(LB.withRefs({ CALL: 'K1ABC', POTA_REF: ' us-0001 , us-0002' }, null, [], 1000).POTA_REF).toBe('US-0001,US-0002');
    expect(LB.withRefs({ CALL: 'G4ABC' }, null, spots, 1000)).toEqual({ CALL: 'G4ABC' });
  });
});

describe('the one call', () => {
  it('a keyer window’s call goes into the entry, the entry’s into every one of theirs', async () => {
    const M = await import('./cwmem');
    vi.stubGlobal('fetch', async () => new Response('{}', { status: 500 }));
    LB.wipe();
    LB.start();
    M.setCall('K1ABC', M.PSK_BOOK);
    expect(LB.useLog.getState().draft.f.CALL).toBe('K1ABC');
    LB.setField('CALL', 'W2XYZ');
    expect(M.BOOKS.map((b) => M.getCall(b))).toEqual(['W2XYZ', 'W2XYZ', 'W2XYZ']);
    M.setCall('DL1ABC', M.CW_BOOK);
    expect(LB.useLog.getState().draft.f.CALL).toBe('DL1ABC');
    LB.wipe();
    expect(M.BOOKS.map((b) => M.getCall(b))).toEqual(['', '', '']);
    vi.unstubAllGlobals();
  });
});
