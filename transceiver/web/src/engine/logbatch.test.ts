import { afterEach, describe, expect, it, vi } from 'vitest';
import * as B from './logbatch';
import * as LB from './logbook';

const rows = [1, 2, 3, 4, 5].map((id) => ({ id }));
const out = (p: Partial<B.Outcome>): B.Outcome => ({ asked: 0, changed: 0, same: 0, skipped: 0, skips: [], refused: 0, problems: [], uploads: {}, sample: [], stamp: 's', what: '', batch: null, ...p });

describe('the QSOs chosen', () => {
  it('some by number; every one that matches but a few', () => {
    let c = B.choose(B.NONE, [1, 2, 3], true);
    c = B.choose(c, [2], false);
    expect([B.isChosen(c, 1), B.isChosen(c, 2), B.howMany(c, 100)]).toEqual([true, false, 2]);
    expect(B.selectOf(c, 9, 'x', [])).toEqual({ ids: [1, 3] });
    let a: B.Chosen = { all: true, except: new Set() };
    a = B.choose(a, [4, 5], false);
    a = B.choose(a, [5], true);
    expect([B.isChosen(a, 4), B.isChosen(a, 5), B.howMany(a, 100)]).toEqual([false, true, 99]);
    const f = [{ field: 'band', op: 'is' as const, value: '20m' }];
    expect(B.selectOf(a, 9, 'x', f)).toEqual({ book: 9, q: 'x', filter: f, except: [4] });
    expect(B.leaveOut({ ids: [1, 2, 3] }, [2])).toEqual({ ids: [1, 3] });
    expect(B.leaveOut({ book: 9, q: '', filter: [], except: [4] }, [4, 6])).toEqual({ book: 9, q: '', filter: [], except: [4, 6] });
  });
  it('Shift: all between, either way; from one no longer shown, that one only', () => {
    expect(B.between(rows, 2, 4)).toEqual([2, 3, 4]);
    expect(B.between(rows, 4, 2)).toEqual([2, 3, 4]);
    expect(B.between(rows, 99, 4)).toEqual([4]);
  });
});

describe('what a change will do, said', () => {
  it('in how many, how many already so, how many left out or refused', () => {
    const set: B.Action = { kind: 'set', set: { TX_PWR: '5' }, only_empty: false };
    expect(B.summary(set, out({ asked: 40, changed: 12, same: 28 }))).toBe('Changes 12 of 40 QSOs; 28 have this already');
    expect(B.summary({ ...set, only_empty: true }, out({ asked: 40, changed: 12, same: 28 }))).toBe('Changes 12 of 40 QSOs; 28 left as they are');
    expect(B.summary(set, out({ asked: 1, changed: 1 }))).toBe('Changes all 1 QSO');
    expect(B.summary(set, out({ asked: 3, same: 3 }))).toBe('Changes nothing; 3 have this already');
    expect(B.summary({ kind: 'move', to: 2 }, out({ asked: 5, changed: 3, skipped: 1, refused: 1 }))).toBe('Moves 3 of 5 QSOs; 1 left out: the same QSO is in that logbook already; 1 can’t be changed so');
    expect(B.summary({ kind: 'merge', groups: [[1, 2], [3, 4, 5]] }, out({ asked: 5 }))).toBe('5 QSOs become 2');
    expect(B.verb({ kind: 'merge', groups: [[1, 2]] }, 0)).toBe('Merge 1 set');
    expect(B.verb({ kind: 'delete' }, 1200)).toBe('Delete 1,200 QSOs');
  });
  it('what goes to the services again, is deleted there, or stays as it was; nothing for what they have', () => {
    expect(B.uploadLines({ lotw: { again: 2 }, qrz: { replace: 1, delete: 3 }, clublog: { has: 5 }, eqsl: { changed: 1 } }).map((x) => x.text)).toEqual([
      'QRZ.com logbook: 1 QSO sent again, in place of the one there',
      'QRZ.com logbook: 3 QSOs deleted there too',
      'eQSL: 1 QSO stays there as sent before (put right there by hand if it matters)',
      'LoTW: 2 QSOs sent again (it keeps the old ones too: nothing sent there can be taken back)',
    ]);
    expect(B.uploadLines({})).toEqual([]);
  });
  it('an undo that left some, and why, each reason once', () => {
    const w = (id: number, qso: string, why: string) => ({ id, qso, start_ms: 0, why });
    expect(B.undoneText({ undone: 10, refused: 0, why: [] })).toBe('Undone: 10 QSOs');
    expect(B.undoneText({ undone: 1, refused: 3, why: [w(1, 'K1A', 'changed since'), w(2, 'K1B', 'changed since'), w(3, 'K1C', 'gone')] })).toBe('Undone: 1 QSO. 3 QSOs left as they are: K1A and 1 more: changed since; K1C: gone');
    expect(B.undoneText({ undone: 0, refused: 1, why: [w(1, 'K1A', 'changed since')] })).toBe('Nothing undone. 1 QSO left as it is: K1A: changed since');
    expect(B.undoneText({ undone: 0, refused: 0, why: [] }, 'Restored')).toBe('Nothing left to be restored');
  });
});

describe('duplicates side by side', () => {
  const q = (id: number, fields: Record<string, string>) => ({ id, book: 1, fields, created_ms: 0, updated_ms: 0 });
  it('what differs, and when, band and mode always; the one kept first when merged', () => {
    const a = q(1, { CALL: 'K1A', QSO_DATE: '20261201', TIME_ON: '1200', BAND: '20m', MODE: 'CW', NAME: 'Bob', COMMENT: 'x' });
    const b = q(2, { CALL: 'K1A', QSO_DATE: '20261201', TIME_ON: '1202', BAND: '20M', MODE: 'CW', NAME: 'BOB', APP_X: '1', COMMENT: 'x' });
    expect(B.sideBySide([a, b])).toEqual([
      { k: 'UTC', v: ['2026-12-01 12:00:00', '2026-12-01 12:02:00'], differ: true },
      { k: 'BAND', v: ['20m', '20M'], differ: false },
      { k: 'MODE', v: ['CW', 'CW'], differ: false },
      { k: 'APP_X', v: ['', '1'], differ: true },
    ]);
    expect(B.mergeGroups([{ qsos: [a, b], keep: 2 }])).toEqual([[2, 1]]);
  });
});

describe('done on the server', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    LB.useLog.setState({ done: null });
  });
  const server = (answers: Record<string, unknown>) => {
    const asked: { path: string; body: unknown }[] = [];
    vi.stubGlobal('fetch', async (path: string, init?: RequestInit) => {
      asked.push({ path, body: init?.body ? JSON.parse(String(init.body)) : null });
      const a = answers[path.split('?')[0]!];
      if (a instanceof Response) return a;
      return new Response(JSON.stringify(a ?? {}), { status: a ? 200 : 404 });
    });
    return asked;
  };
  it('tried, then done with the stamp it was tried with, and said with its number to undo', async () => {
    const asked = server({ '/api/log/batch': out({ asked: 2, changed: 2, what: 'TX_PWR set to 5 on 2 QSOs', batch: 7 }) });
    const of = { ids: [1, 2] };
    const act: B.Action = { kind: 'set', set: { TX_PWR: '5' }, only_empty: false };
    const t = await B.tryIt(of, act);
    await B.doIt(of, act, t);
    expect(asked.slice(0, 2).map((a) => a.body)).toEqual([
      { of, act, dry: true },
      { of, act, stamp: 's', dry: false },
    ]);
    expect(LB.useLog.getState().done).toMatchObject({ text: 'TX_PWR set to 5 on 2 QSOs.', batch: 7, bad: false });
  });
  it('a QSO being edited isn’t saved over a batch that changed it', async () => {
    server({ '/api/log/batch': out({ changed: 1, what: 'x', batch: 1 }) });
    LB.edit({ id: 5, book: 1, fields: { CALL: 'K1A' }, created_ms: 0, updated_ms: 1 });
    await B.doIt({ ids: [4] }, { kind: 'delete' }, out({}));
    expect(LB.useLog.getState().draft.editing?.id).toBe(5);
    await B.doIt({ ids: [5] }, { kind: 'delete' }, out({}));
    expect(LB.useLog.getState().draft.editing).toBeNull();
    expect(LB.useLog.getState().editingRow).toBeNull();
  });
  it('a card marked sent today: one QSO, looked at first, and undone as any change', async () => {
    const asked = server({ '/api/log/batch': out({ asked: 1, changed: 1, what: 'x', batch: 3 }) });
    await B.markCard(8, 'sent');
    expect(asked[1]!.body).toMatchObject({ of: { ids: [8] }, act: { kind: 'set', set: { QSL_SENT: 'Y', QSLSDATE: new Date().toISOString().slice(0, 10).replace(/-/g, '') } }, dry: false });
    expect(LB.useLog.getState().done?.batch).toBe(3);
    expect(B.cardFields('received', Date.UTC(2026, 0, 2))).toEqual({ QSL_RCVD: 'Y', QSLRDATE: '20260102' });
  });
  it('refused: its words, nothing said to be done', async () => {
    server({ '/api/log/batch': new Response(JSON.stringify({ error: 'the log has changed since you looked' }), { status: 409 }) });
    await expect(B.doIt({ ids: [1] }, { kind: 'delete' }, out({}))).rejects.toThrow('the log has changed since you looked');
    expect(LB.useLog.getState().done).toBeNull();
  });
  it('an undo, a restore: said, and no undo of it offered there', async () => {
    const asked = server({ '/api/log/undo': { undone: 2, refused: 0, why: [] }, '/api/log/restore': { undone: 1, refused: 0, why: [] } });
    await B.undo(7);
    expect(LB.useLog.getState().done).toMatchObject({ text: 'Undone: 2 QSOs', batch: null });
    await B.restore([3], null);
    await B.restore([3], 2);
    expect(LB.useLog.getState().done?.text).toBe('Restored: 1 QSO');
    expect(asked.filter((a) => a.body).map((a) => a.body)).toEqual([{ batch: 7 }, { ids: [3] }, { ids: [3], into: 2 }]);
  });
  it('a delete says so with its undo; a page of the list asks with its filter', async () => {
    const asked = server({ '/api/log/qsos/3': { ok: true, batch: 9 }, '/api/log/qsos': { qsos: [], total: 0 } });
    await LB.removeQso(3);
    expect(LB.useLog.getState().done).toMatchObject({ batch: 9 });
    expect(await LB.qsosWhere(1, 'bob', [{ field: 'band', op: 'is', value: '20m' }], 50)).toEqual({ qsos: [], total: 0 });
    const u = new URLSearchParams(asked.at(-1)!.path.split('?')[1]);
    expect([u.get('book'), u.get('q'), u.get('f'), u.get('limit')]).toEqual(['1', 'bob', '[{"field":"band","op":"is","value":"20m"}]', '50']);
  });
  it('the chosen exported: the file and its name', async () => {
    server({ '/api/log/export': new Response('<eoh>', { status: 200, headers: { 'content-disposition': 'attachment; filename="2-QSOs-20261224.adi"' } }) });
    const f = await B.exportChosen({ ids: [1, 2] }, 'adi');
    expect([f.name, await f.blob.text()]).toEqual(['2-QSOs-20261224.adi', '<eoh>']);
  });
});
