import { afterEach, describe, expect, it, vi } from 'vitest';
import * as O from './openings';
import type { Solar } from './solar';

const H = 3_600_000;
const day = Date.UTC(2026, 11, 24);
/** 24 hours at 0 but for `v` in the hours from a to b (b not included). */
const from = (a: number, b: number, v: number) => Array.from({ length: 24 }, (_, h) => ((h - a + 24) % 24 < (b - a + 24) % 24 ? v : 0));
const flat = (v: number) => Array(24).fill(v) as number[];
const shut = flat(0);

function answer(open: Record<string, number[]>): [O.PathAnswer, O.Way] {
  const names = ['160m', '80m', '60m', '40m', '30m', '20m', '17m', '15m', '12m', '10m'];
  const way: O.Way = {
    long: false,
    km: 5000,
    deg: 290,
    muf: flat(20),
    muf90: flat(16),
    muf10: flat(24),
    bands: names.map((n) => ({ open: { ft8: open[n] ?? shut, cw: shut, ssb: shut }, snr: flat(20), hops: flat(2), up: flat(10) })),
  };
  return [{ month: 12, sunspots: { r12: 90, from: 'noaa' }, bands: names.map((name) => ({ name, mhz: 1 })), ways: [way, { ...way, long: true }] }, way];
}
const say = (open: Record<string, number[]>, now: number) => {
  const [a, w] = answer(open);
  const x = O.answer(O.bandsNow(a, w, 'ft8', now), now);
  return [x.now, x.next, x.band?.name ?? null, x.nextBand?.name ?? null];
};

describe('the words', () => {
  it('for how open, at each edge', () => {
    expect([0, 14.9, 15, 39.9, 40, 69.9, 70, 100].map(O.word)).toEqual(['closed', 'closed', 'poor', 'poor', 'fair', 'fair', 'good', 'good']);
  });

  it('between the hours, over midnight too', () => {
    const v = [...flat(0)];
    v[23] = 100;
    expect(O.openAt(v, day + 23 * H)).toBe(100);
    expect(O.openAt(v, day + 23.5 * H)).toBe(50);
    expect(O.openAt(v, day - 0.25 * H)).toBe(25);
  });
});

describe('openings', () => {
  it('from now when open, else at the next ten minutes; the best said', () => {
    // (12 to 16: 90; over the line, 40, between 11:26 and 16:33)
    const o = O.openings(from(12, 17, 90), day + 9 * H + 7 * 60_000);
    expect(o).toHaveLength(1);
    expect([O.utc(o[0]!.from), O.utc(o[0]!.to), o[0]!.best]).toEqual(['11:30', '16:30', 'good']);
    const now = day + 13 * H + 123_000;
    const p = O.openings(from(12, 17, 90), now);
    expect(p[0]!.from).toBe(now);
    // (and tomorrow's: it begins before the 24 hours are up)
    expect(p).toHaveLength(2);
    expect(O.utc(p[1]!.from)).toBe('11:30');
  });

  it('over midnight in one piece; all day; never', () => {
    const o = O.openings(from(22, 3, 62), day + 20 * H);
    expect(o.map((x) => [O.utc(x.from), O.utc(x.to), x.best])).toEqual([['21:40', '02:20', 'fair']]);
    expect(O.openings(flat(80), day)).toEqual([{ from: day, to: day + 24 * H, best: 'good', bestMs: day }]);
    expect(O.openings(shut, day)).toEqual([]);
  });

  it("not a moment's rise over the line", () => {
    const v = [...shut];
    v[12] = 41;
    expect(O.openings(v, day)).toEqual([]);
  });
});

describe('the answer', () => {
  it('says the best band now, until when, and what opens next', () => {
    const now = day + 10 * H;
    expect(say({ '20m': from(8, 19, 90), '15m': from(14, 18, 90) }, now)).toEqual(['20 m now, good, until about 18:30 UTC', '15 m opens at about 13:30 UTC', '20m', '15m']);
  });

  it('of bands as good as each other, the highest', () => {
    expect(say({ '40m': flat(97), '20m': flat(95), '10m': flat(80) }, day)[0]).toBe('20 m now, good, all day');
  });

  it('prefers a good opening later to a fair one sooner', () => {
    expect(say({ '20m': from(4, 7, 50), '15m': from(10, 14, 90) }, day)).toEqual(['No band is expected to be open now', '15 m opens at about 09:30 UTC', null, '15m']);
    expect(say({ '20m': from(4, 7, 50) }, day)[1]).toBe('20 m opens at about 03:50 UTC (fair)');
  });

  it('a band that shuts and opens again is said to', () => {
    const v = from(8, 13, 62).map((x, h) => (h >= 18 ? 90 : x));
    expect(say({ '20m': v }, day + 10 * H)).toEqual(['20 m now, fair, until about 12:20 UTC', '20 m opens again at about 17:30 UTC', '20m', '20m']);
  });

  it('a poor band is said to be poor; nothing at all, plainly', () => {
    expect(say({ '30m': flat(20) }, day)).toEqual(['30 m now, but poor', '', '30m', null]);
    expect(say({}, day)).toEqual(['No band is expected to be open now', 'Nor in the next 24 hours, with this power, antenna and mode', null, null]);
  });
});

describe("today's sun", () => {
  const solar = (k: number | null, xray: string | null) => ({ wwv: k === null ? null : { k }, xray }) as unknown as Solar;
  it('warned of when it is disturbed, and only then', () => {
    expect(O.todayText(null)).toBe('');
    expect(O.todayText(solar(null, null))).toBe('');
    expect(O.todayText(solar(3, 'C4.1'))).toBe('');
    expect(O.todayText(solar(4, 'B1.0'))).toMatch(/unsettled \(K 4\)/);
    expect(O.todayText(solar(7, 'M2.5'))).toMatch(/storm now \(K 7\).*flare now \(M2\.5\)/);
  });
  it('and what the prediction rests on', () => {
    const [a] = answer({});
    expect(O.basisText(a)).toMatch(/usual December at sunspot number 90 \(NOAA/);
    expect(O.basisText({ ...a, sunspots: { r12: 60, from: 'typical' } })).toMatch(/can’t be reached/);
  });
});

describe('the greyline', () => {
  const london = { lat: 51.5, lon: -0.1 };
  it('dawn and dusk, where they should be', () => {
    // (London, 24 December: sunrise 08:05, sunset 15:55 UTC)
    const g = O.greys(london, day, day + 24 * H);
    expect(g.map((x) => x.dawn)).toEqual([true, false]);
    expect(g[0]!.from).toBeLessThan(day + 8.08 * H);
    expect(g[0]!.to).toBeGreaterThan(day + 8.08 * H);
    expect(g[1]!.from).toBeLessThan(day + 15.92 * H);
    expect(g[1]!.to).toBeGreaterThan(day + 15.92 * H);
    expect(O.sunAt(london, day + 12 * H)).toBeCloseTo(15.1, 0);
  });
  it('none in the polar night or the midnight sun; two running into one another told apart', () => {
    expect(O.greys({ lat: 88, lon: 0 }, day, day + 24 * H)).toEqual([]);
    expect(O.greys({ lat: -88, lon: 0 }, day, day + 24 * H)).toEqual([]);
    const g = O.greys({ lat: 67, lon: 0 }, day, day + 24 * H);
    expect(g.map((x) => x.dawn)).toEqual([true, false]);
  });
  it('both ends at once: the window, or each end’s next', () => {
    // (New Zealand's dawn is about London's dusk, near the solstice an hour or two apart: at the equinox they meet)
    const nz = { lat: -41, lon: 175 };
    const eq = Date.UTC(2026, 2, 21);
    const w = O.greyWindow(london, nz, eq)!;
    expect(w.to - w.from).toBeGreaterThanOrEqual(5 * 60_000);
    expect(w.here.dawn).not.toBe(w.there.dawn);
    expect(O.greyText(london, nz, eq)).toMatch(/^Greyline: your (dawn|dusk) meets their (dawn|dusk), \d\d:\d\d to \d\d:\d\d UTC/);
    expect(O.greyText(london, { lat: 40, lon: -75 }, day)).toMatch(/never at both ends at once today \(your next dawn/);
    expect(O.greyText({ lat: 88, lon: 0 }, { lat: -88, lon: 0 }, day)).toMatch(/neither end/);
    for (const p of [{ lat: 90, lon: 0 }, { lat: -90, lon: 180 }, { lat: 0, lon: -180 }]) expect(O.greyText(london, p, day)).not.toMatch(/NaN|undefined/);
  });
});

describe('the map’s bytes', () => {
  const r = { month: 12, sunspots: { r12: 90, from: 'noaa' as const }, bands: [], hour: 0, bearings: 4, km: [100, 200, 400], open: [] };
  // (north: 0 50 100; east: 100s; south and west: 0)
  const open = new Uint8Array([0, 50, 100, 100, 100, 100, 0, 0, 0, 0, 0, 0]);
  it('read between distances and bearings, round north, past either end', () => {
    expect(O.reachAt(r, open, 200, 0)).toBe(50);
    expect(O.reachAt(r, open, 150, 0)).toBe(25);
    expect(O.reachAt(r, open, 200, 45)).toBe(75);
    expect(O.reachAt(r, open, 200, 315)).toBe(25);
    expect(O.reachAt(r, open, 200, 720)).toBe(50);
    expect(O.reachAt(r, open, 0, 0)).toBe(0);
    expect(O.reachAt(r, open, 99_999, 0)).toBe(100);
    expect(O.reachAt(r, open, 200, 359.999999)).toBeCloseTo(50, 3);
  });
});

describe('asking the server', () => {
  afterEach(() => vi.unstubAllGlobals());
  it('for the path, with everything asked about; its refusal passed on', async () => {
    const urls: string[] = [];
    vi.stubGlobal('fetch', async (u: string) => (urls.push(u), new Response('{"month":12}')));
    await O.fetchPath({ lat: 51.5, lon: -0.123 }, { lat: -33, lon: 151 }, { watts: 100, antenna: 'beam20' });
    await O.fetchReach({ lat: 51.5, lon: 0 }, { watts: 5, antenna: 'wire10' }, 'cw', null);
    await O.fetchReach({ lat: 51.5, lon: 0 }, { watts: 5, antenna: 'wire10' }, 'cw', 0);
    expect(urls).toEqual([
      '/api/prop/path?from=51.50,-0.12&to=-33.00,151.00&watts=100&antenna=beam20',
      '/api/prop/reach?from=51.50,0.00&watts=5&antenna=wire10&mode=cw',
      '/api/prop/reach?from=51.50,0.00&watts=5&antenna=wire10&mode=cw&hour=0',
    ]);
    vi.stubGlobal('fetch', async () => new Response('{"error":"no such antenna"}', { status: 400 }));
    await expect(O.fetchPath({ lat: 0, lon: 0 }, { lat: 1, lon: 1 }, { watts: 1, antenna: 'wire5' })).rejects.toThrow('no such antenna');
    vi.stubGlobal('fetch', async () => new Response('<html>', { status: 502 }));
    await expect(O.fetchPath({ lat: 0, lon: 0 }, { lat: 1, lon: 1 }, { watts: 1, antenna: 'wire5' })).rejects.toThrow('502');
  });
});
