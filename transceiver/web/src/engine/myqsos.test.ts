import { describe, expect, it } from 'vitest';
import type { FtDecode } from './decoders/ft';
import type { Qso } from './ftqsos';
import { chosen, current, gridOf, logged, type InHand } from './myqsos';

const T0 = Date.UTC(2026, 11, 11, 12, 0, 0);
let id = 0;
const dec = (s: number, message: string, snr = -12, freq = 1200): FtDecode => ({ id: ++id, periodMs: T0 + s * 1000, mode: 'ft8', snr, dt: 0.1, freq, dialHz: 14_074_000, message, lowConfidence: false, ap: 0 });
const hand = (p: Partial<InHand>): InHand => ({ call: 'K1ABC', grid: '', progress: 'REPLYING', dialHz: 14_074_000, txFreq: 1500, startMs: T0, rptSent: '', rptRcvd: '', ...p });

describe('my QSO in hand', () => {
  it('as a QSO: me first, them second, what they sent me since it started heard', () => {
    const d = [dec(-60, 'MM3NDH K1ABC FN42'), dec(15, 'CQ K1ABC FN42'), dec(30, 'MM3NDH K1ABC -08', -7, 1210), dec(45, 'G4XYZ K1ABC -10'), dec(60, 'MM3NDH W1AW R-10')];
    const q = current(hand({ grid: 'FN42', progress: 'ROGER_REPORT', rptSent: '-07', rptRcvd: '-08' }), 'mm3ndh', 'IO85', d, T0 + 75_000);
    expect(q).toMatchObject({ a: 'MM3NDH', b: 'K1ABC', heardA: true, heardB: true, stage: 'roger', count: 1, last: 'MM3NDH K1ABC -08', snr: -7, freq: 1210, gridA: 'IO85', gridB: 'FN42', mine: 'now', firstMs: T0, lastMs: T0 + 30_000 });
  });

  it('calling, nothing back yet: not heard, its reports or "Calling" as its last, the Tx frequency', () => {
    const q = current(hand({ startMs: null }), 'MM3NDH', 'IO85', [dec(-700, 'MM3NDH K1ABC FN42')], T0);
    expect(q).toMatchObject({ heardB: false, stage: 'calling', count: 0, last: 'Calling', freq: 1500, firstMs: T0, lastMs: T0 });
    expect(Number.isNaN(q.snr)).toBe(true);
    expect(current(hand({ progress: 'SIGNOFF', rptSent: '-03' }), 'MM3NDH', '', [], T0).last).toBe('sent -03');
    expect(current(hand({ progress: 'SIGNOFF' }), 'MM3NDH', '', [], T0).stage).toBe('ending');
  });
});

describe('my logged QSOs', () => {
  const row = (id: number, f: Record<string, string>) => ({ id, fields: f });
  const rows = [
    row(1, { CALL: 'K1ABC', MODE: 'FT8', QSO_DATE: '20261211', TIME_ON: '115500', TIME_OFF: '115700', FREQ: '14.075500', RST_SENT: '-07', RST_RCVD: '-12', GRIDSQUARE: 'FN42ab' }),
    row(2, { CALL: 'JA1XYZ', MODE: 'MFSK', SUBMODE: 'FT4', QSO_DATE: '20261211', TIME_ON: '1158', FREQ: '14.081', STATION_CALLSIGN: 'GM9PSY', MY_GRIDSQUARE: 'IO86' }),
    row(3, { CALL: 'W1AW', MODE: 'SSB', QSO_DATE: '20261211', TIME_ON: '1159' }),
    row(4, { CALL: 'VK2AA', MODE: 'FT8', QSO_DATE: '20261211', TIME_ON: '1000' }),
    row(5, { CALL: 'ZL1AA', MODE: 'FT8', QSO_DATE: 'x', TIME_ON: '1000' }),
  ];

  it('the FT8 and FT4 ones begun in the span, newest first, as finished QSOs', () => {
    const q = logged(rows, 'mm3ndh', 'IO85', T0, 30 * 60_000);
    expect(q.map((x) => x.b)).toEqual(['JA1XYZ', 'K1ABC']);
    expect(q[1]).toMatchObject({ key: 'log|1', a: 'MM3NDH', dialHz: 14_075_500, stage: 'done', snr: -7, last: 'Logged · sent -07 · rcvd -12', firstMs: T0 - 300_000, lastMs: T0 - 180_000, gridA: 'IO85', gridB: 'FN42ab', mine: 'before' });
    expect(q[0]).toMatchObject({ a: 'GM9PSY', gridA: 'IO86', gridB: '', last: 'Logged', firstMs: T0 - 120_000, lastMs: T0 - 120_000 });
    expect(Number.isNaN(q[0]!.snr)).toBe(true);
    expect(logged(rows, 'MM3NDH', '', T0, 3 * 3600_000).map((x) => x.b)).toEqual(['JA1XYZ', 'K1ABC', 'VK2AA']);
  });
});

describe('whose QSOs', () => {
  const q = (b: string, mine: Qso['mine'], firstMs: number, stage: Qso['stage'] = 'done') => ({ key: `${mine}|${b}`, b, mine, firstMs, stage }) as Qso;
  const tracked = [q('X', undefined, 0)];
  const now = [q('K1ABC', 'now', T0, 'roger')];
  const before = [q('K1ABC', 'before', T0 + 30_000), q('JA1XYZ', 'before', T0 - 600_000), q('K1ABC', 'before', T0 - 3600_000)];

  it('everyone’s, mine now, mine earlier, or both: the one in hand not twice', () => {
    expect(chosen('all', tracked, now, before)).toBe(tracked);
    expect(chosen('now', tracked, now, before)).toBe(now);
    expect(chosen('before', tracked, now, before)).toBe(before);
    expect(chosen('both', tracked, now, before).map((x) => x.key + x.firstMs)).toEqual([`now|K1ABC${T0}`, `before|JA1XYZ${T0 - 600_000}`, `before|K1ABC${T0 - 3600_000}`]);
  });

  it('their grid as heard or logged, else QRZ.com’s', () => {
    const qrz = (c: string) => ({ K1ABC: 'FN42ab' })[c];
    expect(gridOf({ b: 'K1ABC', gridB: 'FN42' } as Qso, qrz)).toBe('FN42');
    expect(gridOf({ b: 'K1ABC', gridB: '' } as Qso, qrz)).toBe('FN42ab');
    expect(gridOf({ b: 'W1AW' } as Qso, qrz)).toBe('');
  });
});
