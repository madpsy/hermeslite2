import { describe, expect, it } from 'vitest';
import * as D from './dxped';
import type { Entity } from './cty';
import type { Index } from './logfields';

const NOW = Date.UTC(2026, 8, 7, 12, 0, 0); // 2026-09-07T12:00:00Z
const day = (n: number) => Math.floor(NOW / 1000) + n * 86400;
const op = (o: Partial<D.Dxped>): D.Dxped => ({ call: 'V51WH', prefixOnly: false, entity: 'Namibia', startUnix: day(-1), endUnix: day(1), dates: '', active: false, info: '', ...o });
const ent = (name: string, lat: number, lon: number, iso2 = 'xx'): Entity => ({ name, iso2, prefix: '', continent: 'OC', cq: 0, itu: 0, lat, lon, utc: 0, wae: false });
const feed = (o: Partial<D.Feed>): D.Feed => ({ entries: [], loading: false, error: null, stale: false, lastError: null, loadedMs: 0, loaded: true, at: 0, ...o });

describe('the list', () => {
  it('takes only rows with a call, and the server’s account of its fetch', () => {
    const c = D.clean({ entries: [op({}), { call: '' }, null, 'x', { nocall: 1 }], stale: true, lastError: 'HTTP 500', loadedMs: 5 });
    expect(c.entries.map((e) => e.call)).toEqual(['V51WH']);
    expect([c.stale, c.lastError, c.loadedMs, c.loaded]).toEqual([true, 'HTTP 500', 5, false]);
    expect(D.clean({ loaded: true }).loaded).toBe(true);
    expect(D.clean(null)).toEqual({ entries: [], stale: false, lastError: null, loadedMs: 0, loaded: false });
  });

  it('says when it can’t be trusted, and how', () => {
    expect(D.notice(feed({ loading: true, error: 'x' }))).toBeNull();
    expect(D.notice(feed({ entries: [op({})] }))).toBeNull();
    // (not fetched yet: said, not "nothing on")
    expect(D.notice(feed({ loaded: false }))!.text).toMatch(/hasn’t fetched/);
    expect(D.notice(feed({ error: 'HTTP 502' }))?.tone).toBe('warn');
    // (nothing loaded because the server can't reach the feed: not "nothing on")
    expect(D.notice(feed({ loaded: false, lastError: 'no DNS' }))).toMatchObject({ tone: 'warn' });
    expect(D.notice(feed({ loaded: false, lastError: 'no DNS' }))!.text).toMatch(/isn't the same as nothing/);
    // (a list kept, old: dated)
    expect(D.notice(feed({ entries: [op({})], stale: true, loadedMs: NOW - 4 * 86400_000 }), NOW)).toEqual({ tone: 'tight', text: 'This list is 4 days old: the server hasn\'t managed to refresh it.' });
    expect(D.notice(feed({ entries: [op({})], lastError: 'x' }), NOW)!.text).toMatch(/may be out of date/);
  });

  it('ages in one unit', () => {
    expect([D.ageLabel(60_000), D.ageLabel(40 * 60_000), D.ageLabel(6 * 3600_000), D.ageLabel(47 * 3600_000), D.ageLabel(4 * 86400_000)]).toEqual(['1 minute', '40 minutes', '6 hours', '47 hours', '4 days']);
  });

  it('lists those on the air, or all, soonest first then ending first', () => {
    const rows = [op({ call: 'LATER', startUnix: day(10), endUnix: day(12) }), op({ call: 'B', startUnix: day(-2), endUnix: day(5) }), op({ call: 'A', startUnix: day(-2), endUnix: day(3) }), op({ call: 'OVER', startUnix: day(-9), endUnix: day(-3) })];
    expect(D.visible(rows, false, NOW).map((e) => e.call)).toEqual(['A', 'B']);
    expect(D.visible(rows, true, NOW).map((e) => e.call)).toEqual(['OVER', 'A', 'B', 'LATER']);
    // (both days of the run are in)
    expect(D.isActive(op({ startUnix: day(0), endUnix: day(0) }), NOW)).toBe(true);
    expect(D.key(op({ call: 'TF', startUnix: 5 }))).toBe('TF|5');
  });

  it('says where in its run, in days', () => {
    const t = Math.floor(NOW / 1000);
    expect(D.runLabel(op({ startUnix: t + 3600, endUnix: t + 9 * 86400 }), NOW)).toBe('starts tomorrow');
    expect(D.runLabel(op({ startUnix: t + 3 * 86400, endUnix: t + 9 * 86400 }), NOW)).toBe('starts in 3 days');
    expect(D.runLabel(op({ startUnix: t - 86400, endUnix: t + 3600 }), NOW)).toBe('last day');
    expect(D.runLabel(op({ startUnix: t - 86400, endUnix: t + 86400 + 60 }), NOW)).toBe('ends tomorrow');
    expect(D.runLabel(op({ startUnix: t - 86400, endUnix: t + 5 * 86400 + 60 }), NOW)).toBe('5 days left');
    expect(D.runLabel(op({ startUnix: t - 9 * 86400, endUnix: t - 1 }), NOW)).toBe('finished');
  });

  it('bands shortened, the call to listen for, a page only when http', () => {
    expect(D.bandLabel(['160m', '80m', '40m', '30m', '20m', '17m'])).toBe('160m 80m 40m 30m +2');
    expect(D.bandLabel(['20m'])).toBe('20m');
    expect(D.bandLabel(undefined)).toBe('');
    expect(D.listenFor(op({ call: 'J38LD', operatingCalls: ['J38LD', 'J38DX'] }))).toEqual({ call: 'J38LD', more: 1, known: true });
    expect(D.listenFor(op({ call: 'HK0', prefixOnly: true }))).toEqual({ call: 'HK0', more: 0, known: false });
    expect(D.websiteOf(op({ website: ' https://oh7o.com/p29yy/ ' }))).toBe('https://oh7o.com/p29yy/');
    expect(D.websiteOf(op({ website: 'javascript:alert(1)' }))).toBe('');
  });
});

describe('where it is', () => {
  it('matches an entity’s name however it’s spelled, and only a whole name', () => {
    const all = [ent('Lord Howe Island', -31.55, 159.08), ent('Peter 1 Island', -68.77, -90.58), ent('Antigua & Barbuda', 17.07, -61.8), ent('Dem. Rep. of the Congo', -3, 23)];
    expect(D.entityNamed('Lord Howe I', all)?.name).toBe('Lord Howe Island');
    expect(D.entityNamed('Peter I', all)?.name).toBe('Peter 1 Island');
    expect(D.entityNamed('Dem Rep Congo', all)?.name).toBe('Dem. Rep. of the Congo');
    expect(D.entityNamed('Antigua', all)).toBeNull();
    expect(D.entityNamed('', all)).toBeNull();
  });

  const table: Record<string, Entity> = { V51WH: ent('Namibia', -22, 17, 'na'), VK2LHW: ent('Australia', -25, 135, 'au'), P29YY: ent('Papua New Guinea', -9, 147, 'pg'), V26JJ: ent('Antigua & Barbuda', 17.07, -61.8, 'ag') };
  const named: Record<string, Entity> = { 'Lord Howe I': ent('Lord Howe Island', -31.55, 159.08, 'au'), 'Papua New Guinea': table.P29YY!, Namibia: table.V51WH! };
  const lookup = (c: string) => table[c] ?? null;
  const byName = (n: string) => named[n] ?? null;

  it('a locator beats the entity named, which beats the call', () => {
    expect(D.place(op({ call: 'V51WH', entity: 'Namibia' }), '', lookup, byName)).toMatchObject({ country: 'Namibia', by: 'callsign', at: { lat: -22, lon: 17 } });
    // (VK2LHW is on Lord Howe, not mainland Australia)
    expect(D.place(op({ call: 'VK2LHW', entity: 'Lord Howe I' }), '', lookup, byName)).toMatchObject({ country: 'Lord Howe Island', by: 'entity', at: { lat: -31.55 } });
    const p = D.place(op({ call: 'P29YY', entity: 'Papua New Guinea', grid: 'QI57jk' }), '', lookup, byName);
    expect(p.by).toBe('grid');
    expect(p.at!.lat).toBeCloseTo(-2.56, 1);
    expect(p.at!.lon).toBeCloseTo(150.79, 1);
    // (a shorthand of the list's own: the call's)
    expect(D.place(op({ call: 'V26JJ', entity: 'Antigua' }), '', lookup, byName)).toMatchObject({ country: 'Antigua & Barbuda', by: 'callsign' });
    // (nothing known: its own name, unplaced)
    expect(D.place(op({ call: 'ZZ9', entity: 'Atlantis' }), '', lookup, byName)).toMatchObject({ country: 'Atlantis', known: false, at: null, by: '' });
  });

  it('distance and beam from our locator, none without one', () => {
    expect(D.place(op({}), '', lookup, byName).km).toBeNull();
    const p = D.place(op({}), 'IO91wm', lookup, byName);
    expect(p.km).toBeGreaterThan(8000);
    expect(D.beamLabel(p)).toMatch(/^[\d,]+ km · [NESW]+ \d{3}°$/);
    expect(D.beamLabel(D.place(op({}), '', lookup, byName))).toBe('');
    expect(D.placedBy(op({ grid: 'QI57jk' }), { ...p, by: 'grid' })).toBe('from the locator QI57jk in the announcement');
  });
});

describe('can we work it, do we need it', () => {
  it('in reach when a band is in the HL2’s range or a transverter’s, or none was said', () => {
    const hl2: [number, number][] = [D.HL2_HZ];
    expect(D.inRange(['20m', '6m'], hl2)).toBe(true);
    expect(D.inRange(['6m', '2m'], hl2)).toBe(false);
    expect(D.inRange(['2m'], [...hl2, [144e6, 148e6]])).toBe(true);
    expect(D.inRange(undefined, hl2)).toBe(true);
  });

  it('the entities and bands the logbooks have worked; what it still needs', () => {
    const idx: Index = { version: 1, id: [1, 2, 3], book: [1, 1, 2], call: ['V51A', 'V51B', 'G4ABC'], at: [0, 0, 0], band: ['20M', '40m', '20m'], mode: ['', '', ''], grid: ['', '', ''] };
    const lk = (c: string) => (c.startsWith('V5') ? ent('Namibia', -22, 17) : c.startsWith('G') ? ent('England', 52, -1) : null);
    const w = D.workedEntities(idx, lk);
    expect([...w.get('Namibia')!].sort()).toEqual(['20m', '40m']);
    const at = (country: string, known = true): D.Place => ({ country, known, iso2: '', continent: '', at: null, by: '', km: null, deg: null });
    expect(D.need(at('Namibia'), ['20m', '17m', '40m'], w)).toEqual({ kind: 'bands', bands: ['17m'] });
    expect(D.need(at('Namibia'), ['20m'], w)).toEqual({ kind: 'none', bands: [] });
    expect(D.need(at('Guyana'), ['20m'], w)).toEqual({ kind: 'new', bands: ['20m'] });
    expect(D.need(at('Atlantis', false), ['20m'], w).kind).toBe('?');
  });
});
