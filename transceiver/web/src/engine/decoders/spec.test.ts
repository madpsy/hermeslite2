import { describe, expect, it } from 'vitest';
import { clean, codecFor, ftSpec, label, onDial, RTTY_DEFAULT, SSTV_DEFAULT, specFor } from './spec';
import * as D from './spec';

describe('decoder specs', () => {
  it('are cleaned as they are loaded', () => {
    expect(clean({ kind: 'ft', opts: { mode: 'ft4', depth: 9 }, lossless: false, shown: true, win: { x: 1, y: 2, w: 500, h: 400 } })).toEqual({
      kind: 'ft',
      opts: { mode: 'ft4', depth: 3 },
      lossless: false,
      shown: true,
      win: { x: 1, y: 2, w: 500, h: 400 },
    });
    expect(clean({ kind: 'ft', opts: { mode: 'x' } })).toEqual({ kind: 'ft', opts: { mode: 'ft8', depth: 3 }, lossless: true });
    expect(clean({ kind: 'psk' })).toBeNull();
    // RTTY: its options checked, each on its own
    expect(clean({ kind: 'rtty' })).toEqual({ kind: 'rtty', opts: RTTY_DEFAULT, lossless: true });
    expect(clean({ kind: 'rtty', opts: { baud: 75, shift: 850, markHz: 2125, polarity: 'reverse', usos: false, afc: false } })?.opts).toEqual({ baud: 75, shift: 850, markHz: 2125, polarity: 'reverse', usos: false, afc: false });
    expect(clean({ kind: 'rtty', opts: { baud: 33, shift: -1, markHz: 'x', polarity: 'x' } })?.opts).toEqual(RTTY_DEFAULT);
    // SSTV: its modes known ones, or the defaults
    expect(clean({ kind: 'sstv' })).toEqual({ kind: 'sstv', opts: SSTV_DEFAULT, lossless: true });
    expect(clean({ kind: 'sstv', opts: { force: 'pd120', nr: false, txMode: 'r36', tpl: 'k1' } })?.opts).toEqual({ force: 'pd120', nr: false, txMode: 'r36', tpl: 'k1' });
    expect(clean({ kind: 'sstv', opts: { force: 'drm', nr: 1, txMode: 'x' } })?.opts).toEqual(SSTV_DEFAULT);
    expect(label(specFor('sstv'))).toBe('SSTV');
    expect(clean('x')).toBeNull();
  });

  it('keep a decoder kept from reporting, only where it reports', () => {
    expect(clean({ kind: 'wspr', noPsk: true, noWsprnet: true })).toEqual({ kind: 'wspr', opts: { depth: 3 }, lossless: true, noPsk: true, noWsprnet: true });
    expect(clean({ kind: 'ft', noPsk: true, noWsprnet: true })).toEqual({ kind: 'ft', opts: { mode: 'ft8', depth: 3 }, lossless: true, noPsk: true });
    expect(clean({ kind: 'cw', noPsk: true })).toEqual({ kind: 'cw', opts: {}, lossless: true });
    expect(clean({ kind: 'ft', noPsk: false })).toEqual({ kind: 'ft', opts: { mode: 'ft8', depth: 3 }, lossless: true });
  });
  it('ask for lossless audio unless told not to, or it is already', () => {
    expect(codecFor('opus', ftSpec('ft8'))).toBe('pcm12');
    expect(codecFor('opus', { ...ftSpec('ft8'), lossless: false })).toBe('opus');
    expect(codecFor('pcm48', ftSpec('ft8'))).toBe('pcm48');
    expect(codecFor('opus', undefined)).toBe('opus');
  });

  it('know the usual dials', () => {
    expect(onDial('ft8', 14.0742e6)).toBe(14.074e6);
    expect(onDial('ft4', 14.074e6)).toBeNull();
  });
});

describe('JTTY dials', () => {
  it("are WSJT-X's and 7.090 on 40 m beside its 7.078, in order; the menu names the second by its MHz", () => {
    expect(D.JTTY_DIALS.filter((hz) => D.bandOf(hz) === '40 m')).toEqual([7.078e6, 7.09e6]);
    expect([...D.JTTY_DIALS].sort((a, b) => a - b)).toEqual(D.JTTY_DIALS);
    expect(D.JTTY_DIALS.map(D.jttyDialName)).toEqual(['160', '80', '40', '7.090', '30', '20', '17', '15', '12', '10', '6', '2']);
  });
});
