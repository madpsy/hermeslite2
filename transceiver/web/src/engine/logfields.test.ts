import { describe, expect, it } from 'vitest';
import * as LF from './logfields';

const CALLS = ['DL1ABC', 'G4ABC', 'G4ABD', 'G4AB', 'GM4ABC', 'K1ABC', 'K1XYZ', 'W1AW', 'G4ABC/P'].sort();

function index(rows: [number, number, string, number, string, string][]): LF.Index {
  return {
    version: 1,
    id: rows.map((r) => r[0]),
    book: rows.map((r) => r[1]),
    call: rows.map((r) => r[2]),
    at: rows.map((r) => r[3]),
    band: rows.map((r) => r[4]),
    mode: rows.map((r) => r[5]),
    grid: rows.map(() => ''),
  };
}

const by = (rule: LF.DupeRule, hours = 0, at = 0): LF.Dupes => ({ rule, hours, at });

describe('recall as a call is typed', () => {
  it('check partial: anywhere in the call, exact first, then those starting with it; ? for any character', () => {
    expect(LF.partial(CALLS, 'g')).toEqual([]);
    expect(LF.partial(CALLS, 'G4AB')).toEqual(['G4AB', 'G4ABC', 'G4ABC/P', 'G4ABD', 'GM4ABC'].filter((c) => c.includes('G4AB')));
    expect(LF.partial(CALLS, 'abc')).toEqual(['DL1ABC', 'G4ABC', 'G4ABC/P', 'GM4ABC', 'K1ABC']);
    expect(LF.partial(CALLS, 'G?ABC')).toEqual(['G4ABC', 'G4ABC/P']);
    expect(LF.partial(CALLS, '4AB')[0]).toBe('G4AB');
    expect(LF.partial(CALLS, 'ABC', 2)).toHaveLength(2);
  });

  it('N+1: one character changed, added or left out', () => {
    expect(LF.oneOff('G4ABC', 'G4ABD')).toBe(true);
    expect(LF.oneOff('G4ABC', 'G4AB')).toBe(true);
    expect(LF.oneOff('G4ABC', 'GM4ABC')).toBe(true);
    expect(LF.oneOff('G4ABC', 'G4ABC')).toBe(false);
    expect(LF.oneOff('G4ABC', 'G4XYC')).toBe(false);
    expect(LF.nPlusOne(CALLS, 'G4ABC')).toEqual(['G4AB', 'G4ABD', 'GM4ABC']);
    expect(LF.nPlusOne(CALLS, 'G4')).toEqual([]);
  });

  it('worked before, and dupes by the logbook rule (mode as CW, phone or data)', () => {
    const lu = LF.lookupOf(
      index([
        [1, 10, 'G4ABC', 1000, '20m', 'CW'],
        [2, 10, 'G4ABC', 3000, '40m', 'USB'],
        [3, 20, 'G4ABC', 2000, '20m', 'FT8'],
        [4, 10, 'K1ABC', 4000, '20m', 'CW'],
      ]),
    );
    const w = LF.workedOf(lu, 'g4abc');
    expect(w.map((x) => x.id)).toEqual([2, 3, 1]);
    expect(LF.dupeOf(w, 10, '20m', 'CW', by('none'))).toBeNull();
    expect(LF.dupeOf(w, 10, '20m', 'CW', by('band-mode'))?.id).toBe(1);
    expect(LF.dupeOf(w, 10, '20m', 'RTTY', by('band-mode'))).toBeNull();
    expect(LF.dupeOf(w, 10, '40m', 'LSB', by('band-mode'))?.id).toBe(2);
    expect(LF.dupeOf(w, 10, '20m', 'RTTY', by('band'))?.id).toBe(1);
    expect(LF.dupeOf(w, 10, '15m', 'CW', by('once'))).not.toBeNull();
    expect(LF.dupeOf(w, 30, '20m', 'CW', by('once'))).toBeNull();
    // the QSO being edited isn't its own dupe
    expect(LF.dupeOf(w, 10, '20m', 'CW', by('band-mode'), 1)).toBeNull();
    expect(LF.nextSerial(lu.idx, 10)).toBe(4);
    expect(LF.exchangeSent('599 #', 7)).toBe('599 007');
    expect(LF.exchangeSent('14', 7)).toBe('14');
  });
});

describe('modes, bands, times', () => {
  it('ADIF modes and the reports a mode takes', () => {
    expect(LF.modeFields('ft4')).toEqual({ MODE: 'MFSK', SUBMODE: 'FT4' });
    expect(LF.modeFields('USB')).toEqual({ MODE: 'SSB', SUBMODE: 'USB' });
    expect(LF.modeFields('CW')).toEqual({ MODE: 'CW', SUBMODE: '' });
    expect(LF.modeOf({ MODE: 'MFSK', SUBMODE: 'FT4' })).toBe('FT4');
    expect([LF.defaultRst('USB'), LF.defaultRst('CW'), LF.defaultRst('RTTY'), LF.defaultRst('FT8'), LF.defaultRst('')]).toEqual(['59', '599', '599', '', '']);
    expect([LF.reportSent('USB', '579'), LF.reportSent('CW', '579'), LF.reportSent('CW', ''), LF.reportSent('FT8', '579'), LF.reportSent('CW', 'x')]).toEqual(['57', '579', '599', '', '599']);
    expect([LF.bandOf(14_025_000), LF.bandOf(50_313_000), LF.bandOf(13_000_000)]).toEqual(['20m', '6m', '']);
  });

  it('times as typed', () => {
    const now = Date.UTC(2026, 11, 11, 13, 50, 0);
    expect(LF.typedTime('2026-12-10 08:05', now)).toBe(Date.UTC(2026, 11, 10, 8, 5));
    expect(LF.typedTime('20261210 0805', now)).toBe(Date.UTC(2026, 11, 10, 8, 5));
    expect(LF.typedTime('13:45', now)).toBe(Date.UTC(2026, 11, 11, 13, 45));
    expect(LF.typedTime('1345:30', now)).toBe(Date.UTC(2026, 11, 11, 13, 45, 30));
    // later than now: yesterday's
    expect(LF.typedTime('23:10', now)).toBe(Date.UTC(2026, 11, 10, 23, 10));
    for (const bad of ['', 'soon', '25:00', '2026-13-01 10:00']) expect(LF.typedTime(bad, now)).toBeNaN();
    expect(LF.fromAdif('20261211', '1345')).toBe(Date.UTC(2026, 11, 11, 13, 45));
    expect(LF.adifTime(Date.UTC(2026, 0, 2, 3, 4, 5))).toEqual({ date: '20260102', time: '030405' });
  });
});

describe('an entry as a QSO', () => {
  const now = Date.UTC(2026, 11, 11, 13, 50, 7);
  const c: LF.Context = { now, radioHz: 14_025_000, radioMode: 'CW', myCall: 'M9PSY', myGrid: 'IO75', bookCall: '', bookGrid: '', exch: '', serial: 1 };

  it("the logbook's own references on each new QSO, unless it gives its own; not on one edited", () => {
    const refs = { ...c, myRefs: { MY_POTA_REF: 'gb-0001 , gb-0002', MY_SIG: 'Castles', MY_SIG_INFO: 'Ab-12', MY_SOTA_REF: ' ' } };
    const r = LF.qsoFields({ ...LF.EMPTY_DRAFT, f: { CALL: 'G4ABC', MY_SIG_INFO: 'X-1' } }, refs);
    expect('fields' in r && [r.fields.MY_POTA_REF, r.fields.MY_SIG, r.fields.MY_SIG_INFO, r.fields.MY_SOTA_REF]).toEqual(['GB-0001,GB-0002', undefined, 'X-1', undefined]);
    const e = LF.qsoFields({ ...LF.EMPTY_DRAFT, editing: { id: 1, book: 1 }, f: { CALL: 'G4ABC', QSO_DATE: '20261210', TIME_ON: '1000' } } as LF.Draft, refs);
    expect('fields' in e && e.fields.MY_POTA_REF).toBeUndefined();
  });

  it('the radio frequency and mode, the time now, the reports by default, the session station', () => {
    const r = LF.qsoFields({ ...LF.EMPTY_DRAFT, f: { CALL: ' g4abc ', NAME: 'Joe', COMMENT: '' } }, c);
    expect(r).toEqual({
      fields: {
        CALL: 'G4ABC',
        NAME: 'Joe',
        MODE: 'CW',
        FREQ: '14.025000',
        BAND: '20m',
        QSO_DATE: '20261211',
        TIME_ON: '135007',
        QSO_DATE_OFF: '20261211',
        TIME_OFF: '135007',
        RST_SENT: '599',
        RST_RCVD: '599',
        STATION_CALLSIGN: 'M9PSY',
        MY_GRIDSQUARE: 'IO75',
      },
    });
  });

  it("the typed mode, frequency and time win; the session's callsign (the server refuses another logbook's); the heard report", () => {
    const r = LF.qsoFields({ ...LF.EMPTY_DRAFT, f: { CALL: 'K1ABC' }, mode: 'USB', freqHz: 7_150_000, when: '13:00' }, { ...c, bookCall: 'GM9PSY', heardRst: '579' });
    if (!('fields' in r)) throw new Error(r.error);
    expect([r.fields.MODE, r.fields.SUBMODE, r.fields.BAND, r.fields.TIME_ON, r.fields.TIME_OFF, r.fields.RST_SENT, r.fields.RST_RCVD]).toEqual(['SSB', 'USB', '40m', '130000', '130000', '57', '59']);
    expect(r.fields.STATION_CALLSIGN).toBe('M9PSY');
    expect('MY_GRIDSQUARE' in r.fields).toBe(true);
  });

  it('not a QSO with oneself', () => {
    const r = LF.qsoFields({ ...LF.EMPTY_DRAFT, f: { CALL: 'm9psy' } }, c);
    expect('error' in r && r.error).toContain('own callsign');
    const r2 = LF.qsoFields({ ...LF.EMPTY_DRAFT, f: { CALL: 'GM9PSY' } }, { ...c, myCall: '', bookCall: 'GM9PSY' });
    expect('error' in r2).toBe(true);
    expect('fields' in LF.qsoFields({ ...LF.EMPTY_DRAFT, f: { CALL: 'M9PSY/P' } }, c)).toBe(true);
  });

  it('a serial contest: the serial as a number too, and the one received', () => {
    const r = LF.qsoFields({ ...LF.EMPTY_DRAFT, f: { CALL: 'K1ABC', STX_STRING: '012', SRX_STRING: '599 044' } }, { ...c, exch: '#', serial: 12 });
    if (!('fields' in r)) throw new Error(r.error);
    expect([r.fields.STX, r.fields.SRX]).toEqual(['12', '44']);
  });

  it('refused: no call, not a call, not a time', () => {
    expect(LF.qsoFields({ ...LF.EMPTY_DRAFT, f: {} }, c)).toEqual({ error: 'a call first' });
    expect('error' in LF.qsoFields({ ...LF.EMPTY_DRAFT, f: { CALL: 'HELLO' } }, c)).toBe(true);
    expect('error' in LF.qsoFields({ ...LF.EMPTY_DRAFT, f: { CALL: 'K1ABC' }, when: 'soon' }, c)).toBe(true);
  });

  it('an edited QSO keeps every field, its frequency without the radio, how long it was', () => {
    const f = {
      CALL: 'G4ABC',
      QSO_DATE: '20261201',
      TIME_ON: '120000',
      QSO_DATE_OFF: '20261201',
      TIME_OFF: '120130',
      MODE: 'MFSK',
      SUBMODE: 'FT4',
      FREQ: '14.080000',
      BAND: '20m',
      APP_X_Y: '1',
      RST_SENT: '-10',
    };
    const d = LF.draftOf(5, 10, f);
    expect([d.mode, d.freqHz, d.when, d.editing]).toEqual(['FT4', 14_080_000, '2026-12-01 12:00:00', { id: 5, book: 10 }]);
    const r = LF.qsoFields({ ...d, when: '2026-12-01 12:10:00', f: { ...d.f, NAME: 'Joe' } }, c);
    if (!('fields' in r)) throw new Error(r.error);
    expect(r.fields).toMatchObject({ APP_X_Y: '1', NAME: 'Joe', FREQ: '14.080000', MODE: 'MFSK', SUBMODE: 'FT4', TIME_ON: '121000', TIME_OFF: '121130', RST_SENT: '-10' });
    expect('STATION_CALLSIGN' in r.fields).toBe(false);
    // a QSO without a frequency (an import): none is made up from the radio
    const g = LF.qsoFields(LF.draftOf(6, 10, { CALL: 'G4ABC', QSO_DATE: '20261201', TIME_ON: '1200', BAND: '40m', MODE: 'CW' }), c);
    if (!('fields' in g)) throw new Error(g.error);
    expect(['FREQ' in g.fields, g.fields.BAND]).toEqual([false, '40m']);
  });
});

describe('a contest logbook at a glance', () => {
  it('its rate and its QSOs by band', () => {
    const now = 10_000_000;
    const idx = index([
      [1, 10, 'A1A', now - 5 * 60_000, '20m', 'CW'],
      [2, 10, 'B1B', now - 30 * 60_000, '40m', 'CW'],
      [3, 10, 'C1C', now - 2 * 3_600_000, '20m', 'CW'],
      [4, 20, 'D1D', now - 60_000, '20m', 'CW'],
      [5, 10, 'E1E', now - 60_000, '', 'CW'],
    ]);
    expect(LF.rates(idx, 10, now)).toEqual({ last10: 2, last60: 3 });
    expect(LF.bandCounts(idx, 10)).toEqual([
      ['40m', 1],
      ['20m', 2],
      ['?', 1],
    ]);
  });
});

describe('dupes with the data modes apart, and within a time', () => {
  it('a mode’s kind: PSK of any speed one, the rest by their names', () => {
    expect(['PSK63', 'PSK31', 'QPSK31', 'PSK', 'RTTY', 'FT8', 'FT4', 'cw', 'USB', 'MFSK16', 'OLIVIA 8/250', 'JT65B', 'FST4W'].map(LF.modeKind)).toEqual(['PSK', 'PSK', 'PSK', 'PSK', 'RTTY', 'FT8', 'FT4', 'CW', 'PH', 'MFSK', 'OLIVIA', 'JT65', 'FST4W']);
  });
  const w = LF.workedOf(LF.lookupOf(index([[1, 10, 'G4ABC', 1000, '80m', 'RTTY']])), 'G4ABC');
  it('once on RTTY and once on PSK63 a band', () => {
    expect(LF.dupeOf(w, 10, '80m', 'PSK63', by('band-mode'))?.id).toBe(1);
    expect(LF.dupeOf(w, 10, '80m', 'PSK63', by('band-each'))).toBeNull();
    expect(LF.dupeOf(w, 10, '80m', 'RTTY', by('band-each'))?.id).toBe(1);
    expect(LF.dupeOf(w, 10, '40m', 'RTTY', by('band-each'))).toBeNull();
    expect(LF.markOf(w, 10, '80m', 'PSK63', by('band-each'))).toBe('book');
    expect(LF.markOf(w, 10, '80m', 'RTTY', by('band-each'))).toBe('dupe');
  });
  it('only within the hours chosen, either way of the QSO’s time; then worked before', () => {
    const h = 3_600_000;
    expect(LF.dupeOf(w, 10, '80m', 'RTTY', by('band', 3, 1000 + 3 * h))?.id).toBe(1);
    expect(LF.dupeOf(w, 10, '80m', 'RTTY', by('band', 3, 1001 + 3 * h))).toBeNull();
    expect(LF.dupeOf(w, 10, '80m', 'RTTY', by('band', 3, 1000 - 4 * h))).toBeNull();
    expect(LF.markOf(w, 10, '80m', 'RTTY', by('band', 3, 1000 + 9 * h))).toBe('b4');
  });
});

describe('decoded calls against the logbook, and Super Check Partial', () => {
  it('marks: dupe, worked before on the band and mode, in the logbook, elsewhere', () => {
    const lu = LF.lookupOf(
      index([
        [1, 10, 'G4ABC', 1000, '20m', 'FT8'],
        [2, 20, 'K1ABC', 1000, '20m', 'CW'],
      ]),
    );
    const w = (c: string) => LF.workedOf(lu, c);
    expect(LF.markOf(w('G4ABC'), 10, '20m', 'FT4', by('band-mode'))).toBe('dupe');
    expect(LF.markOf(w('G4ABC'), 10, '20m', 'FT4', by('none'))).toBe('b4');
    expect(LF.markOf(w('G4ABC'), 10, '40m', 'FT8', by('none'))).toBe('book');
    expect(LF.markOf(w('G4ABC'), 10, '20m', 'CW', by('none'))).toBe('book');
    expect(LF.markOf(w('K1ABC'), 10, '20m', 'CW', by('band-mode'))).toBe('other');
    expect(LF.markOf(w('W1AW'), 10, '20m', 'CW', by('band-mode'))).toBeNull();
  });

  it("check partial and N+1: the logs' calls first, then the list's not in them", () => {
    const scp = ['G4ABC', 'G4ABD', 'GW4ABC', 'K1ABC'];
    expect(LF.partialBoth(['DL1ABC', 'G4ABC'], scp, 'ABC')).toEqual([
      { call: 'DL1ABC', scp: false },
      { call: 'G4ABC', scp: false },
      { call: 'GW4ABC', scp: true },
      { call: 'K1ABC', scp: true },
    ]);
    expect(LF.nPlusOneBoth(['G4ABE'], scp, 'G4ABC')).toEqual([
      { call: 'G4ABE', scp: false },
      { call: 'G4ABD', scp: true },
      { call: 'GW4ABC', scp: true },
    ]);
  });
});

describe('QRZ.com into a QSO', () => {
  const rec = { call: 'MM3NDH', fname: 'NATHAN', name: 'HIGGINS', addr2: 'Dalgety Bay', grid: 'IO86ha', country: 'Scotland', dxcc: '279' };
  it('into empty fields only; a longer grid that agrees; names in capitals made readable', () => {
    expect(LF.qrzInto({ CALL: 'MM3NDH' }, rec)).toEqual({ CALL: 'MM3NDH', NAME: 'Nathan Higgins', QTH: 'Dalgety Bay', GRIDSQUARE: 'IO86ha', COUNTRY: 'Scotland', DXCC: '279' });
    const f = LF.qrzInto({ CALL: 'MM3NDH', NAME: 'Nat', GRIDSQUARE: 'IO86' }, rec);
    expect([f.NAME, f.GRIDSQUARE]).toEqual(['Nat', 'IO86ha']);
    expect(LF.qrzInto({ CALL: 'MM3NDH', GRIDSQUARE: 'IO75' }, rec).GRIDSQUARE).toBe('IO75');
    expect(LF.qrzInto({ CALL: 'X' }, { fname: 'Mary-Jo', name: "O'Neil" }).NAME).toBe("Mary-Jo O'Neil");
    expect(LF.qrzInto({ CALL: 'X' }, { fname: 'JEAN-LUC' }).NAME).toBe('Jean-Luc');
  });
  it('a call whole enough to look up', () => {
    expect(['G4ABC', 'MM3NDH', 'G4ABC/P', 'K1A', 'VP2E/W1AW'].map(LF.lookupable)).toEqual([true, true, true, true, true]);
    expect(['G4', 'G4A1', 'ABC', '', 'G'].map(LF.lookupable)).toEqual([false, false, false, false, false]);
  });
});

describe('PSK in the log', () => {
  it('ADIF’s MODE PSK, the submode which of them', () => {
    for (const m of ['PSK31', 'PSK63', 'QPSK31']) {
      expect(LF.modeFields(m)).toEqual({ MODE: 'PSK', SUBMODE: m });
      expect(LF.modeOf(LF.modeFields(m))).toBe(m);
      expect(LF.MODES).toContain(m);
    }
  });
});
