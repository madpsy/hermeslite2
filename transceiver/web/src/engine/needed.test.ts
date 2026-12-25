import { describe, expect, it } from 'vitest';
import type { Entity } from './cty';
import type { Index } from './logfields';
import * as N from './needed';

const NOW = Date.UTC(2026, 11, 24, 12, 0);
const MIN = 60_000;

const ent = (name: string, cq: number, iso2 = 'XX'): Entity => ({ name, iso2, prefix: '', continent: 'EU', cq, itu: 0, lat: 0, lon: 0, utc: 0, wae: false });
const BY: [RegExp, Entity][] = [
  [/^JA/, ent('Japan', 25, 'JP')],
  [/^DL/, ent('Fed. Rep. of Germany', 14, 'DE')],
  [/^IT9/, ent('Sicily', 15, 'IT')],
  [/^I\d/, ent('Italy', 15, 'IT')],
  [/^KL/, ent('Alaska', 1, 'US')],
  [/^[KW]/, ent('United States', 5, 'US')],
  [/^M/, ent('England', 14, 'GB')],
];
const states: Record<string, string> = { K1ABC: 'MA', W3DC: 'DC' };
const gridsHeard: Record<string, string> = { DL9ZZZ: 'JO31AB' };
const L: N.Lookups = {
  entity: (c) => BY.find(([r]) => r.test(c))?.[1] ?? null,
  grid: (c) => gridsHeard[c] ?? '',
  state: (c) => N.cleanState(states[c] ?? ''),
};

type Q = [call: string, band: string, mode: string, o?: { conf?: 1; grid?: string; state?: string; cqz?: number; book?: number }];
const idx = (qs: Q[]): Index => ({
  version: 1,
  id: qs.map((_, i) => i + 1),
  book: qs.map((q) => q[3]?.book ?? 1),
  call: qs.map((q) => q[0]),
  at: qs.map(() => 0),
  band: qs.map((q) => q[1]),
  mode: qs.map((q) => q[2]),
  grid: qs.map((q) => q[3]?.grid ?? ''),
  conf: qs.map((q) => q[3]?.conf ?? 0),
  state: qs.map((q) => q[3]?.state ?? ''),
  cqz: qs.map((q) => q[3]?.cqz ?? 0),
});
const cfg = (p: Partial<N.NeededCfg> = {}): N.NeededCfg => ({ ...N.DEFAULT_CFG, ...p });
const none: N.Inputs = { here: [], spots: [], hearsMe: [], kmTo: () => null, skip: () => false, reachable: () => true };
const spot = (call: string, hz: number, mode = 'CW', o: Partial<N.SpotIn> = {}): N.SpotIn => ({ source: 'cluster', call, hz, mode, comment: '', spotter: 'DL1AA', timeMs: NOW - MIN, ...o });
const here = (call: string, hz: number, o: Partial<N.HeardHere> = {}): N.HeardHere => ({ call, hz, tuneHz: 14_074_000, mode: 'FT8', snr: -10, at: NOW - 30_000, cq: true, toMe: false, grid: '', ...o });
const run = (qs: Q[], x: Partial<N.Inputs>, c = cfg()) => N.neededNow(N.tableOf(idx(qs), 1, c.what, L), c, { ...none, ...x }, L, NOW);
const list = (r: N.Result) => r.needs.map((n) => `${n.value}/${n.why}:${n.stations.map((s) => s.call).join(',')}`);

describe('what is needed', () => {
  const t = N.tableOf(idx([['JA1AA', '20m', 'CW', { conf: 1 }], ['JA1AA', '40m', 'FT8'], ['DL1AA', '20m', 'SSB', { book: 2 }]]), 1, 'dxcc', L);
  const why = (v: string, band: string, g: 'CW' | 'PHONE' | 'DATA', per: N.Per, until: N.Until = 'worked') => N.whyNeeded(t, v, band, g, { per, until });

  it('worked: at all, on the band, in the mode, on the band in the mode', () => {
    expect(why('Fed. Rep. of Germany', '20m', 'PHONE', 'any')).toBe('new'); // (another logbook's QSO doesn't count)
    expect([why('Japan', '80m', 'PHONE', 'any'), why('Japan', '20m', 'PHONE', 'band'), why('Japan', '15m', 'CW', 'mode'), why('Japan', '40m', 'DATA', 'slot')]).toEqual([null, null, null, null]);
    expect([why('Japan', '15m', 'CW', 'band'), why('Japan', '20m', 'PHONE', 'mode'), why('Japan', '20m', 'DATA', 'slot'), why('Japan', '15m', 'DATA', 'slot')]).toEqual(['band', 'mode', 'slot', 'band']);
  });
  it('confirmed: worked there and not confirmed there', () => {
    expect([why('Japan', '20m', 'CW', 'band', 'confirmed'), why('Japan', '40m', 'DATA', 'band', 'confirmed'), why('Japan', '15m', 'CW', 'band', 'confirmed'), why('Japan', '40m', 'CW', 'any', 'confirmed')]).toEqual([null, 'confirm', 'band', null]);
  });
  it('unknown: never needed', () => {
    expect(why('', '20m', 'CW', 'any')).toBeNull();
    expect(why('Japan', '', 'CW', 'band')).toBeNull();
  });
  it('an index from an older server (no states, zones or confirmations)', () => {
    const { conf: _c, state: _s, cqz: _z, ...old } = idx([['K1ABC', '20m', 'CW']]);
    expect([...N.tableOf(old, 1, 'state', L).worked.keys()]).toEqual(['MA']);
    expect([...N.tableOf(old, 1, 'zone', L).worked.keys()]).toEqual(['5']);
  });
});

describe('what a station counts as', () => {
  const v = (w: N.What, call: string, logged = {}) => N.valueOf(w, call, L.entity(call), L, logged);
  it('a country (a WAE one as the DXCC entity it is part of)', () => expect([v('dxcc', 'IT9AA'), v('dxcc', 'QQ1Q')]).toEqual(['Italy', '']));
  it('a zone: as logged, else the country’s', () => expect([v('zone', 'K7AA', { cqz: 3 }), v('zone', 'K7AA'), v('zone', 'QQ1Q')]).toEqual(['3', '5', '']));
  it('a state: only US stations’, Alaska and Hawaii by the call, DC as Maryland', () =>
    expect([v('state', 'K1ABC'), v('state', 'KL7AA'), v('state', 'W3DC'), v('state', 'K9NONE'), v('state', 'DL1AA', { state: 'MA' }), v('state', 'K9A', { state: 'PR' })]).toEqual(['MA', 'AK', 'MD', '', '', '']));
  it('a square: as logged, else as heard', () => expect([v('grid', 'JA1AA', { grid: 'pm95vq' }), v('grid', 'DL9ZZZ'), v('grid', 'JA1AA', { grid: 'PM' }), v('grid', 'JA1AA')]).toEqual(['PM95', 'JO31', '', '']));
  it('all fifty', () => expect(Object.keys(N.STATES).length).toBe(50));
});

describe('who would fill it', () => {
  it('each need once, a new one before a new band', () => {
    const r = run([['JA1AA', '20m', 'CW'], ['DL1AA', '20m', 'CW']], { spots: [spot('JA2BB', 7_010_000), spot('JA3CC', 7_012_000), spot('K1ABC', 14_020_000), spot('K9XX', 7_020_000), spot('DL5EE', 14_030_000)] });
    expect(list(r)).toEqual(['United States/new:K1ABC,K9XX', 'Japan/band:JA2BB,JA3CC']);
    expect(r.stations).toBe(5);
  });

  it('nobody, nothing', () => {
    expect(run([], {})).toEqual({ needs: [], unknown: [], stations: 0 });
  });

  it('the likeliest first: called me, hears me, heard here, spotted near, spotted far, old', () => {
    const km: Record<string, number | null> = { NEAR: 300, FAR: 9000 };
    const r = run([], {
      kmTo: (c) => km[c] ?? null,
      here: [here('JA1AA', 14_074_500), here('JA2AA', 14_074_600, { toMe: true, cq: false }), here('JA3AA', 14_074_700)],
      spots: [spot('JA4AA', 14_020_000, 'CW', { spotter: 'FAR' }), spot('JA5AA', 14_020_000, 'CW', { spotter: 'NEAR' }), spot('JA6AA', 14_020_000, 'CW', { spotter: 'NEAR', timeMs: NOW - 14 * MIN }), spot('JA7AA', 14_020_000, 'CW', { spotter: 'FAR' })],
      hearsMe: [{ rx: 'JA3AA', band: '20m', snr: -15, tMs: NOW - 4 * MIN }, { rx: 'JA7AA', band: '20m', snr: null, tMs: NOW - 5 * MIN }, { rx: 'JA4AA', band: '40m', snr: 3, tMs: NOW - 5 * MIN }, { rx: 'JA1AA', band: '20m', snr: 3, tMs: NOW - 31 * MIN }],
    });
    expect(list(r)).toEqual(['Japan/new:JA2AA,JA3AA,JA7AA,JA1AA,JA5AA,JA6AA,JA4AA']);
    const say = (c: string) => N.evidenceOf(r.needs[0]!.stations.find((s) => s.call === c)!, NOW);
    expect(say('JA2AA')).toEqual(['called you −10 dB, now']);
    expect(say('JA3AA')).toEqual(['hears you −15 dB, 4 min ago', 'you hear it −10 dB calling CQ, now']);
    expect(say('JA7AA')).toEqual(['hears you, 5 min ago', 'spotted by FAR, 9,000 km from you, now']);
    expect(say('JA5AA')).toEqual(['spotted by NEAR, 300 km from you, now']);
    expect(say('JA6AA')).toEqual(['spotted by NEAR, 300 km from you, 14 min ago']);
  });

  it('the nearest spotter speaks for the rest', () => {
    const r = run([], { kmTo: (c) => ({ A: 5000, B: 40, C: null })[c] ?? null, spots: [spot('JA1AA', 14_020_000, 'CW', { spotter: 'A' }), spot('JA1AA', 14_021_000, 'CW', { spotter: 'B', timeMs: NOW - 3 * MIN }), spot('JA1AA', 14_020_100, 'CW', { spotter: 'C' })] });
    const s = r.needs[0]!.stations[0]!;
    expect(N.evidenceOf(s, NOW)).toEqual(['spotted by B, near you and 2 more, now']);
    expect(s.hz).toBe(14_020_100); // (where the latest has it)
  });

  it('heard here: its own frequency and dial, whatever the spots say', () => {
    const r = run([], { here: [here('JA1AA', 14_075_200)], spots: [spot('JA1AA', 14_070_000, 'FT8', { timeMs: NOW })] });
    expect(r.needs[0]!.stations[0]).toMatchObject({ hz: 14_075_200, tuneHz: 14_074_000, mode: 'FT8' });
  });

  it('PSK Reporter’s: its square, and nobody named', () => {
    const r = run([], { spots: [spot('JA1AA', 14_074_900, 'FT8', { source: 'psk', spotter: '', comment: 'PM95 -12 dB', snr: -12 })] }, cfg({ what: 'grid' }));
    expect(list(r)).toEqual(['PM95/new:JA1AA']);
    expect(N.evidenceOf(r.needs[0]!.stations[0]!, NOW)).toEqual(['reported to PSK Reporter −12 dB, now']);
  });

  it('left out: too old, beacons, QRT, WSPR, broadcasts, modes not wanted, out of the radio’s reach, me and those never answered', () => {
    const r = run(
      [],
      {
        here: [here('JA1OLD', 14_074_500, { at: NOW - 11 * MIN }), here('JA1WS', 14_097_000, { mode: 'WSPR' })],
        spots: [
          spot('JA2OLD', 14_020_000, 'CW', { timeMs: NOW - 16 * MIN }),
          spot('JA1BN/B', 14_100_000),
          spot('JA2BN', 14_100_000, 'CW', { comment: 'NCDXF beacon' }),
          spot('JA2QT', 14_020_000, 'CW', { comment: 'now qrt' }),
          spot('JA1BC', 9_550_000, 'AM', { source: 'eibi' }),
          spot('JA1PH', 14_200_000, 'SSB'),
          spot('JA1VH', 144_050_000),
          spot('JA1ME', 14_020_000),
          spot('JA1NO', 9_000_000),
        ],
        skip: (c) => c === 'JA1ME',
        reachable: (hz) => hz < 38.4e6,
      },
      cfg({ modes: ['CW', 'DATA'] }),
    );
    expect(r).toEqual({ needs: [], unknown: [], stations: 0 });
  });

  it('not confirmed: a station worked there already is no use, another of its country is', () => {
    const log: Q[] = [['JA1AA', '20m', 'CW'], ['DL1AA', '20m', 'CW', { conf: 1 }]];
    const spots = [spot('JA1AA', 14_020_000), spot('DL2BB', 14_021_000)];
    expect(list(run(log, { spots }, cfg({ until: 'confirmed' })))).toEqual([]);
    expect(list(run(log, { spots: [...spots, spot('JA2BB', 14_022_000)] }, cfg({ until: 'confirmed' })))).toEqual(['Japan/confirm:JA2BB']);
  });

  it('states not known are said, not guessed', () => {
    const r = run([['K1ABC', '20m', 'CW']], { spots: [spot('K1ABC', 14_020_000), spot('K9NONE', 14_022_000), spot('KL7AA', 14_023_000), spot('JA1AA', 14_024_000)] }, cfg({ what: 'state' }));
    expect(list(r)).toEqual(['AK/new:KL7AA']);
    expect(r.unknown).toEqual(['K9NONE']);
  });

  it('nothing it needs moves under the pointer', () => {
    const n = (k: string, score: number) => ({ key: k, score }) as N.Need;
    expect(N.steady(['b', 'a', 'gone'], [n('new', 9), n('a', 5), n('b', 1)]).map((x) => x.key)).toEqual(['b', 'a', 'new']);
  });

  it('ten thousand stations at once', () => {
    const spots = Array.from({ length: 10_000 }, (_, i) => spot(`JA${i % 10}${String.fromCharCode(65 + (i % 26))}${i}X`, 14_000_000 + i * 10));
    const t0 = performance.now();
    expect(run([], { spots }).needs[0]!.stations.length).toBe(10_000);
    expect(performance.now() - t0).toBeLessThan(1000);
  });
});

describe('heard here, kept', () => {
  it('the latest of each, for ten minutes; that it called me stays', () => {
    const a = new N.OnAir();
    a.add(here('JA1AA', 14_074_500, { toMe: true, grid: 'PM95', at: NOW - 60_000 }));
    a.add(here('JA1AA', 14_074_600, { at: NOW }));
    a.add(here('JA1AA', 14_074_700, { at: NOW - 30_000 })); // (late: not newer)
    a.add(here('JA1AA', 7_074_700, { at: NOW }));
    expect(a.all(NOW).map((h) => [h.hz, h.toMe, h.grid])).toEqual([[14_074_600, true, 'PM95'], [7_074_700, false, '']]);
    expect(a.all(NOW + 10 * MIN + 1)).toEqual([]);
  });
});

it('a mark for a spot anywhere', () => {
  const c = cfg();
  const t = N.tableOf(idx([['JA1AA', '20m', 'CW']]), 1, 'dxcc', L);
  expect(N.markOf(t, c, 'ja2bb', 7_010_000, 'CW', L)).toEqual({ why: 'band', badge: '40m', text: 'Japan: not worked on 40m' });
  expect(N.markOf(t, c, 'DL1AA', 7_010_000, 'CW', L)).toEqual({ why: 'new', badge: 'NEW', text: 'Fed. Rep. of Germany: never worked' });
  expect(N.markOf(t, c, 'JA2BB', 14_010_000, 'SSB', L)).toBeNull();
  expect(N.markOf(t, cfg({ what: 'zone' }), 'JA2BB', 7_010_000, 'CW', L)).toBeNull(); // (a table for something else)
  expect(N.markOf(null, c, 'JA2BB', 7_010_000, 'CW', L)).toBeNull();
});

it('why, in words', () => {
  const w = (why: N.Why, per: N.Per, what: N.What = 'dxcc', v = 'Japan') => N.whyText(why, what, v, '40m', 'DATA', per);
  expect([w('new', 'band'), w('mode', 'mode'), w('slot', 'slot'), w('confirm', 'slot'), w('confirm', 'any'), w('band', 'band', 'zone', '25'), w('band', 'band', 'state', 'OH')]).toEqual([
    'Japan: never worked',
    'Japan: not worked in Data',
    'Japan: not worked on 40m in Data',
    'Japan: worked on 40m in Data, not confirmed',
    'Japan: worked, not confirmed',
    'Zone 25: not worked on 40m',
    'Ohio: not worked on 40m',
  ]);
});

it('a kept choice made sane', () => {
  expect(N.cleanCfg('x')).toBeUndefined();
  expect(N.cleanCfg({ what: 'moon', modes: [] })).toEqual(N.DEFAULT_CFG);
  expect(N.cleanCfg({ what: 'grid', per: 'any', until: 'confirmed', modes: ['DATA', 'x'] })).toEqual({ what: 'grid', per: 'any', until: 'confirmed', modes: ['DATA'] });
});

describe('the list, narrowed', () => {
  const r = run([['JA1AA', '20m', 'CW']], { spots: [spot('JA1AA', 7_010_000), spot('DL1AA', 14_010_000), spot('DL2BB', 7_020_000), spot('M0ABC', 14_074_000, 'FT8')] });
  const calls = (band: string, words: string) => N.narrow(r.needs, 'dxcc', band, words).map((n) => n.stations.map((s) => s.call).sort().join('+')).sort();
  it('by band: only the stations on it', () => {
    expect(N.bandsOf(r.needs, ['80m', '40m', '20m', '10m'])).toEqual(['40m', '20m']);
    expect([calls('', ''), calls('40m', ''), calls('20m', ''), calls('10m', '')]).toEqual([['DL1AA+DL2BB', 'JA1AA', 'M0ABC'], ['DL2BB', 'JA1AA'], ['DL1AA', 'M0ABC'], []]);
  });
  it('by words: a call, a country, a mode; with the band too', () => {
    expect([calls('', ' dl2 '), calls('', 'japan'), calls('', 'ft8'), calls('20m', 'germany'), calls('40m', 'england')]).toEqual([['DL2BB'], ['JA1AA'], ['M0ABC'], ['DL1AA'], []]);
  });
  it('what was found is left as it was', () => {
    N.narrow(r.needs, 'dxcc', '40m', '');
    expect(calls('', '')).toEqual(['DL1AA+DL2BB', 'JA1AA', 'M0ABC']);
  });
  it('the settings, in words', () => {
    expect([N.cfgText(cfg()), N.cfgText(cfg({ per: 'any', until: 'confirmed' })), N.cfgText(cfg({ per: 'slot', modes: ['CW', 'PHONE'] }))]).toEqual(['not worked on the band', 'not confirmed', 'not worked on the band in the mode, CW and Phone']);
  });
});
