import { beforeEach, describe, expect, it } from 'vitest';
import * as L from './qsolog';

// (No DOM here: a minimal localStorage.)
const mem = new Map<string, string>();
(globalThis as { localStorage?: unknown }).localStorage ??= {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => void mem.set(k, v),
  removeItem: (k: string) => void mem.delete(k),
};

const q: L.Qso = {
  call: 'K1ABC',
  grid: 'FN42',
  mode: 'FT8',
  freqHz: 14_075_234,
  rptSent: '-12',
  rptRcvd: '-09',
  timeOn: Date.UTC(2026, 11, 10, 15, 30, 0),
  timeOff: Date.UTC(2026, 11, 10, 15, 31, 45),
  myCall: 'W9XYZ',
  myGrid: 'EN37',
  comment: 'Tnx',
};

describe('the QSO log', () => {
  it('the QSOs kept before there were logbooks: read once to move them, then gone', () => {
    localStorage.setItem('hl2trx.qsolog', JSON.stringify([q, { ...q, call: 'G4ABC' }, { nope: 1 }]));
    expect(L.loadOld().map((x) => x.call)).toEqual(['K1ABC', 'G4ABC']);
    L.clearOld();
    expect(L.loadOld()).toEqual([]);
  });

  it('a QSO as ADIF fields (FT4 as MFSK and its submode, nothing empty)', () => {
    expect(L.fields(q)).toEqual({
      CALL: 'K1ABC',
      GRIDSQUARE: 'FN42',
      MODE: 'FT8',
      RST_SENT: '-12',
      RST_RCVD: '-09',
      QSO_DATE: '20261210',
      TIME_ON: '153000',
      QSO_DATE_OFF: '20261210',
      TIME_OFF: '153145',
      FREQ: '14.075234',
      BAND: '20m',
      STATION_CALLSIGN: 'W9XYZ',
      MY_GRIDSQUARE: 'EN37',
      COMMENT: 'Tnx',
    });
    const f = L.fields({ ...q, mode: 'FT4', grid: '', comment: '' });
    expect([f.MODE, f.SUBMODE, 'GRIDSQUARE' in f, 'COMMENT' in f]).toEqual(['MFSK', 'FT4', false, false]);
  });

  it('writes ADIF as WSJT-X does (lengths in bytes, the band from the frequency)', () => {
    expect(L.adifRecord(q)).toBe(
      '<call:5>K1ABC <gridsquare:4>FN42 <mode:3>FT8 <rst_sent:3>-12 <rst_rcvd:3>-09 <qso_date:8>20261210 <time_on:6>153000 ' +
        '<qso_date_off:8>20261210 <time_off:6>153145 <band:3>20m <freq:9>14.075234 <station_callsign:5>W9XYZ <my_gridsquare:4>EN37 <comment:3>Tnx <eor>',
    );
    expect(L.adif([q, q]).split('<eor>').length).toBe(3);
    expect(L.adif([])).toMatch(/<eoh>/);
  });
});
