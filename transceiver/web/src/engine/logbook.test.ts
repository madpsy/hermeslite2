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
