import { describe, expect, it } from 'vitest';
import * as G from './digi';
import * as D from './decoders/spec';

describe('the Digital view’s receiver', () => {
  it('is the one chosen, else the active one, else the first decoding; none without a decoder', () => {
    expect(G.current([1, 2, 3], 2, 3)).toBe(2);
    expect(G.current([1, 3], 2, 3)).toBe(3);
    expect(G.current([1, 3], null, 7)).toBe(1);
    expect(G.current([], 2, 3)).toBeNull();
  });
});

describe('its modes and bands', () => {
  it('offers every decoder there is', () => {
    expect(G.MODES.map((m) => m.id).sort()).toEqual(['cw', 'fst4', 'fst4w', 'ft2', 'ft4', 'ft8', 'js8', 'jtty', 'packet', 'psk', 'rtty', 'sstv', 'wspr']);
    for (const m of G.MODES) expect(D.modeOf(D.specFor(m.id))).toBe(m.id);
    expect(G.isMode('ft8')).toBe(true);
    expect(G.isMode('gone')).toBe(false);
  });
  it('names each frequency by its band and MHz', () => {
    expect(G.dials('ft8').find((d) => d.hz === 14.074e6)).toEqual({ hz: 14.074e6, band: '20 m', mhz: '14.074' });
    expect(G.dials('ft8').find((d) => d.hz === 18.1e6)?.mhz).toBe('18.1');
    expect(G.dials('wspr').find((d) => d.band === '20 m')?.mhz).toBe('14.0956');
    expect(G.dials('fst4').map((d) => `${d.band} ${d.mhz}`)).toEqual(['2200 m 0.136', '630 m 0.4742', '160 m 1.839']);
    expect(G.dials('fst4w').map((d) => d.mhz)).toEqual(['0.136', '0.4742', '1.8368', '3.5686', '7.0386', '10.1387', '14.0956', '18.1046', '21.0946', '24.9246', '28.1246']);
    expect(G.dials('jtty').at(-1)?.band).toBe('2 m');
    expect(G.dials('cw')).toEqual([]);
    expect(G.dials('psk').find((d) => d.band === '20 m')?.mhz).toBe('14.07');
    expect(G.dials('packet').map((d) => `${d.band} ${d.mhz}`)).toEqual(['80 m 3.5911', '40 m EU 7.04945', '40 m US 7.104', '30 m APRS 10.1476', '20 m 14.105']);
    for (const m of G.MODES) for (const d of G.dials(m.id)) expect(d.band, `${m.id} ${d.hz}`).toMatch(m.id === 'packet' ? /^\d+ m( [A-Z]+)?$/ : /^\d+ m$/);
  });
  it('knows when a receiver is on one', () => {
    expect(G.onDial('ft8', 14.0742e6)).toBe(14.074e6);
    expect(G.onDial('ft8', 14.2e6)).toBeNull();
    expect(G.onDial('rtty', 14.08e6)).toBeNull();
  });
  it('counts the slot down', () => {
    const slot = (m: D.AnyMode, now: number) => G.slot(D.specFor(m, { fst4: 300, fst4w: 1800 }), now);
    expect(slot('ft8', 15_000 * 100 + 5_000)).toEqual({ frac: 1 / 3, left: 10 });
    expect(slot('ft4', 7_500 * 9)?.left).toBe(8);
    expect(slot('wspr', 120_000 * 3 + 60_000)).toEqual({ frac: 0.5, left: 60 });
    expect(slot('fst4', 300_000 * 7 + 60_000)).toEqual({ frac: 0.2, left: 240 });
    expect(slot('fst4w', 1_800_000 * 2 + 900_000)).toEqual({ frac: 0.5, left: 900 });
    expect(slot('js8', 33_000)).toEqual({ frac: 0.2, left: 12 });
    expect(G.slot({ ...D.js8Spec(), opts: { ...D.JS8_DEFAULT, speed: 'slow' } }, 33_000)?.left).toBe(27);
    expect(slot('cw', 1)).toBeNull();
  });
});

describe('the decodes as a phone lists them', () => {
  const heard = [
    { id: 1, periodMs: 0, message: 'CQ K1ABC FN42' },
    { id: 2, periodMs: 0, message: 'N0CALL W9XYZ EN37' },
    { id: 3, periodMs: 15, message: 'K1ABC G4ABC IO91' },
    { id: 4, periodMs: 30, message: 'CQ DX JA1ABC PM95' },
  ];
  const sent = [
    { periodMs: -15, message: 'CQ N0CALL JJ00' },
    { periodMs: 15, message: 'W9XYZ N0CALL -10' },
  ];
  const ids = (c: G.Cycle<(typeof heard)[0], (typeof sent)[0]>[]) => c.map((x) => [x.periodMs, x.sent.length, x.heard.map((d) => d.id)]);
  it('has the newest cycle first, each with what was sent in it', () => {
    expect(ids(G.cycles(heard, sent, 'all', new Set(), 100))).toEqual([[30, 0, [4]], [15, 1, [3]], [0, 0, [1, 2]]]);
  });
  it('can be only the CQs, or only the QSO (all that was sent with it)', () => {
    expect(ids(G.cycles(heard, sent, 'cq', new Set(), 100))).toEqual([[30, 0, [4]], [0, 0, [1]]]);
    expect(ids(G.cycles(heard, sent, 'qso', new Set([2]), 100))).toEqual([[15, 1, []], [0, 0, [2]], [-15, 1, []]]);
  });
  it('has a station calling me among the CQs', () => {
    const to = [...heard, { id: 5, periodMs: 30, message: 'N0CALL K1ABC FN42' }, { id: 6, periodMs: 30, message: 'W9XYZ K1ABC FN42' }];
    expect(ids(G.cycles(to, sent, 'cq', new Set(), 100, 'N0CALL'))).toEqual([[30, 0, [4, 5]], [0, 0, [1, 2]]]);
  });
  it('keeps the newest when there are too many', () => {
    expect(ids(G.cycles(heard, sent, 'all', new Set(), 2))).toEqual([[30, 0, [4]], [15, 1, [3]]]);
    expect(G.cycles([], [], 'all', new Set(), 2)).toEqual([]);
  });
  it('marks what is to me, with the station worked, or a CQ', () => {
    expect(G.kindOf('N0CALL W9XYZ EN37', 'N0CALL', '')).toBe('me');
    expect(G.kindOf('<N0CALL> W9XYZ EN37', 'N0CALL', 'W9XYZ')).toBe('me');
    expect(G.kindOf('K1ABC W9XYZ R-09', 'N0CALL', 'W9XYZ')).toBe('dx');
    expect(G.kindOf('CQ DX JA1ABC PM95', 'N0CALL', '')).toBe('cq');
    expect(G.kindOf('K1ABC G4ABC 73', 'N0CALL', '')).toBe('');
    expect(G.kindOf('K1ABC G4ABC 73', '', '')).toBe('');
  });
});

describe('each station’s newest decode', () => {
  it('is found by its plain call, and only those heard lately', () => {
    const rows = [
      { id: 1, periodMs: 1000, message: 'CQ DL1ABC JO31' },
      { id: 2, periodMs: 5000, message: 'CQ W9XYZ EN37' },
      { id: 3, periodMs: 9000, message: 'K1ABC W9XYZ -10' },
      { id: 4, periodMs: 9000, message: 'CQ G4ABC/P IO91' },
    ];
    const m = G.latestBy(rows, 5000);
    expect(m.get('W9XYZ')?.id).toBe(3);
    expect(m.get('G4ABC')?.id).toBe(4);
    expect(m.has('DL1ABC')).toBe(false);
  });
});

describe('a notice about what the decoder shown has already', () => {
  const of = (hz: number, mode: string, id: string) => [
    { run: 'tune', args: { hz, mode } },
    { run: 'window.focus', args: { id } },
  ];
  it('is known by its dial and mode in FT8, whichever page’s receiver it names', () => {
    const shown = { rx: 1, mode: 'FT8', hz: 14_074_000 };
    expect(G.noticeOf(of(14_074_000, 'FT8', 'd1'), shown)).toBe(true);
    expect(G.noticeOf(of(14_074_000, 'FT8', 'd7'), shown)).toBe(true);
    expect(G.noticeOf(of(7_074_000, 'FT8', 'd1'), shown)).toBe(false);
    expect(G.noticeOf(of(14_074_000, 'FT4', 'd1'), shown)).toBe(false);
    expect(G.noticeOf([], shown)).toBe(false);
  });
  it('is known by its decoder in CW, each signal on its own frequency', () => {
    const shown = { rx: 1, mode: 'CW', hz: 14_020_000 };
    expect(G.noticeOf(of(14_020_300, 'CW', 'd1'), shown)).toBe(true);
    expect(G.noticeOf(of(14_020_300, 'CW', 'd2'), shown)).toBe(false);
  });
});

describe('the on-screen keyboard', () => {
  it('is told from a browser bar and a pinch', () => {
    expect(G.keyboardUp(420, 750)).toBe(true);
    expect(G.keyboardUp(694, 750)).toBe(false);
    expect(G.keyboardUp(375, 750, 2)).toBe(false);
  });
});

describe('a finger on the waterfall', () => {
  it('takes hold of the nearer marker within reach', () => {
    expect(G.grabbed(100, 110, 300)).toBe('rx');
    expect(G.grabbed(290, 110, 300)).toBe('tx');
    expect(G.grabbed(200, 110, 300)).toBeNull();
  });
});
