import { describe, expect, it } from 'vitest';
import type { FtDecode } from './decoders/ft';
import { heardWspr, track } from './ftqsos';
import type { WsprDecode } from './decoders/wspr';

let id = 0;
const T = Date.UTC(2026, 11, 11, 18, 0, 0);
const dec = (s: number, message: string, snr = -10, freq = 1000, dialHz = 14_074_000): FtDecode => ({ id: ++id, periodMs: T + s * 1000, mode: 'ft8', snr, dt: 0.1, freq, dialHz, message, lowConfidence: false, ap: 0 });

describe('the QSOs heard', () => {
  it('follows a QSO from the call to the 73, and who of the two was heard', () => {
    const d = [
      dec(0, 'CQ K1ABC FN42', -5, 1200),
      dec(15, 'K1ABC W9XYZ EN37', -12, 1210),
      dec(30, 'W9XYZ K1ABC -12', -4, 1200),
      dec(45, 'K1ABC W9XYZ R-05', -11, 1210),
    ];
    let r = track(d, T + 60_000, 5 * 60_000);
    expect(r.qsos).toHaveLength(1);
    expect(r.qsos[0]).toMatchObject({ a: 'W9XYZ', b: 'K1ABC', heardA: true, heardB: true, stage: 'roger', firstMs: T + 15_000, lastMs: T + 45_000, count: 3, last: 'K1ABC W9XYZ R-05' });
    r = track([...d, dec(60, 'W9XYZ K1ABC RR73', -4), dec(75, 'K1ABC W9XYZ 73', -11)], T + 90_000, 5 * 60_000);
    expect(r.qsos[0]!.stage).toBe('done');
    // the stations heard: newest first, with their grids, SNRs and counts
    expect(r.heard.map((h) => [h.call, h.grid, h.snr, h.best, h.count])).toEqual([
      ['W9XYZ', 'EN37', -11, -11, 3],
      ['K1ABC', 'FN42', -4, -4, 3],
    ]);
  });

  it('marks the end not heard, keeps bands and pairs apart, and starts again after a finished one', () => {
    const r = track(
      [
        // only one end heard (the other too weak here)
        dec(0, 'DL1ABC G4XYZ IO91', -15),
        dec(30, 'DL1ABC G4XYZ RR73', -14),
        // the same two on another band: another QSO
        dec(0, 'DL1ABC G4XYZ -03', -9, 900, 7_074_000),
        // a fox's two at once
        dec(15, 'K1ABC RR73; W9XYZ <KH1/KH7Z> -08', 2, 600),
      ],
      T + 45_000,
      5 * 60_000,
    );
    const by = (a: string, b: string, dial = 14_074_000) => r.qsos.find((q) => q.a === a && q.b === b && q.dialHz === dial);
    expect(by('G4XYZ', 'DL1ABC')).toMatchObject({ heardA: true, heardB: false, stage: 'ending' });
    expect(by('G4XYZ', 'DL1ABC', 7_074_000)).toMatchObject({ stage: 'report' });
    expect(by('KH1/KH7Z', 'K1ABC')).toMatchObject({ stage: 'ending' });
    expect(by('KH1/KH7Z', 'W9XYZ')).toMatchObject({ stage: 'report' });
    expect(r.qsos).toHaveLength(4);
    // done, quiet over 2 min, then the same two again: two QSOs
    const again = track([dec(0, 'K1ABC W9XYZ 73'), dec(200, 'K1ABC W9XYZ EN37')], T + 210_000, 10 * 60_000);
    expect(again.qsos.map((q) => q.stage)).toEqual(['calling', 'done']);
  });

  it('keeps to the span: a QSO quiet before it gone, one going on in it from its start', () => {
    const d = [dec(0, 'K1ABC W9XYZ EN37'), dec(15, 'W9XYZ K1ABC -10'), dec(100, 'SP1ABC OK1XYZ JN79'), dec(400, 'SP1ABC OK1XYZ R-07')];
    const r = track(d, T + 420_000, 5 * 60_000);
    // K1ABC/W9XYZ last heard at 15 s: over 5 min ago
    expect(r.qsos.map((q) => q.a)).toEqual(['OK1XYZ']);
    // its start (100 s) before the span (120 s on), still its start
    expect(r.qsos[0]).toMatchObject({ firstMs: T + 100_000, stage: 'roger' });
    // heard: only who sent in the span
    expect(r.heard.map((h) => h.call)).toEqual(['OK1XYZ']);
    expect(track([], T, 60_000)).toEqual({ qsos: [], heard: [] });
  });

  it('names each QSO’s mode: FT’s own, and those put in its shape', () => {
    const d = [{ mode: 'ft2' as const }, { js8: true as const }, { jtty: true as const }, { rtty: true as const }, { psk: true as const }].map((m, i) => ({ ...dec(0, `G4XYZ OK${i}ABC -05`), ...m }));
    expect(track(d, T, 60_000).qsos.map((q) => `${q.a} ${q.mode}`).sort()).toEqual(['OK0ABC FT2', 'OK1ABC JS8', 'OK2ABC JTTY', 'OK3ABC RTTY', 'OK4ABC PSK']);
  });

  it('lists the WSPR stations heard: the newest spot of each, the best SNR, no unknown hashes', () => {
    const w = (s: number, call: string, grid: string, snr: number, dbm = 37): WsprDecode => ({ id: ++id, periodMs: T + s * 1000, snr, dt: 0.5, freqMhz: 14.0971, drift: 0, dialHz: 14_095_600, message: `${call} ${grid} ${dbm}`, call, grid, dbm });
    const h = heardWspr([w(0, 'G4XYZ', 'IO91', -20), w(120, 'K1ABC', 'FN42', -25, 23), w(240, 'G4XYZ', 'IO91', -14), w(240, '<...>', '', -10), w(240, '<PJ4/K1ABC>', '', -18)], T + 300_000, 30 * 60_000);
    expect(h.map((x) => [x.call, x.grid, x.snr, x.best, x.count, x.dbm])).toEqual([
      ['G4XYZ', 'IO91', -14, -14, 2, 37],
      ['PJ4/K1ABC', '', -18, -18, 1, 37],
      ['K1ABC', 'FN42', -25, -25, 1, 23],
    ]);
    expect(Math.round(h[0]!.freq)).toBe(1500);
    // outside the span: gone
    expect(heardWspr([w(0, 'G4XYZ', 'IO91', -20)], T + 40 * 60_000, 30 * 60_000)).toEqual([]);
  });
});
