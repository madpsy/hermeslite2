// The programmes' feeds asked by the page (their answers saved from the real ones, the network a stand-in), and the
// filters: the list, the labels and the counts agreeing, whatever they're drawn from.

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
// (the watchlist's stars aren't looked at here)
vi.mock('./Watching', () => ({ WantStar: () => null }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {} });
});

import { renderToStaticMarkup } from 'react-dom/server';
import { useStore } from '../store';
import * as cty from '../engine/cty';
import * as LB from '../engine/logbook';
import { EMPTY_INDEX, lookupOf } from '../engine/logfields';
import * as F from '../engine/spotfilter';
import * as S from '../engine/spots';
import { FilteredDot, SpotsButton, SpotsDialog } from './Spots';
import * as spotsctl from './spotsctl';

const seed = (o: object) => {
  useStore.setState(o as never);
  Object.assign(useStore.getInitialState(), o);
};
const seedLog = (o: object) => {
  LB.useLog.setState(o as never);
  Object.assign(LB.useLog.getInitialState(), o);
};
const st = () => useStore.getState();
const calls = () => st().spots.map((s) => s.call).sort();
const at = () => Math.floor(Date.now() / 1000) - 60;

const wwff = (activator: string, o: object = {}) => ({ activator, frequency_khz: 7016, mode: 'CW', reference: 'DLFF-0413', reference_name: 'Schwansener See', remarks: '', spotter: 'PE5TT', spot_time: at(), ...o });
const sota = (activatorCallsign: string, o: object = {}) => ({ timeStamp: new Date(at() * 1000).toISOString(), activatorCallsign, callsign: 'S50TD', comments: '', frequency: 14.285, mode: 'SSB', summitCode: '9A/PH-029', summitName: 'Žbevnica', type: 'NORMAL', ...o });
const pota = (activator: string) => ({ activator, frequency: '14040', mode: 'CW', reference: 'US-0001', spotTime: new Date().toISOString().slice(0, 19), spotter: 'K2ABC', comments: '', name: 'Acadia' });

let asked: { url: string; init: RequestInit }[] = [];
let answers: Record<string, () => Response | Promise<Response>> = {};
const json = (v: unknown, status = 200) => () => new Response(typeof v === 'string' ? v : JSON.stringify(v), { status });

beforeEach(() => {
  asked = [];
  answers = {};
  vi.stubGlobal('fetch', async (url: string, init: RequestInit) => {
    asked.push({ url, init });
    const a = Object.entries(answers).find(([k]) => url.includes(k));
    if (!a) throw new Error(`asked of a real service: ${url}`);
    return a[1]();
  });
  seed({ spots: [], spotErr: {}, spotCfg: { ...S.CFG_DEFAULTS, cluster: false }, spotsOpen: true, access: 'full', scan: null, layout: { panes: [] }, selectedRx: null, receivers: {} });
  seedLog({ books: [], lookup: lookupOf(EMPTY_INDEX), version: 0 });
});
afterEach(() => {
  vi.unstubAllGlobals();
  cty.setTable(null);
});

describe('WWFF', () => {
  it('its spots while it’s on, asked of the server', async () => {
    answers['source=wwff'] = json([wwff('DL3LJ'), wwff('KB3WAV', { remarks: 'QRT' })]);
    spotsctl.setCfg({ wwff: true });
    await spotsctl.askFeed('wwff');
    expect(calls()).toEqual(['DL3LJ']);
    expect(asked).toHaveLength(1);
    expect(asked[0]).toMatchObject({ url: '/api/spots/activators?source=wwff' });
    // (the next answer takes the last one's place)
    answers['source=wwff'] = json([wwff('OK1COW/P')]);
    await spotsctl.askFeed('wwff');
    expect(calls()).toEqual(['OK1COW/P']);
    // (off: they go, and nothing more is asked)
    spotsctl.setCfg({ wwff: false });
    expect(calls()).toEqual([]);
    await spotsctl.askFeed('wwff');
    expect(asked).toHaveLength(2);
  });

  it('down, malformed or empty: said, the last spots kept till they expire', async () => {
    spotsctl.setCfg({ wwff: true });
    answers['source=wwff'] = json([wwff('DL3LJ')]);
    await spotsctl.askFeed('wwff');
    const bad: [() => Response | Promise<Response>, RegExp][] = [
      [json('WWFF answered HTTP 503', 502), /^WWFF answered HTTP 503$/],
      [json('', 500), /^WWFF: 500$/],
      [json('<html>'), /./],
      [json({ error: 'x' }), /isn’t a list/],
      [() => Promise.reject(new Error('Failed to fetch')), /Failed to fetch/],
    ];
    for (const [a, why] of bad) {
      answers['source=wwff'] = a;
      await spotsctl.askFeed('wwff');
      expect(st().spotErr.wwff).toMatch(why);
      expect(calls()).toEqual(['DL3LJ']);
    }
    answers['source=wwff'] = json([]);
    await spotsctl.askFeed('wwff');
    expect(st().spotErr.wwff).toBe('');
    expect(calls()).toEqual([]);
  });

  it('switched off while the answer is on its way: not put in', async () => {
    spotsctl.setCfg({ wwff: true });
    let give!: (r: Response) => void;
    answers['source=wwff'] = () => new Promise((r) => (give = r));
    const p = spotsctl.askFeed('wwff');
    spotsctl.setCfg({ wwff: false });
    give(new Response(JSON.stringify([wwff('DL3LJ')])));
    await p;
    expect(calls()).toEqual([]);
  });

  it('leaves the other sources’ spots', async () => {
    answers['source=pota'] = json([pota('K1ABC')]);
    answers['source=wwff'] = json([wwff('DL3LJ')]);
    spotsctl.setCfg({ wwff: true, pota: true });
    await spotsctl.askFeed('pota');
    await spotsctl.askFeed('wwff');
    expect(calls()).toEqual(['DL3LJ', 'K1ABC']);
  });
});

describe('SOTA', () => {
  it('asked of the server only, its newest list in place of the last', async () => {
    spotsctl.setCfg({ sota: true });
    answers['source=sota'] = json([sota('9A/S50TD')]);
    await spotsctl.askFeed('sota');
    expect(calls()).toEqual(['9A/S50TD']);
    answers['source=sota'] = json([sota('EB2GKK/P')]);
    await spotsctl.askFeed('sota');
    expect(calls()).toEqual(['EB2GKK/P']);
    expect(asked.map((a) => a.url)).toEqual(['/api/spots/activators?source=sota', '/api/spots/activators?source=sota']);
  });

  it('off: nothing is asked of it; and it’s offered', async () => {
    await spotsctl.askFeed('sota');
    expect(asked).toEqual([]);
    expect(renderToStaticMarkup(<SpotsDialog />)).toContain('>SOTA<');
  });

  it('its address retired: said, its old spots gone, and asked again until it has spots', async () => {
    spotsctl.setCfg({ sota: true });
    const gone = { activatorCallsign: 'DEPRECATED', summitCode: 'DEPRECATED', comments: 'This API endpoint is deprecated.', frequency: '', mode: '', timeStamp: new Date().toISOString() };
    answers['source=sota'] = json([sota('9A/S50TD')]);
    await spotsctl.askFeed('sota');
    answers['source=sota'] = json([gone]);
    await spotsctl.askFeed('sota');
    expect([calls(), st().spotErr.sota]).toEqual([[], 'SOTA has retired the address hl2trx asks: a newer version is needed']);
    answers['source=sota'] = json([gone, sota('EB2GKK/P')]);
    await spotsctl.askFeed('sota');
    expect([calls(), st().spotErr.sota]).toEqual([['EB2GKK/P'], '']);
    // (nobody on a summit is an ordinary answer)
    answers['source=sota'] = json([]);
    await spotsctl.askFeed('sota');
    expect([calls(), st().spotErr.sota]).toEqual([[], '']);
  });

  it('asked every 3 minutes while it’s on, whatever fails', async () => {
    vi.useFakeTimers();
    try {
      spotsctl.setCfg({ sota: true, tci: false });
      answers['source=sota'] = json('SOTA answered HTTP 503', 502);
      const stop = spotsctl.run();
      const n = () => asked.filter((a) => a.url.includes('sota')).length;
      await vi.advanceTimersByTimeAsync(179_000);
      expect(n()).toBe(1);
      await vi.advanceTimersByTimeAsync(181_000);
      expect(n()).toBe(3);
      expect(st().spotErr.sota).toBe('SOTA answered HTTP 503');
      stop();
      await vi.advanceTimersByTimeAsync(400_000);
      expect(n()).toBe(3);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe('the filters', () => {
  const spot = (call: string, khz: number, mode: string, o: Partial<S.Spot> = {}): S.Spot => ({ source: 'cluster', call, hz: khz * 1000, mode, comment: '', spotter: 'G4XYZ', timeMs: Date.now(), expiresMs: Date.now() + 1e6, argb: 0, ...o });
  const day = Date.now() - (Date.now() % 86_400_000);
  const spots = [
    spot('DK2XYZ', 14_025, 'CW'),
    spot('DK2XYZ', 14_074, 'FT8'),
    spot('DK2XYZ', 14_030, 'CW', { source: 'pota', ref: 'DE-0001' }),
    spot('DL1ABC', 14_026, 'CW'),
    spot('DL1ABC', 7_026, 'CW', { spotter: 'JA1XX-#' }),
    spot('JA1ABC', 14_200, 'SSB'),
    spot('ZZ1ZZ', 14_201, 'SSB'),
    spot('Radio X', 6_000, 'AM', { source: 'eibi' }),
  ];
  const set = (p: Partial<F.SpotFilter>) => {
    spotsctl.setCfg({ filter: F.choose(F.FILTER_DEFAULTS, p) });
    seed({ spotCfg: st().spotCfg });
  };
  /** Shown: as the panes and the drum take them, checked against what the list draws and what the counts say. */
  const shown = (): string[] => {
    const s = spotsctl.shown();
    const page = renderToStaticMarkup(<SpotsDialog />);
    const rows = [...page.matchAll(/spots-f">([\d.]+)<\/span><span class="spots-c"[^>]*>([^<]+)/g)].map((m) => `${m[2]} ${Number(m[1])}`);
    const out = s.map((x) => `${x.call} ${x.hz / 1000}`);
    expect(rows.sort()).toEqual([...out].sort());
    const hidden = spots.length - s.length;
    if (F.filtering(st().spotCfg.filter)) expect(page).toContain(hidden ? `${hidden} of ${spots.length} spots hidden` : 'No spots hidden now');
    return out;
  };
  beforeEach(() => {
    localStorage.setItem('hl2trx.spotScope', 'all');
    cty.setTable(cty.parse('Fed. Rep. of Germany:     14:  28:  EU:   51.00:   -10.00:    -1.0:  DL:\n    DA,DB,DC,DD,DE,DF,DG,DH,DI,DJ,DK,DL,DM,DN,DO,DP,DQ,DR;\nJapan:                    25:  45:  AS:   36.40:  -138.38:    -9.0:  JA:\n    JA,JE,JF,JG,JH,JI,JJ,JK,JL,JM,JN,JO,JP,JQ,JR,JS;\nEngland:                  14:  27:  EU:   52.77:     1.47:     0.0:  G:\n    G;\n'));
    // (worked yesterday on 20 m CW)
    seedLog({ books: [{ id: 7, name: 'Main', station_call: '' }], lookup: lookupOf({ ...EMPTY_INDEX, version: 1, id: [1], book: [7], call: ['DK2XYZ'], at: [day - 3_600_000], band: ['20m'], mode: ['CW'], grid: [''] } as never), version: 1 });
    seed({ spots, spotCfg: { ...S.CFG_DEFAULTS, pota: true, eibi: true } });
  });

  it('none: all, and no sign of any', () => {
    expect(shown()).toHaveLength(spots.length);
    expect(spotsctl.shown()).toBe(st().spots);
    expect(renderToStaticMarkup(<SpotsButton />)).toContain('aria-label="Spots (8)"');
    expect(renderToStaticMarkup(<FilteredDot />)).toBe('');
    expect(renderToStaticMarkup(<SpotsDialog />)).not.toContain('hidden</b>');
  });

  it.each([
    ['worked on the band; an activator worked another day is new again', { worked: 'band' }, ['DK2XYZ 14030', 'DL1ABC 14026', 'DL1ABC 7026', 'JA1ABC 14200', 'ZZ1ZZ 14201', 'Radio X 6000']],
    ['worked on the band in the mode', { worked: 'mode' }, ['DK2XYZ 14074', 'DK2XYZ 14030', 'DL1ABC 14026', 'DL1ABC 7026', 'JA1ABC 14200', 'ZZ1ZZ 14201', 'Radio X 6000']],
    ['needed', { needed: true }, ['DK2XYZ 14074', 'DL1ABC 7026', 'JA1ABC 14200', 'Radio X 6000']],
    ['in Asia', { conts: ['AS'] }, ['JA1ABC 14200', 'Radio X 6000']],
    ['heard in Asia', { de: ['AS'] }, ['DL1ABC 7026', 'Radio X 6000']],
    ['phone', { modes: ['PHONE'] }, ['JA1ABC 14200', 'ZZ1ZZ 14201', 'Radio X 6000']],
    ['40 m CW', { bands: ['40m'], modes: ['CW'] }, ['DL1ABC 7026', 'Radio X 6000']],
    ['nothing left but the broadcaster', { bands: ['160m'] }, ['Radio X 6000']],
  ] as [string, Partial<F.SpotFilter>, string[]][])('%s', (_, p, want) => {
    set(p);
    expect(shown()).toEqual(want);
    const b = renderToStaticMarkup(<SpotsButton />);
    expect(b).toContain(`${want.length} of 8`);
    expect(b).toContain('filtering');
    expect(renderToStaticMarkup(<FilteredDot />)).toContain('filter');
  });

  it('today’s QSO hides the activator too', () => {
    seedLog({ lookup: lookupOf({ ...EMPTY_INDEX, version: 2, id: [1], book: [7], call: ['DK2XYZ'], at: [Date.now()], band: ['20m'], mode: ['CW'], grid: [''] } as never), version: 2 });
    set({ worked: 'band' });
    expect(shown()).not.toContain('DK2XYZ 14030');
  });

  it('Show all, and Filter again', () => {
    set({ modes: ['PHONE'] });
    spotsctl.filterOn(false);
    seed({ spotCfg: st().spotCfg });
    expect(shown()).toHaveLength(8);
    expect(renderToStaticMarkup(<SpotsDialog />)).toContain('Filter again: only Phone');
    spotsctl.filterOn(true);
    seed({ spotCfg: st().spotCfg });
    expect(shown()).toHaveLength(3);
  });

  it('without a logbook or the country table, what needs them hides nothing', () => {
    seedLog({ books: [] });
    set({ worked: 'band', needed: true });
    expect(shown()).toHaveLength(8);
    seedLog({ books: [{ id: 7, name: 'Main', station_call: '' }] });
    cty.setTable(null);
    set({ needed: true, conts: ['AS'], de: ['AS'] });
    expect(shown()).toHaveLength(8);
  });

  it('what each hides, on its own', () => {
    set({ modes: ['PHONE'], conts: ['AS'] });
    expect(spotsctl.hiddenBy(spots, st().spotCfg.filter)).toMatchObject({ modes: 5, conts: 6, bands: 0, worked: 0, needed: 0, de: 0 });
  });

  it('the same list while nothing changes, another when a QSO is logged', () => {
    set({ worked: 'band' });
    const was = spotsctl.shown();
    expect(spotsctl.shown()).toBe(was);
    seedLog({ lookup: lookupOf(EMPTY_INDEX), version: 3 });
    expect(spotsctl.shown()).not.toBe(was);
  });

  it('a split said in the list', () => {
    seed({ spots: [spot('3Y0K', 14_023, 'CW', { comment: 'up 2', splitHz: 14_025_000 })] });
    const page = renderToStaticMarkup(<SpotsDialog />);
    expect(page).toContain('<span class="spots-up">UP 2</span>');
    expect(page).toContain('Listens on 14025.0 kHz: click to tune and set split');
  });
});
