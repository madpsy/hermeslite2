import { beforeEach, describe, expect, it, vi } from 'vitest';
import { age, clicked, layout, lookup, ready, subscription, useQrz, WIN } from './qrz';
import { useWindows } from './windows';

const REC = {
  call: 'G4ABC',
  fname: 'Joe',
  name: 'Bloggs',
  nickname: 'Joe B',
  addr1: '1 High St',
  addr2: 'Glasgow',
  zip: 'G1 1AA',
  country: 'Scotland',
  grid: 'IO75TV',
  lat: '55.86',
  lon: '-4.25',
  cqzone: '14',
  ituzone: '27',
  dxcc: '279',
  land: 'Scotland',
  lotw: '1',
  eqsl: '0',
  mqsl: '1',
  qslmgr: 'DIRECT',
  email: 'joe@example.com',
  url: 'https://example.com',
  born: '1960',
  GMTOffset: '0',
  DST: 'Y',
  class: 'Full',
};

describe('a QRZ.com record laid out', () => {
  it('name, address, and the rows QRZ gave, with the distance from here', () => {
    const now = Date.UTC(2026, 11, 11, 13, 45);
    const l = layout(REC, 'IO91', now);
    expect(l.name).toBe('Joe Bloggs');
    expect(l.address).toEqual(['1 High St', 'Glasgow', 'G1 1AA', 'Scotland']);
    const row = (k: string) => l.rows.find((r) => r.label === k);
    expect(row('Nickname')?.value).toBe('Joe B');
    expect(row('From here')?.value).toMatch(/^5\d\d km at 3[23]\d°$/); // (Glasgow from IO91: about 550 km, NNW)
    expect(row('Zones')?.value).toBe('CQ 14 · ITU 27');
    expect(row('Country')?.value).toBe('Scotland · DXCC 279');
    expect(row('QSL')?.value).toBe('via DIRECT · LoTW · by post');
    expect(row('Email')?.href).toBe('mailto:joe@example.com');
    expect(row('Web')?.href).toBe('https://example.com');
    expect(row('Born')?.value).toBe('1960 (66)');
    expect(row('Local time')?.value).toBe('13:45 (UTC+0, an hour on in summer)');
    expect(row('Licence')?.value).toBe('class Full');
  });
  it('only what is there; no distance without our locator; a web address only as a link when it is one', () => {
    const l = layout({ call: 'K1ABC', grid: 'FN42', url: 'javascript:alert(1)' }, '');
    expect(l.name).toBe('');
    expect(l.address).toEqual([]);
    expect(l.rows.map((r) => r.label)).toEqual(['Locator', 'Web']);
    expect(l.rows[1]!.href).toBeUndefined();
    // the locator alone gives the distance when there's no position
    expect(layout({ grid: 'FN42' }, 'IO91').rows.some((r) => r.label === 'From here')).toBe(true);
  });
  it('ages, subscriptions, readiness', () => {
    const now = 1_000_000_000_000;
    expect([age(now - 30_000, now), age(now - 20 * 60_000, now), age(now - 5 * 3600_000, now), age(now - 3 * 86_400_000, now)]).toEqual([
      'just now',
      '20 min ago',
      '5 h ago',
      '3 days ago',
    ]);
    expect(subscription('non-subscriber')).toMatch(/no XML subscription/);
    expect(subscription('Wed Jan 1 2027')).toBe('XML subscription until Wed Jan 1 2027');
    expect([ready(null), ready({ user: 'm9psy', passwordSet: false }), ready({ user: 'm9psy', passwordSet: true })]).toEqual([false, false, true]);
  });
});

describe('lookups', () => {
  beforeEach(() => {
    useQrz.setState({ current: null, history: [] });
    useWindows.setState({ els: {} });
  });

  it('a later lookup wins over an earlier slower one; clicked calls look up only while the window is open', async () => {
    const answers: Record<string, () => void> = {};
    const fetchMock = vi.fn((url: string) => {
      const call = new URL(url, 'http://x').searchParams.get('call')!;
      return new Promise((res) => {
        answers[call] = () => res({ ok: true, json: async () => ({ found: true, result: { record: { call }, at_ms: 1 } }) });
      });
    });
    vi.stubGlobal('fetch', fetchMock);
    clicked('G4ABC'); // (window closed: nothing)
    expect(fetchMock).not.toHaveBeenCalled();
    useWindows.setState({ els: { [WIN]: null } });
    const a = lookup('g4abc');
    clicked('DL1XYZ');
    expect(useQrz.getState().current).toEqual({ call: 'DL1XYZ', state: 'loading' });
    answers.DL1XYZ!();
    await new Promise((r) => setTimeout(r, 0));
    answers.G4ABC!();
    await a;
    expect(useQrz.getState().current?.call).toBe('DL1XYZ');
    expect(useQrz.getState().current?.state).toBe('found');
    expect(useQrz.getState().history).toEqual(['DL1XYZ', 'G4ABC']);
    vi.unstubAllGlobals();
  });

  it('not found, and errors, say so', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => ({ ok: true, json: async () => ({ found: false }) })));
    await lookup('ZZ9ZZZ');
    expect(useQrz.getState().current).toEqual({ call: 'ZZ9ZZZ', state: 'none' });
    vi.stubGlobal('fetch', vi.fn(async () => ({ ok: false, status: 502, json: async () => ({ error: 'no QRZ.com account: set one in Radios' }) })));
    await lookup('G4ABC', true);
    expect(useQrz.getState().current).toEqual({ call: 'G4ABC', state: 'error', error: 'no QRZ.com account: set one in Radios' });
    vi.unstubAllGlobals();
  });
});

describe('the map', () => {
  it('where a record puts the station: its position, else its locator', async () => {
    const { whereIs } = await import('./qrz');
    expect(whereIs({ lat: '55.86', lon: '-4.25', grid: 'JO01' })).toEqual({ lat: 55.86, lon: -4.25 });
    const g = whereIs({ lat: '0', lon: '0', grid: 'IO91' })!;
    expect(Math.floor(g.lat)).toBe(51);
    expect(whereIs({})).toBeNull();
  });
  it('the great circle: ends where it should, one line across the date line', async () => {
    const { greatCircle } = await import('./qrz');
    const p = greatCircle({ lat: 51.5, lon: -0.1 }, { lat: 40.7, lon: -74 });
    expect(p[0]![0]).toBeCloseTo(51.5, 6);
    expect(p[64]![1]).toBeCloseTo(-74, 6);
    // London to New York goes north of both (over the Atlantic near 52°+)
    expect(Math.max(...p.map((x) => x[0]))).toBeGreaterThan(51.5);
    // Japan to Alaska: no jump of more than a few degrees between points
    const q = greatCircle({ lat: 35.7, lon: 139.7 }, { lat: 61.2, lon: -149.9 });
    for (let i = 1; i < q.length; i++) expect(Math.abs(q[i]![1] - q[i - 1]![1])).toBeLessThan(10);
  });
});
