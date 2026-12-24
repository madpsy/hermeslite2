import { describe, expect, it } from 'vitest';
import { clean, codecFor, ftSpec, label, onDial, PSK_DEFAULT, RTTY_DEFAULT, SSTV_DEFAULT, specFor } from './spec';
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
    expect(clean({ kind: 'nosuch' })).toBeNull();
    // PSK: the same
    expect(clean({ kind: 'psk' })).toEqual({ kind: 'psk', opts: PSK_DEFAULT, lossless: true });
    expect(clean({ kind: 'psk', opts: { mode: 'qpsk31', hz: 1512.34, sense: 'reverse', afc: false, squelch: 'open' } })?.opts).toEqual({ mode: 'qpsk31', hz: 1512.3, sense: 'reverse', afc: false, squelch: 'open' });
    expect(clean({ kind: 'psk', opts: { mode: 'psk125', hz: 99999, sense: 1, afc: 'no', squelch: null } })?.opts).toEqual({ ...PSK_DEFAULT, hz: 3000 });
    expect(clean({ kind: 'psk', opts: { hz: NaN } })?.opts).toEqual(PSK_DEFAULT);
    expect(label(clean({ kind: 'psk', opts: { mode: 'psk63' } })!)).toBe('PSK63');
    // RTTY: its options checked, each on its own
    expect(clean({ kind: 'rtty' })).toEqual({ kind: 'rtty', opts: RTTY_DEFAULT, lossless: true });
    expect(clean({ kind: 'rtty', opts: { baud: 75, shift: 850, markHz: 2125, polarity: 'reverse', usos: false, afc: false } })?.opts).toEqual({ baud: 75, shift: 850, markHz: 2125, polarity: 'reverse', usos: false, afc: false });
    expect(clean({ kind: 'rtty', opts: { baud: 33, shift: -1, markHz: 'x', polarity: 'x' } })?.opts).toEqual(RTTY_DEFAULT);
    // SSTV: its modes known ones, or the defaults
    expect(clean({ kind: 'sstv' })).toEqual({ kind: 'sstv', opts: SSTV_DEFAULT, lossless: true });
    expect(clean({ kind: 'sstv', opts: { force: 'pd120', nr: false, txMode: 'r36', tpl: 'k1' } })?.opts).toEqual({ force: 'pd120', nr: false, txMode: 'r36', tpl: 'k1' });
    expect(clean({ kind: 'sstv', opts: { force: 'drm', nr: 1, txMode: 'x' } })?.opts).toEqual(SSTV_DEFAULT);
    expect(label(specFor('sstv'))).toBe('SSTV');
    // JS8: what's sent at is always listened to; the place to send kept where the encoder goes
    expect(clean({ kind: 'js8', noPsk: true })).toEqual({ kind: 'js8', opts: D.JS8_DEFAULT, lossless: true, noPsk: true });
    expect(clean({ kind: 'js8', opts: { speed: 'ultra', listen: ['fast', 'x'], txHz: 9000 } })?.opts).toEqual({ speed: 'ultra', listen: ['fast', 'ultra'], txHz: 2800 });
    expect(clean({ kind: 'js8', opts: { speed: 'toString', listen: 'all', txHz: Number.NaN } })?.opts).toEqual(D.JS8_DEFAULT);
    expect(label(specFor('js8'))).toBe('JS8');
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
    expect(onDial('ft2', 14.0841e6)).toBe(14.084e6);
    expect(clean(JSON.parse(JSON.stringify(ftSpec('ft2'))))).toEqual(ftSpec('ft2'));
    expect(clean({ kind: 'ft', opts: { mode: 'ft1' } })).toMatchObject({ opts: { mode: 'ft8' } });
  });
});

describe('FST4 and FST4W', () => {
  it('are kept with their periods; one there isn’t is made sane', () => {
    expect(clean({ kind: 'ft', opts: { mode: 'fst4-300', depth: 2 } })?.opts).toEqual({ mode: 'fst4-300', depth: 2 });
    expect(clean({ kind: 'ft', opts: { mode: 'fst4-900' } })?.opts).toEqual({ mode: 'ft8', depth: 3 });
    expect(clean({ kind: 'fst4w', opts: { period: 1800, depth: 1 }, noPsk: true, noWsprnet: true })).toEqual({ kind: 'fst4w', opts: { period: 1800, depth: 1 }, lossless: true, noPsk: true, noWsprnet: true });
    expect(clean({ kind: 'fst4w', opts: { period: 60 } })?.opts).toEqual({ period: 120, depth: 3 });
  });
  it('are one mode each to the menus, made with the period last used', () => {
    const f = specFor('fst4', { fst4: 120, fst4w: 900 });
    expect([f.opts, D.modeOf(f), label(f)]).toEqual([{ mode: 'fst4-120', depth: 3 }, 'fst4', 'FST4']);
    const w = specFor('fst4w', { fst4: 120, fst4w: 900 });
    expect([w.opts, D.modeOf(w), label(w)]).toEqual([{ period: 900, depth: 3 }, 'fst4w', 'FST4W']);
    for (const p of D.FST4_PERIODS) expect(D.PERIOD_MS[`fst4-${p}`]).toBe(p * 1000);
  });
  it('decode at WSJT-X’s points, each after its signal’s end', () => {
    const s = (n: number) => Math.round(n / 120) / 100;
    expect(D.FST4_PERIODS.map((p) => s(D.OPERATE_AT[`fst4-${p}`]))).toEqual([11.23, 24.48, 53.86, 111.46, 288.86]);
    expect(D.FST4W_PERIODS.map((p) => s(D.fst4wDecodeAt(p)))).toEqual([111.46, 288.86, 894.82, 1794.82]);
  });
  it('name 2200 and 630 m, the WSPR band names as they were', () => {
    expect([136e3, 474.2e3, 1.839e6, 28.1246e6, 200e3, 500e3].map(D.bandName)).toEqual(['2200 m', '630 m', '160 m', '10 m', '', '']);
    expect([136e3, 474.2e3, 1.839e6].map(D.bandOf)).toEqual(['', '', '160 m']);
  });
});

describe('JTTY dials', () => {
  it("are WSJT-X's and 7.090 on 40 m beside its 7.078, in order; the menu names the second by its MHz", () => {
    expect(D.JTTY_DIALS.filter((hz) => D.bandOf(hz) === '40 m')).toEqual([7.078e6, 7.09e6]);
    expect([...D.JTTY_DIALS].sort((a, b) => a - b)).toEqual(D.JTTY_DIALS);
    expect(D.JTTY_DIALS.map(D.jttyDialName)).toEqual(['160', '80', '40', '7.090', '30', '20', '17', '15', '12', '10', '6', '2']);
  });
});
