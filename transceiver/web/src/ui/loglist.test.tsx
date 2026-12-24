// The log window's list and what's done from it, as drawn: what's chosen and what can be done with it, the filter's
// chips, what a change says it will do, its Undo, and why a QSO isn't confirmed.

import { beforeEach, describe, expect, it, vi } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
vi.mock('./Dock', () => ({}));
vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
import * as B from '../engine/logbatch';
import * as LB from '../engine/logbook';
import * as LU from '../engine/lotwusers';
import * as P from '../engine/prefs';
import { WhyNot } from './LogAwards';
import { BatchDialog, Preview } from './LogBatch';
import { DuplicatesDialog } from './LogDuplicates';
import { FilterBar } from './LogFilter';
import { LogDone, PlayQso, QsoList } from './LogList';

const book = { id: 1, name: 'Main', station_call: 'M0ABC', operator: '', my_grid: '', contest: '', settings: {}, created_ms: 0, count: 12, last_ms: 0 } as LB.Book;
const text = (el: React.ReactElement) =>
  renderToStaticMarkup(el)
    .replace(/<[^>]+>/g, ' ')
    .replace(/&#x27;/g, "'")
    .replace(/\s+/g, ' ')
    .trim();
const out = (p: Partial<B.Outcome>): B.Outcome => ({ asked: 3, changed: 0, same: 0, skipped: 0, skips: [], refused: 0, problems: [], uploads: {}, sample: [], stamp: 's', what: '', batch: null, ...p });

// (drawn on a server, a component reads a store's first state)
const st = (o: Partial<ReturnType<typeof LB.useLog.getState>>) => Object.assign(LB.useLog.getInitialState(), o);
beforeEach(() => st({ books: [book], done: null, draft: { f: {}, mode: '', freqHz: 0, when: '', editing: null } }));

describe('the list', () => {
  it('its tools, and a box to choose every one by', () => {
    const t = renderToStaticMarkup(<QsoList book={book} contest={false} />);
    expect(t).toContain('Duplicates…');
    expect(t).toContain('Changes…');
    expect(t).toContain('aria-label="Choose all');
    expect(t).not.toContain('Move…');
  });
  it('a filter shown as chips, each with its cross; Clear all with more than one', () => {
    const one = [{ field: 'band', op: 'is' as const, value: '20m' }];
    expect(text(<FilterBar book={book} conds={[]} onChange={() => {}} />)).toBe('Filter…');
    expect(text(<FilterBar book={book} conds={one} onChange={() => {}} />)).toBe('Filter… 20m ×');
    expect(text(<FilterBar book={book} conds={[...one, { field: 'confirmed', op: 'not', value: 'any' }]} onChange={() => {}} />)).toBe('Filter… 20m × Not confirmed × Clear all');
    expect(renderToStaticMarkup(<FilterBar book={book} conds={one} onChange={() => {}} />)).toContain('aria-label="Remove: 20m"');
  });
});

describe('what was done, and its Undo', () => {
  it('in the notice itself, only when it can be', () => {
    expect(text(<LogDone />)).toBe('');
    B.say('TX_PWR set to 5 on 2 QSOs.', 7);
    st({ done: LB.useLog.getState().done });
    expect(text(<LogDone />)).toBe('TX_PWR set to 5 on 2 QSOs. Undo ×');
    B.say('Undone: 2 QSOs');
    st({ done: LB.useLog.getState().done });
    expect(text(<LogDone />)).toBe('Undone: 2 QSOs ×');
  });
});

describe('what a change will do, before it does', () => {
  const act: B.Action = { kind: 'set', set: { TX_PWR: '5' }, only_empty: false };
  it('nothing chosen yet, one refused, the QSOs before and after, the uploads', () => {
    expect(text(<Preview act={null} out={null} err={null} busy={false} empty="Give the value" />)).toBe('Give the value');
    expect(text(<Preview act={act} out={null} err="the log has changed" busy={false} empty="" />)).toBe('the log has changed');
    const t = text(
      <Preview
        act={act}
        out={out({ changed: 2, refused: 1, problems: [{ id: 9, qso: 'K1ABC 20m CW', start_ms: Date.UTC(2026, 11, 1), why: 'no' }], uploads: { qrz: { replace: 2 } }, sample: [{ id: 1, qso: 'DL1A 20m CW', start_ms: Date.UTC(2026, 11, 2), was: { TX_PWR: null }, is: { TX_PWR: '5' } }] })}
        err={null}
        busy={false}
        empty=""
        onLeaveOut={() => {}}
      />,
    );
    for (const s of ['Changes 2 of 3 QSOs; 1 can’t be changed so', '⚠ QRZ.com logbook: 2 QSOs sent again, in place of those there', 'K1ABC 20m CW 2026-12-01 00:00: no', 'Leave it out', '2026-12-02 00:00 DL1A 20m CW empty 5', 'and 1 more']) expect(t).toContain(s);
  });
  it('nothing to press until it has been looked at; no other logbook to move to, said', () => {
    const el = (kind: 'set' | 'move' | 'delete') => <BatchDialog kind={kind} start={{ ids: [1, 2, 3] }} n={3} book={book} onClose={() => {}} onDone={() => {}} />;
    expect(renderToStaticMarkup(el('delete'))).toMatch(/<button class="btn danger"[^>]*disabled=""[^>]*>Delete<\/button>/);
    expect(text(el('delete'))).toContain('Kept for 30 days');
    expect(text(el('move'))).toContain('There is no other logbook yet');
    expect(text(el('set'))).toContain('Change a field of 3 QSOs');
  });
  it('duplicates: the minutes last chosen', () => {
    const m = new Map([['hl2trx.logDupeMin', '10']]);
    vi.stubGlobal('localStorage', { getItem: (k: string) => m.get(k) ?? null, setItem: () => {} });
    expect(P.get('logDupeMin')).toBe(10);
    expect(renderToStaticMarkup(<DuplicatesDialog book={book} onClose={() => {}} />)).toMatch(/<option value="10" selected="">10 minutes/);
    vi.unstubAllGlobals();
  });
});

describe('a QSO being edited: why it isn’t confirmed', () => {
  const row = (more: Record<string, string>) => ({ id: 1, book: 1, fields: { CALL: 'K1ABC', QSO_DATE: '20261201', TIME_ON: '1200', BAND: '20m', MODE: 'CW', ...more }, created_ms: 0, updated_ms: 0 });
  it('each service with what to do; confirmed, only that', () => {
    Object.assign(LU.useLotwUsers.getInitialState(), { users: { K1ABC: null } });
    const t = text(<WhyNot row={row({})} onUploads={() => {}} />);
    expect(t).toMatch(/^Not confirmed /);
    expect(t).toContain('QSL card No card sent. Send one, then mark it sent. Mark it sent');
    expect(t).toContain('K1ABC isn’t in LoTW’s list of users');
    expect(text(<WhyNot row={row({ LOTW_QSL_RCVD: 'Y', LOTW_QSLRDATE: '20261205' })} onUploads={() => {}} />)).toBe('✓ Confirmed: LoTW 2026-12-05');
    expect(text(<WhyNot row={row({ EQSL_QSL_RCVD: 'Y' })} onUploads={() => {}} />)).toContain('Confirmed: eQSL; not by LoTW or a card, which most awards take');
  });
});

describe('a QSO’s recording', () => {
  it('its ▶ is there only when it was recorded', () => {
    const at = Date.UTC(2026, 11, 24, 12, 0);
    const recs = [{ id: 1, startedMs: at - 60_000, durationMs: 300_000, mime: '', label: '', size: 1, qsos: [{ call: 'K1ABC', qsoMs: at, atMs: at + 90_000 }] }];
    expect(renderToStaticMarkup(<PlayQso recs={recs} call="K1ABC" atMs={at} />)).toContain('Play the QSO with K1ABC');
    expect(renderToStaticMarkup(<PlayQso recs={recs} call="K1ABD" atMs={at} />)).toBe('');
    expect(renderToStaticMarkup(<PlayQso recs={recs} call="K1ABC" atMs={at + 3_600_000} />)).toBe('');
  });
});
