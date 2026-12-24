import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const kept = vi.hoisted(() => {
  const mem = new Map<string, string>();
  (globalThis as Record<string, unknown>).localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k) };
  return mem;
});
import * as Act from './activation';
import type { Fields, Worked } from './logfields';

const NOON = Date.UTC(2026, 11, 24, 12, 0);
const MIDNIGHT = Date.UTC(2026, 11, 25);
const act = (p: Partial<Act.Activation> = {}): Act.Activation => ({ ...Act.NONE, on: true, startedMs: NOON, ...p });
const park = { prog: 'pota' as const, ref: 'GB-0001' };
const summit = { prog: 'sota' as const, ref: 'G/LD-001' };
const area = { prog: 'wwff' as const, ref: 'GFF-0001' };
const at = (CALL: string, BAND = '20m', MODE = 'CW', o: Fields = {}): Fields => ({ CALL, BAND, MODE, QSO_DATE: '20261224', TIME_ON: '1200', MY_POTA_REF: 'GB-0001', MY_SOTA_REF: 'G/LD-001', MY_WWFF_REF: 'GFF-0001', ...o });

describe('the references typed', () => {
  it.each([
    ['us-0001', { pota: ['US-0001'], sota: '', wwff: '' }],
    [' US-0001, us-0002 ;US-0001', { pota: ['US-0001', 'US-0002'], sota: '', wwff: '' }],
    ['g/ld-001', { pota: [], sota: 'G/LD-001', wwff: '' }],
    ['GFF-0001 gb-12345 G/LD-001', { pota: ['GB-12345'], sota: 'G/LD-001', wwff: 'GFF-0001' }],
  ])('%s', (t, refs) => expect(Act.parseRefs(t)).toEqual({ refs }));
  it.each([['', /reference first/], ['Acadia', /ACADIA isn’t a reference/], ['US-01', /isn’t/], ['EU-005', /isn’t/], ['G/LD-001 G/LD-002', /One summit/], ['GFF-0001 GFF-0002', /One WWFF area/]])('%s: why not', (t, why) =>
    expect((Act.parseRefs(t) as { error: string }).error).toMatch(why),
  );
});

describe('beginning', () => {
  it('the same place on the same day goes on from what was worked; another place, or day, starts again', () => {
    const refs = { pota: ['GB-0001'], sota: '', wwff: '' };
    const a = Act.begin(Act.NONE, refs, NOON);
    expect(a).toEqual({ on: true, ...refs, startedMs: NOON });
    expect(Act.begin({ ...a, on: false }, refs, NOON + 3_600_000).startedMs).toBe(NOON);
    expect(Act.begin(a, { ...refs, pota: ['GB-0002'] }, NOON + 1).startedMs).toBe(NOON + 1);
    expect(Act.begin(a, refs, MIDNIGHT).startedMs).toBe(MIDNIGHT);
  });
  it('left on into another UTC day', () => {
    expect(Act.stale(act(), MIDNIGHT - 1)).toBe(false);
    expect(Act.stale(act(), MIDNIGHT)).toBe(true);
    expect(Act.stale(act({ on: false }), MIDNIGHT)).toBe(false);
  });
});

describe('a QSO logged while on', () => {
  const q = { CALL: 'K1ABC', QSO_DATE: '20261224', TIME_ON: '1201' };
  it('a park, several, a summit, an area, and all at once', () => {
    expect(Act.stamp(q, act({ pota: ['GB-0001'] }))).toEqual({ ...q, MY_POTA_REF: 'GB-0001', MY_SIG: 'POTA', MY_SIG_INFO: 'GB-0001' });
    expect(Act.stamp(q, act({ pota: ['GB-0001', 'GB-0002'] }))).toMatchObject({ MY_POTA_REF: 'GB-0001,GB-0002', MY_SIG: 'POTA', MY_SIG_INFO: 'GB-0001,GB-0002' });
    expect(Act.stamp(q, act({ sota: 'G/LD-001' }))).toEqual({ ...q, MY_SOTA_REF: 'G/LD-001', MY_SIG: 'SOTA', MY_SIG_INFO: 'G/LD-001' });
    expect(Act.stamp(q, act({ wwff: 'GFF-0001' }))).toEqual({ ...q, MY_WWFF_REF: 'GFF-0001', MY_SIG: 'WWFF', MY_SIG_INFO: 'GFF-0001' });
    expect(Act.stamp(q, act({ pota: ['GB-0001'], sota: 'G/LD-001', wwff: 'GFF-0001' }))).toMatchObject({ MY_POTA_REF: 'GB-0001', MY_SOTA_REF: 'G/LD-001', MY_WWFF_REF: 'GFF-0001', MY_SIG: 'POTA' });
  });
  it('over the logbook’s own, not over the operator’s', () => {
    const a = act({ pota: ['GB-0001'] });
    expect(Act.stamp({ ...q, MY_POTA_REF: 'GB-0009' }, a, { MY_POTA_REF: 'gb-0009' }).MY_POTA_REF).toBe('GB-0001');
    expect(Act.stamp({ ...q, MY_POTA_REF: 'GB-0005' }, a, { MY_POTA_REF: 'GB-0009' }).MY_POTA_REF).toBe('GB-0005');
    expect(Act.stamp({ ...q, MY_SIG: 'WCA', MY_SIG_INFO: 'G-00001' }, a)).toMatchObject({ MY_SIG: 'WCA', MY_SIG_INFO: 'G-00001', MY_POTA_REF: 'GB-0001' });
  });
  it('not when it’s off, nor one from before that day', () => {
    expect(Act.stamp(q, act({ on: false, pota: ['GB-0001'] }))).toBe(q);
    const old = { ...q, QSO_DATE: '20261223' };
    expect(Act.stamp(old, act({ pota: ['GB-0001'] }))).toBe(old);
    // (earlier the same day, put in late, is of it; and over midnight)
    expect(Act.stamp({ ...q, TIME_ON: '0900' }, act({ pota: ['GB-0001'] })).MY_POTA_REF).toBe('GB-0001');
    expect(Act.stamp({ ...q, QSO_DATE: '20261225', TIME_ON: '0001' }, act({ pota: ['GB-0001'] })).MY_POTA_REF).toBe('GB-0001');
  });
});

describe('the count towards a valid activation', () => {
  const tally = (rows: Fields[], m: Act.Mine, now = NOON) => {
    const { count, today, need, p2p } = Act.tally(rows, m, now);
    return { count, today, need, p2p };
  };
  it('POTA: a station once a band and mode, and once for each of its parks', () => {
    const rows = [at('K1ABC'), at('K1ABC'), at('K1ABC', '40m'), at('K1ABC', '20m', 'SSB', { SUBMODE: 'USB' }), at('K1ABC', '20m', 'SSB'), at('K1ABC', '20m', 'FT8'), at('K1ABC', '20m', 'MFSK', { SUBMODE: 'FT4' })];
    expect(tally(rows, park)).toEqual({ count: 5, today: 5, need: 10, p2p: 0 });
    expect(tally([at('W2XYZ', '20m', 'CW', { POTA_REF: 'US-0001,US-0002' }), at('W2XYZ'), at('W2XYZ', '20m', 'CW', { POTA_REF: 'US-0002' })], park)).toEqual({ count: 2, today: 2, need: 10, p2p: 2 });
  });
  it('SOTA: a station once, whatever it’s on, portable or not', () => {
    const rows = [at('K1ABC'), at('K1ABC', '40m'), at('K1ABC/P', '20m', 'SSB'), at('DL1AA', '20m', 'CW', { SOTA_REF: 'DM/BW-019' })];
    expect(tally(rows, summit)).toEqual({ count: 2, today: 2, need: 4, p2p: 1 });
  });
  it('WWFF: every day’s, a station again each band, mode and day', () => {
    const rows = [at('K1ABC'), at('K1ABC'), at('K1ABC', '40m'), at('K1ABC', '20m', 'CW', { QSO_DATE: '20261101' }), at('DL1AA', '20m', 'CW', { QSO_DATE: '20261101', WWFF_REF: 'DLFF-0001' })];
    expect(tally(rows, area)).toEqual({ count: 4, today: 2, need: 44, p2p: 0 });
  });
  it('the UTC midnight: the day’s count starts again, an area’s goes on', () => {
    const rows = [at('K1ABC', '20m', 'CW', { TIME_ON: '2359' }), at('K1ABC', '20m', 'CW', { QSO_DATE: '20261225', TIME_ON: '0000' })];
    expect([tally(rows, park, MIDNIGHT - 1).count, tally(rows, park, MIDNIGHT).count]).toEqual([1, 1]);
    expect([tally(rows, summit, MIDNIGHT - 1).count, tally(rows, summit, MIDNIGHT).count]).toEqual([1, 1]);
    expect(tally(rows, area, MIDNIGHT)).toMatchObject({ count: 2, today: 1 });
    expect(tally(rows.slice(0, 1), park, MIDNIGHT).count).toBe(0);
  });
  it('only what was made at the reference', () => {
    // (a park whose name is another's start isn't it)
    expect(tally([at('K1ABC', '20m', 'CW', { MY_POTA_REF: 'GB-00012' }), at('K1ABC', '20m', 'CW', { MY_POTA_REF: '' }), at('K1ABC', '20m', 'CW', { MY_POTA_REF: 'GB-0002, gb-0001' })], park).count).toBe(1);
    expect(tally([], park)).toEqual({ count: 0, today: 0, need: 10, p2p: 0 });
    expect(tally([{}, { MY_POTA_REF: 'GB-0001' }], park).count).toBe(0);
  });
  it('ten make a park', () => {
    expect(tally(Array.from({ length: 10 }, (_, i) => at(`K${i}ABC`)), park).count).toBe(Act.NEED.pota);
  });
});

describe('a dupe, by the programme’s rule', () => {
  const w = (o: Partial<Worked> = {}): Worked => ({ id: 1, book: 7, at: NOON + 1000, band: '20m', mode: 'CW', ...o });
  const now = NOON + 60_000;
  const dupe = (a: Partial<Act.Activation>, o: Partial<Worked>, band = '20m', mode = 'CW', theirs = '', t = now) => Act.dupe([w(o)], 7, act(a), band, mode, t, theirs) !== null;
  afterEach(() => Act.setParks(new Map()));
  it.each([
    ['a park: the band and mode again', { pota: ['GB-0001'] }, {}, '20m', 'CW', true],
    ['...another band', { pota: ['GB-0001'] }, {}, '40m', 'CW', false],
    ['...another mode', { pota: ['GB-0001'] }, {}, '20m', 'SSB', false],
    ['...FT4 after FT8', { pota: ['GB-0001'] }, { mode: 'FT8' }, '20m', 'FT4', false],
    ['...LSB after USB', { pota: ['GB-0001'] }, { mode: 'USB' }, '20m', 'LSB', true],
    ['...worked before it began', { pota: ['GB-0001'] }, { at: NOON - 1 }, '20m', 'CW', false],
    ['...in another logbook', { pota: ['GB-0001'] }, { book: 8 }, '20m', 'CW', false],
    ['a summit: the station again, on anything', { sota: 'G/LD-001' }, {}, '40m', 'SSB', true],
    ['a summit in a park: another band counts for the park', { sota: 'G/LD-001', pota: ['GB-0001'] }, {}, '40m', 'CW', false],
    ['an area: the band and mode again', { wwff: 'GFF-0001' }, {}, '20m', 'CW', true],
    ['...another band', { wwff: 'GFF-0001' }, {}, '40m', 'CW', false],
  ] as [string, Partial<Act.Activation>, Partial<Worked>, string, string, boolean][])('%s', (_, a, o, band, mode, want) => expect(dupe(a, o, band, mode)).toBe(want));
  it('not after the UTC midnight', () => {
    expect(dupe({ pota: ['GB-0001'] }, {}, '20m', 'CW', '', MIDNIGHT - 1)).toBe(true);
    expect(dupe({ pota: ['GB-0001'] }, {}, '20m', 'CW', '', MIDNIGHT)).toBe(false);
  });
  it('at a park it wasn’t at then: counts; the same park: not', () => {
    const a = { pota: ['GB-0001'] };
    expect(dupe(a, {}, '20m', 'CW', 'US-0001')).toBe(false);
    Act.setParks(new Map([[1, 'US-0001']]));
    expect(dupe(a, {}, '20m', 'CW', 'US-0001')).toBe(true);
    expect(dupe(a, {}, '20m', 'CW', 'us-0001, US-0002')).toBe(false);
    expect(dupe(a, {})).toBe(true);
    expect(dupe({ wwff: 'GFF-0001' }, {}, '20m', 'CW', 'US-0009')).toBe(true);
  });
});

describe('this station’s spot for POTA', () => {
  const a = act({ pota: ['GB-0001', 'GB-0002'] });
  it('as POTA takes it', () => {
    expect(Act.selfSpot(a, 'm0abc', 14_285_040, 'USB', ` ${Act.spotComment(a)} `)).toEqual({ spot: { activator: 'M0ABC', spotter: 'M0ABC', frequency: '14285', reference: 'GB-0001', mode: 'SSB', comments: '2-fer: GB-0001 GB-0002' } });
    expect(Act.selfSpot(act({ pota: ['GB-0001'] }), 'M0ABC', 7_031_500, 'CW', '')).toMatchObject({ spot: { frequency: '7031.5', mode: 'CW', comments: '' } });
    expect(Act.spotComment(act({ pota: ['GB-0001'] }))).toBe('');
  });
  it('none without a park, a callsign, a band or a mode', () => {
    for (const [x, call, hz, mode] of [[act({ sota: 'G/LD-001' }), 'M0ABC', 14e6, 'CW'], [a, ' ', 14.1e6, 'CW'], [a, 'M0ABC', 0, 'CW'], [a, 'M0ABC', 15e6, 'CW'], [a, 'M0ABC', 14.1e6, '']] as [Act.Activation, string, number, string][])
      expect(Act.selfSpot(x, call, hz, mode, '')).toHaveProperty('error');
  });
});

describe('kept', () => {
  beforeEach(() => kept.clear());
  it('and checked when read', () => {
    const a = act({ pota: ['GB-0001'], sota: 'G/LD-001' });
    Act.save(a);
    expect(Act.load()).toEqual(a);
    for (const bad of ['', 'null', '[]', '5', '{"on":true}', '{"on":true,"pota":["<b>"]}', '{"on":true,"pota":"GB-0001"}', 'x{']) {
      kept.set('hl2trx.activation', bad);
      expect(Act.load()).toEqual(Act.NONE);
    }
  });
});
