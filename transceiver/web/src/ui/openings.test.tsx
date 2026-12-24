// The openings window: what's asked for and found, going to a band, the chart and the map's words. (The server's
// answers and the receiver are stand-ins.)

import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
const station = vi.hoisted(() => ({ call: '', locator: '' }));
vi.mock('../engine/station', async (orig) => ({ ...(await orig<typeof import('../engine/station')>()), useStation: () => station }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), clear: () => mem.clear(), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, focus: () => {}, addEventListener: () => {}, removeEventListener: () => {} });
  g.document = { baseURI: 'https://hl2trx.local:8443/' };
});

import { renderToStaticMarkup } from 'react-dom/server';
import { create, type MessageInitShape } from '@bufbuild/protobuf';
import { useStore } from '../store';
import * as cty from '../engine/cty';
import * as Q from '../engine/qrz';
import * as grids from '../engine/grids';
import * as D from '../engine/dock';
import * as O from '../engine/openings';
import * as P from '../engine/prefs';
import { Mode, ReceiverParamsSchema, ReceiverStateSchema, type RadioInfo } from '../wire/gen/control_pb';
import { useDock } from './Dock';
import { DayChart, OpeningsPanel, reachText } from './Openings';
import * as ctl from './openctl';

const sent: { case: string; value: unknown }[] = [];
const rx = (hz: number, mode: Mode) => create(ReceiverStateSchema, { receiverId: 1, params: create(ReceiverParamsSchema, { freqMhz: BigInt(hz) * 1000n, mode } as MessageInitShape<typeof ReceiverParamsSchema>) });
const text = (el: React.ReactElement) =>
  renderToStaticMarkup(el)
    .replace(/<[^>]+>/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();
const notice = () => useStore.getState().notice?.text ?? '';

const england = { name: 'England', lat: 52.8, lon: -1.6, iso2: 'gb', continent: 'EU' } as unknown as NonNullable<ReturnType<typeof cty.lookup>>;

beforeEach(() => {
  vi.restoreAllMocks();
  localStorage.clear();
  station.locator = '';
  sent.length = 0;
  vi.spyOn(window, 'focus').mockImplementation(() => {});
  vi.spyOn(cty, 'lookup').mockImplementation((c) => (/^M|^G/.test(c) ? england : null));
  vi.spyOn(cty, 'entities').mockReturnValue([england]);
  vi.spyOn(Q, 'record').mockResolvedValue(null);
  vi.spyOn(grids, 'gridOf').mockReturnValue('');
  useDock.setState({ docked: true, layout: D.defaults() });
  ctl.useOpenings.setState({ place: null, finding: false, error: '' });
  ctl.useTab.setState({ tab: null });
  useStore.setState({ selectedRx: 1, receivers: { 1: rx(14_250_000, Mode.USB) }, locked: {}, tx: null, notice: null, openingsOpen: false, propOpen: true, send: ((m: never) => sent.push(m)) as never });
});

describe('asked for', () => {
  it('from anywhere: the window opened on the answer, the propagation dialog out of its way', () => {
    ctl.putTab('beacons');
    ctl.showPlace({ label: 'IO91', where: { lat: 51.5, lon: -1 }, source: 'the map' });
    expect(D.visible(useDock.getState().layout, 'openings')).toBe(true);
    expect(ctl.useTab.getState().tab).toBe('path');
    expect(useStore.getState().propOpen).toBe(false);
    ctl.closeOpenings();
    expect(D.visible(useDock.getState().layout, 'openings')).toBe(false);
    // (on a phone: over the page)
    useDock.setState({ docked: false });
    ctl.openOpenings();
    expect(useStore.getState().openingsOpen).toBe(true);
    ctl.closeOpenings();
    expect(useStore.getState().openingsOpen).toBe(false);
  });

  it('a call: QRZ.com’s place, else the locator heard, else its country; a log entry’s own locator first', async () => {
    vi.mocked(Q.record).mockResolvedValueOnce({ record: { grid: 'IO91' } } as never);
    await ctl.find('m0abc');
    expect(ctl.useOpenings.getState().place).toMatchObject({ label: 'M0ABC', source: 'QRZ.com (IO91)' });
    vi.mocked(grids.gridOf).mockReturnValueOnce('IO83');
    await ctl.find('m0abc');
    expect(ctl.useOpenings.getState().place?.source).toBe('heard on the air (IO83)');
    await ctl.find('M0ABC');
    expect(ctl.useOpenings.getState().place).toMatchObject({ source: 'the middle of England', flag: 'gb' });
    ctl.openFor('M0ABC', 'io91wm');
    expect(ctl.useOpenings.getState().place).toMatchObject({ label: 'M0ABC', source: 'IO91WM' });
    await ctl.find('');
    expect(ctl.useOpenings.getState().place).toBeNull();
  });

  it('part of a country’s name; never a word taken for a prefix', async () => {
    await ctl.find('engl');
    expect(ctl.useOpenings.getState().place?.label).toBe('England');
    await ctl.find('Mordor');
    expect(ctl.useOpenings.getState().error).toMatch(/^Nothing found for “Mordor”/);
  });

  it('nothing found: said, with what to type; what was shown stays', async () => {
    await ctl.find('IO91');
    await ctl.find('zzz');
    expect(ctl.useOpenings.getState()).toMatchObject({ finding: false, error: 'Nothing found for “zzz”: type a callsign, a locator or a country' });
    expect(ctl.useOpenings.getState().place?.label).toBe('IO91');
  });

  it('a slow answer to an earlier question never replaces a later one’s', async () => {
    let late: (v: null) => void = () => {};
    vi.mocked(Q.record).mockReturnValueOnce(new Promise((r) => (late = r as never)) as never);
    const first = ctl.find('M0ABC');
    await ctl.find('JN58');
    late(null);
    await first;
    expect(ctl.useOpenings.getState().place?.label).toBe('JN58');
  });
});

describe('the station asked about', () => {
  it('the receiver’s mode, FT8 on its frequencies', () => {
    const m = (hz: number, mode: Mode) => (useStore.setState({ receivers: { 1: rx(hz, mode) } }), ctl.radioMode());
    expect([m(14_250_000, Mode.USB), m(14_074_000, Mode.USB), m(7_010_000, Mode.CWL), m(3_700_000, Mode.LSB)]).toEqual(['ssb', 'ft8', 'cw', 'ssb']);
    useStore.setState({ selectedRx: null });
    expect(ctl.radioMode()).toBe('ft8');
  });
  it('the radio’s power, or its amplifier’s', () => {
    const r = (o: Partial<RadioInfo>) => ctl.radioWatts({ ampOn: false, ampGainDb: 0, ampRatedW: 0, receiveOnly: false, limits: undefined, ...o } as RadioInfo);
    expect([r({}), r({ limits: { maxPowerW: 4.5 } as never }), r({ ampOn: true, ampRatedW: 700 }), r({ ampOn: true, ampGainDb: 13 }), r({ receiveOnly: true }), ctl.radioWatts(undefined)]).toEqual([5, 4.5, 700, 100, null, null]);
  });
});

describe('going to a band', () => {
  it('tunes to where the mode is worked, and says from where', () => {
    ctl.goBand('15m', 'ft8');
    expect(JSON.stringify(sent, (_, v) => (typeof v === 'bigint' ? Number(v) : v))).toContain('21074000');
    expect(notice()).toBe('15 m, FT8: 21.074 MHz (it was on 14.250)');
  });
  it('each mode has its own place in each band, where it has one', () => {
    for (const b of ['160m', '80m', '40m', '20m', '17m', '15m', '12m', '10m'])
      for (const [m] of O.OP_MODES) expect(ctl.hzFor(b, m), `${b} ${m}`).toBeGreaterThan(1.8e6);
    expect(ctl.hzFor('30m', 'ssb')).toBeNull();
    expect(ctl.hzFor('2m', 'ft8')).toBeNull();
    ctl.goBand('30m', 'ssb');
    expect(notice()).toBe('30 m has no SSB in the band plan');
    expect(sent).toEqual([]);
  });
  it('never while transmitting, without a receiver, or on a locked one', () => {
    useStore.setState({ tx: { keyed: true } as never });
    ctl.goBand('15m', 'ft8');
    ctl.listen(14_100_000, 'x');
    expect(notice()).toBe('Not while transmitting');
    useStore.setState({ tx: null, selectedRx: null });
    ctl.listen(14_100_000, 'x');
    expect(notice()).toMatch(/connect a radio first/);
    useStore.setState({ selectedRx: 1, locked: { 1: true } as never });
    ctl.goBand('15m', 'ft8');
    expect(notice()).toMatch(/locked/);
    expect(sent).toEqual([]);
  });
});

describe('the window', () => {
  it('says what it needs, with the button that gets it; the beacons need nothing', () => {
    expect(text(<OpeningsPanel />)).toContain('Set your locator to see which bands are open from where you are. Set my locator…');
    P.put('openTab', 'beacons');
    const t = text(<OpeningsPanel />);
    expect(t).toContain('14.100');
    expect(t).toContain('28.200');
    expect(t.match(/Listen(?!ing)/g)!.length).toBe(5);
  });
  it('asks with what it will use, shown to be changed', () => {
    station.locator = 'IO91';
    P.put('openWatts', 400);
    const h = renderToStaticMarkup(<OpeningsPanel />);
    expect(h).toContain('value="400"');
    expect(h).toContain('Wire, 10 m up');
  });
});

describe('the chart', () => {
  const z = Array(24).fill(0) as number[];
  const way: O.Way = {
    long: false,
    km: 5000,
    deg: 290,
    muf: Array(24).fill(21.3),
    muf90: Array(24).fill(17),
    muf10: Array(24).fill(0),
    bands: [
      { open: { ft8: Array(24).fill(80), cw: z, ssb: z }, snr: Array(24).fill(24), hops: Array(24).fill(1), up: Array(24).fill(5) },
      { open: { ft8: z.map((_, i) => (i === 13 ? 50 : i === 14 || i === 15 ? 20 : 0)), cw: z, ssb: z }, snr: Array(24).fill(null), hops: Array(24).fill(null), up: Array(24).fill(null) },
    ],
  };
  const a: O.PathAnswer = { month: 12, sunspots: { r12: 90, from: 'noaa' }, bands: [{ name: '20m', mhz: 14 }, { name: '15m', mhz: 21 }], ways: [way, way] };
  it('a row a band, the highest first, from this hour; the figures as a table', () => {
    const h = renderToStaticMarkup(<DayChart a={a} way={way} mode="ft8" now={Date.UTC(2026, 11, 24, 13, 5)} />);
    const cells = [...h.matchAll(/class="opn-cell ?"><i class="is-(\w+)"/g)].map((m) => m[1]);
    expect(cells).toHaveLength(48);
    expect(cells.slice(0, 3)).toEqual(['fair', 'poor', 'closed']);
    expect(cells.slice(24).every((c) => c === 'good')).toBe(true);
    const t = text(<DayChart a={a} way={way} mode="ft8" now={Date.UTC(2026, 11, 24, 13, 5)} />);
    expect(t).toMatch(/13:00 21\.3 17\.0 – — fair good −10 14:00/);
    expect(t).not.toMatch(/NaN|undefined|null/);
  });
});

describe('how far, in words', () => {
  const me = { lat: 51.5, lon: -0.1 };
  // (72 bearings; from London, North America's east is at 288° and 5,900 km, Europe near enough at 700 km)
  const km = [250, 500, 750, 1000, 3000, 5000, 7000, 7100];
  const r = { month: 1, sunspots: { r12: 1, from: 'flux' as const }, bands: [], hour: 0, bearings: 72, km, open: [] };
  const all = (row: number[], west = row) => new Uint8Array(Array.from({ length: 72 }, (_, b) => (b > 50 && b < 61 ? west : row)).flat());
  it('to which parts of the world, and how near is too near', () => {
    expect(reachText(r, all([0, 0, 0, 80, 80, 0, 0, 0], [0, 0, 0, 80, 80, 80, 80, 0]), me, '20m', 'ft8')).toBe(
      '20 m FT8 is good to eastern North America. Nearer than about 1,000 km is mostly the skip zone: too close to be heard',
    );
    expect(reachText(r, all([80, 80, 80, 80, 50, 50, 50, 0]), me, '40m', 'ssb')).toBe('40 m SSB is good to Europe, fair to eastern North America and the Middle East');
    expect(reachText(r, all([50, 0, 0, 0, 0, 0, 0, 0]), me, '80m', 'ssb')).toBe('80 m SSB is open only to where the map shows it');
    expect(reachText(r, all([20, 0, 0, 0, 0, 0, 0, 0]), me, '10m', 'cw')).toBe('10 m CW is closed, or poor, everywhere from here');
  });
});
