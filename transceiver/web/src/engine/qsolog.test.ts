import { beforeEach, describe, expect, it } from 'vitest';
import * as L from './qsolog';

// (No DOM here: a minimal localStorage.)
const mem = new Map<string, string>();
(globalThis as { localStorage?: unknown }).localStorage ??= {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => void mem.set(k, v),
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
  beforeEach(() => L.save([]));

  it('keeps what is logged', () => {
    expect(L.load()).toEqual([]);
    L.add(q);
    L.add({ ...q, call: 'G4ABC' });
    expect(L.load().map((x) => x.call)).toEqual(['K1ABC', 'G4ABC']);
    L.save([]);
    expect(L.load()).toEqual([]);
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
