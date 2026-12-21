import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ScanSignal_Kind } from '../wire/gen/control_pb';

// (Leaflet wants a browser to load in; the page's storage is a stand-in)
vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {} });
});
import { useStore } from '../store';
import * as LB from '../engine/logbook';
import * as cty from '../engine/cty';
import { EMPTY_INDEX, lookupOf } from '../engine/logfields';
import * as S from '../engine/spots';
import * as spotsctl from './spotsctl';

const spot = (call: string, hz: number, mode = '', source: S.Source = 'rbn'): S.Spot => ({ source, call, hz, mode, comment: '', spotter: '', timeMs: Date.now(), expiresMs: Date.now() + 60_000, argb: 0 });

describe('spots: worked colours, RBN’s rate, commands', () => {
  const sent: unknown[] = [];
  beforeEach(() => {
    sent.length = 0;
    useStore.setState({ send: ((m: unknown) => void sent.push(m)) as never, spots: [], access: 'full', spotCfg: { ...S.loadCfg(), rbn: true, rbnRate: 2, worked: true }, clusterStatus: { state: 'connected', text: '' } });
  });
  afterEach(() => cty.setTable(null));

  it('colours a spot by the logbook in use, its own colour where its country isn’t known', () => {
    cty.setTable(cty.parse('Fed. Rep. of Germany:     14:  28:  EU:   51.00:   -10.00:    -1.0:  DL:\n    DA,DB,DC,DD,DE,DF,DG,DH,DI,DJ,DK,DL,DM,DN,DO,DP,DQ,DR;\nJapan:                    25:  45:  AS:   36.40:  -138.38:    -9.0:  JA:\n    JA,JE,JF,JG,JH,JI,JJ,JK,JL,JM,JN,JO,JP,JQ,JR,JS;\n'));
    const idx = { ...EMPTY_INDEX, version: 1, id: [1], book: [7], call: ['DK2XYZ'], at: [1], band: ['20m'], mode: ['CW'], grid: [''] };
    LB.useLog.setState({ books: [{ id: 7, name: 'Main', station_call: '' } as LB.Book], lookup: lookupOf(idx), version: 1 });
    expect(LB.activeBook()?.id).toBe(7);
    const c = useStore.getState().spotCfg.workedColours;
    expect(spotsctl.workedColour(spot('JA1ABC', 14_025_000, 'CW'))).toBe(c.dxcc);
    expect(spotsctl.workedColour(spot('DL1ABC', 7_025_000, 'CW'))).toBe(c.band);
    expect(spotsctl.workedColour(spot('DL1ABC', 14_074_000))).toBe(c.mode);
    expect(spotsctl.workedColour(spot('DL1ABC', 14_025_000))).toBe(c.worked);
    expect(spotsctl.workedColour(spot('ZZ1ZZ', 14_025_000))).toBeNull();
    spotsctl.setCfg({ worked: false });
    expect(spotsctl.workedColour(spot('JA1ABC', 14_025_000, 'CW'))).toBeNull();
  });

  it('takes RBN’s spots at the chosen rate a second', () => {
    for (const c of ['K1AA', 'K2AA', 'K3AA']) spotsctl.queueRbn(spot(c, 14_025_000));
    spotsctl.takeRbn();
    expect(useStore.getState().spots.map((s) => s.call).sort()).toEqual(['K1AA', 'K2AA']);
    spotsctl.takeRbn();
    expect(useStore.getState().spots).toHaveLength(3);
    // (switched off: those waiting go)
    spotsctl.queueRbn(spot('K4AA', 14_025_000));
    spotsctl.setCfg({ rbn: false });
    spotsctl.takeRbn();
    expect(useStore.getState().spots.map((s) => s.call)).not.toContain('K4AA');
  });

  it('asks for each cluster with its startup commands, sends commands, and posts a spot only signed in and connected', () => {
    spotsctl.setCfg({ rbnHost: 'rbn.example.net:7000', rbnStartup: 'set/skimmer\n\nset/nofilter' });
    expect(spotsctl.clusterConfig('rbn')).toMatchObject({ host: 'rbn.example.net', port: 7000, source: 'rbn', startup: ['set/skimmer', 'set/nofilter'] });
    spotsctl.setCfg({ rbn: false });
    expect(spotsctl.clusterConfig('rbn')).toMatchObject({ host: '', source: 'rbn', startup: [] });
    expect(spotsctl.command('cluster', 'a\nb')).toBe(false);
    expect(spotsctl.command('cluster', ' sh/dx 20 ')).toBe(true);
    expect(sent.pop()).toEqual({ case: 'clusterCommand', value: { source: 'cluster', text: 'sh/dx 20' } });
    expect(spotsctl.postSpot(14025, 'dl1abc', 'tnx')).toBeNull();
    expect(sent.pop()).toEqual({ case: 'clusterCommand', value: { source: 'cluster', text: 'DX 14025.0 DL1ABC tnx' } });
    useStore.setState({ clusterStatus: { state: 'closed', text: '' } });
    expect(spotsctl.postSpot(14025, 'DL1ABC', '')).toMatch(/isn’t connected/);
    useStore.setState({ access: 'listen' });
    expect(spotsctl.postSpot(14025, 'DL1ABC', '')).toMatch(/Sign in/);
    expect(sent).toHaveLength(0);
  });

  it('keeps each console’s lines apart', () => {
    useStore.setState({ clusterLines: { cluster: [], rbn: [] } });
    spotsctl.line('rbn', 'hello');
    spotsctl.line('', 'there');
    expect(useStore.getState().clusterLines).toEqual({ cluster: ['there'], rbn: ['hello'] });
  });
});

describe('smart spot filtering in the page', () => {
  it('dims a voice spot by the voice the signal scan hears, not its QRM', () => {
    const st = useStore.getState();
    const spot: S.Spot = { source: 'cluster', call: 'EA1XX', hz: 14_250_000, mode: 'USB', comment: '', spotter: '', timeMs: 0, expiresMs: 1, argb: 0 };
    useStore.setState({ spotCfg: { ...st.spotCfg, sig: { ...st.spotCfg.sig, smart: false } }, scan: null });
    expect(spotsctl.smartAlpha(spot)).toBe(1);
    const sig = (hz: number, kind: ScanSignal_Kind) => ({ hz, kind, usb: true, widthHz: 2700, snrDb: 20, lastMs: 0n, label: 'S7' }) as never;
    const scan = (...signals: never[]) => ({ signals, covered: [], nowMs: 0n }) as never;
    useStore.setState({ spotCfg: { ...st.spotCfg, sig: { ...st.spotCfg.sig, smart: true, smartDelayS: 0 } }, scan: scan(sig(14_200_000, ScanSignal_Kind.VOICE), sig(14_250_000, ScanSignal_Kind.STEADY)) });
    spotsctl.smartOn();
    expect(spotsctl.smartAlpha(spot)).toBeCloseTo(0.2);
    useStore.setState({ scan: scan(sig(14_200_000, ScanSignal_Kind.VOICE), sig(14_250_400, ScanSignal_Kind.AM)) });
    expect(spotsctl.smartAlpha(spot)).toBe(1);
    useStore.setState({ spotCfg: st.spotCfg, scan: null });
  });
});
