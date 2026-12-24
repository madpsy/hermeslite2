import { describe, expect, it } from 'vitest';
import { RETRY_FIRST, RETRY_MAX, nextWait, pauseFor, apply, byBand, byDistance, isMine, bySignal, chosenSpots, hearers, kmStepText, modeIn, overTime, pointOf, sectors, snrBinText, spotOf, useHearing, type Spot } from './hearing';

// (as the feed and the query API sent them, 2026-12-15)
const LIVE = {
  sq: 75975408696,
  f: 7074322,
  md: 'FT8',
  rp: 3,
  t: 1797353910,
  t_tx: 1797353905,
  sc: 'M9PSY',
  sl: 'IO86ha',
  rc: 'ES5PC',
  rl: 'KO38hj',
  sa: 223,
  ra: 52,
  b: '40m',
};
const BACK = {
  f: 7076370,
  t: 1797354375,
  md: 'FT8',
  sc: 'M9PSY',
  sl: 'IO86ha',
  rc: 'SA6FOL',
  rl: 'JO67QS',
  rp: -3,
};

const sp = (rx: string, t: number, snr: number | null, o: Partial<Spot> = {}): Spot => ({
  rx,
  rxGrid: 'JO65',
  hz: 7_074_500,
  band: '40m',
  mode: 'FT8',
  snr,
  tMs: t,
  gotMs: 0,
  ...o,
});

describe('spots of me', () => {
  it("names a JTTY spot's mode JTTY, counted as JTTY, not FT", () => {
    const s = spotOf({ ...LIVE, f: 7_079_500, md: 'jtty' }, 5)!;
    expect(s.mode).toBe('JTTY');
    expect(['PSK31', 'PSK63', 'QPSK31', 'PSK', 'RTTY', 'FT8', 'JTTY'].filter((m) => modeIn(m, 'psk'))).toEqual(['PSK31', 'PSK63', 'QPSK31', 'PSK']);
    expect(chosenSpots([s], { band: '', modes: 'jtty', sinceMs: 0 })).toHaveLength(1);
    expect(chosenSpots([s], { band: '', modes: 'ft', sinceMs: 0 })).toHaveLength(0);
    expect(chosenSpots([s], { band: '', modes: 'any', sinceMs: 0 })).toHaveLength(1);
  });

  it('reads the feed’s and the query API’s, the time sent where known', () => {
    expect(spotOf(LIVE, 5)).toEqual({
      rx: 'ES5PC',
      rxGrid: 'KO38hj',
      hz: 7074322,
      band: '40m',
      mode: 'FT8',
      snr: 3,
      tMs: 1797353905_000,
      dxcc: 52,
      gotMs: 5,
    });
    expect(spotOf(BACK, 0)).toMatchObject({
      rx: 'SA6FOL',
      tMs: 1797354375_000,
      snr: -3,
    });
    expect(spotOf({ ...BACK, rp: undefined }, 0)!.snr).toBeNull();
    expect(spotOf({ ...BACK, rc: '' }, 0)).toBeNull();
    expect(spotOf({ ...BACK, rc: 'WOLFGANG' }, 0)).toBeNull();
    expect(spotOf({ ...BACK, rc: 'EA8/DF4UE' }, 0)!.rx).toBe('EA8/DF4UE');
    expect(spotOf({ ...BACK, f: 'x' }, 0)).toBeNull();
  });

  it('takes the server’s messages: each spot once, the hours before in order, receivers’ records, the state', () => {
    const seen = new Set<string>();
    let s = useHearing.getState();
    const step = (m: Record<string, unknown>, now = 1000) => {
      const p = apply(s, m, now, seen);
      if (p) s = { ...s, ...p };
      return p;
    };
    step({ k: 'spot', s: LIVE });
    expect(step({ k: 'spot', s: LIVE })).toBeNull();
    step(
      {
        k: 'back',
        spots: [BACK, LIVE, { ...BACK, rc: 'OK1AB', t: 1797350000 }],
      },
      2000,
    );
    expect(s.spots.map((x) => x.rx)).toEqual(['OK1AB', 'ES5PC', 'SA6FOL']);
    expect(s.back).toBe('done');
    expect(s.backFrom).toBe(2000 - 6 * 3600_000);
    step({
      k: 'rx',
      call: 'es5pc',
      info: {
        rig: '',
        antenna: 'Beverage@310 deg',
        decoder: 'Red Pitaya FT8 TRX 1.0',
        grid: 'KO38hj',
        time_start: 1,
      },
    });
    expect(s.info.get('ES5PC')).toEqual({
      rig: '',
      antenna: 'Beverage@310 deg',
      decoder: 'Red Pitaya FT8 TRX 1.0',
      grid: 'KO38hj',
    });
    step({ k: 'rx', call: 'ES5PC', info: null });
    expect(s.info.get('ES5PC')).toBeNull();
    step({ k: 'state', state: 'retrying', in: 10, error: 'no answer' }, 50);
    expect([s.status, s.retryAt, s.error]).toEqual(['retrying', 10_050, 'no answer']);
    step({ k: 'back', spots: [], error: 'PSK Reporter: down' });
    expect([s.back, s.backError]).toEqual(['failed', 'PSK Reporter: down']);
  });

  it('chooses by band, modes, time and place; each receiver once, newest first', () => {
    const spots = [
      sp('A1A', 100, -10),
      sp('A1A', 300, -4, { rxGrid: 'JO65ab' }),
      sp('B1B', 200, null),
      sp('C1C', 250, 5, { band: '20m', hz: 14_074_000 }),
      sp('D1D', 260, 0, { mode: 'CW' }),
      sp('E1E', 50, 7),
    ];
    const p = { band: '40m', modes: 'ft' as const, sinceMs: 100 };
    expect(chosenSpots(spots, p).map((s) => s.rx)).toEqual(['A1A', 'A1A', 'B1B']);
    const h = hearers(spots, p);
    expect(h.map((x) => x.call)).toEqual(['A1A', 'B1B']);
    expect(h[0]).toMatchObject({
      n: 2,
      best: -4,
      last: -4,
      lastMs: 300,
      firstMs: 100,
      grid: 'JO65ab',
      bands: ['40m'],
      modes: ['FT8'],
    });
    expect(h[1]).toMatchObject({ best: null, last: null });
    expect(hearers(spots, { ...p, modes: 'any' }).map((x) => x.call)).toContain('D1D');
    expect(hearers(spots, { ...p, band: '' }).map((x) => x.call)).toEqual(['A1A', 'C1C', 'B1B']);
    expect(hearers(spots, { ...p, ok: (c) => c !== 'A1A' }).map((x) => x.call)).toEqual(['B1B']);
    expect(byBand(spots, { modes: 'any', sinceMs: 0 })).toEqual([
      ['40m', 4],
      ['20m', 1],
    ]);
  });

  it('counts the receivers in each time step', () => {
    const spots = [sp('A1A', 0, -10), sp('B1B', 50, -2), sp('A1A', 60, 3), sp('A1A', 150, -20)];
    expect(overTime(spots, { band: '', modes: 'ft', sinceMs: 0 }, 200, 100)).toEqual([
      { t: 0, n: 2, best: 3 },
      { t: 100, n: 1, best: -20 },
    ]);
  });
});

describe('the board’s figures', () => {
  const P = (call: string, deg: number | null, km: number | null, best: number | null) => ({ call, deg, km, best });
  it('sorts receivers by direction, distance and report', () => {
    const ps = [P('A', 2, 900, -3), P('B', 350, 1200, 1), P('C', 44, 300, -21), P('D', 180, 15000, -12), P('E', null, null, null)];
    const s = sectors(ps);
    expect(s[0]).toMatchObject({ point: 'N', n: 2, best: 1 });
    expect(s[0]!.far!.call).toBe('B');
    expect(s[2]).toMatchObject({ point: 'NE', n: 1 });
    expect(s[8]).toMatchObject({ point: 'S', n: 1 });
    expect([0, 22.5, 90, 271, 348.7, 349].map(pointOf)).toEqual(['N', 'NNE', 'E', 'W', 'NNW', 'N']);
    expect(pointOf(-10)).toBe('N');
    const d = byDistance(ps);
    expect(d.map((x) => x.map((p) => p.call).join(''))).toEqual(['C', 'A', 'B', '', '', '', '', 'D']);
    expect([0, 1, 7].map(kmStepText)).toEqual(['< 500', '500–1k', '12k+']);
    const g = bySignal(ps);
    expect(g.map((x) => x.map((p) => p.call).join(''))).toEqual(['B', 'A', '', 'D', '', 'C']);
    expect([0, 1, 5].map(snrBinText)).toEqual(['≥ 0', '-5 to -1', '< -20']);
  });
});

describe('my own receivers', () => {
  it('are this call, with a /P or a UK nation’s letter', () => {
    expect(
      [
        ['MM9PSY', 'M9PSY'],
        ['M9PSY/P', 'M9PSY'],
        ['GW4ABC', 'G4ABC'],
        ['G4ABC', 'GM4ABC'],
        ['2E0XYZ', '2E0XYZ'],
        ['M9PSZ', 'M9PSY'],
        ['DL1ABC', 'M9PSY'],
        ['K1ABC', 'KH1ABC'],
      ].map(([a, b]) => isMine(a!, b!)),
    ).toEqual([true, true, true, true, true, false, false, false]);
  });
});

describe('reconnecting to the server', () => {
  it('backs off 5, 10, 20, 40, then 60 s for ever; the jitter never past a minute nor below the wait', () => {
    let w = RETRY_FIRST;
    const seen: number[] = [];
    for (let i = 0; i < 50; i++) {
      seen.push(w / 1000);
      w = nextWait(w);
    }
    expect(seen.slice(0, 6)).toEqual([5, 10, 20, 40, 60, 60]);
    expect(seen.every((x) => x <= 60)).toBe(true);
    for (const wait of [5000, 10000, 20000, 40000, 60000])
      for (const r of [0, 0.25, 0.5, 0.999]) {
        const p = pauseFor(wait, r);
        expect(p).toBeGreaterThanOrEqual(wait);
        expect(p).toBeLessThanOrEqual(RETRY_MAX);
      }
    expect(pauseFor(40000, 0.999)).toBe(49990);
    expect(pauseFor(60000, 0.999)).toBe(RETRY_MAX);
  });
});
