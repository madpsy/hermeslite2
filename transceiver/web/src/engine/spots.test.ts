import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { SIG_DEFAULTS } from './sigscan';
import { Mode } from '../wire/gen/control_pb';
import { age, argbCss, bandsIn, fromFreedv, FREEDV_TX_ARGB, fromPota, fromPsk, fromWire, hit, layout, merge, prune, remove, replaceSource, spotTitle, tuneFor, type Spot, CLUSTER, loadCfg, saveCfg, RBN, WORKED_COLOURS, startupLines, enqueue, dequeue, appendLines, cleanCommand, dxCommand, SOURCES } from './spots';

const sp = (call: string, hz: number, t = 1000, source: Spot['source'] = 'cluster'): Spot => ({
  source,
  call,
  hz,
  mode: '',
  comment: '',
  spotter: '',
  timeMs: t,
  expiresMs: t + 60_000,
  argb: 0,
});

describe('spots', () => {
  it('keeps one spot a call from a source, the newest', () => {
    let l = merge([], [sp('DL1ABC', 14_025_000, 1000)], 1000);
    l = merge(l, [sp('DL1ABC', 14_026_000, 2000)], 2000);
    l = merge(l, [sp('DL1ABC', 14_027_000, 1500)], 2000); // older news: ignored
    l = merge(l, [sp('DL1ABC', 14_074_000, 2000, 'psk')], 2000); // another source: its own
    expect(l.map((s) => `${s.source} ${s.hz}`).sort()).toEqual(['cluster 14026000', 'psk 14074000']);
  });

  it('lets spots expire and drops nonsense', () => {
    const l = merge([], [sp('A1AA', 7e6, 0), sp('', 7e6, 0), sp('B1BB', 0, 0)], 0);
    expect(l).toHaveLength(1);
    expect(prune(l, 30_000)).toBe(l);
    expect(prune(l, 61_000)).toHaveLength(0);
  });

  it('removes one, or a source’s all, and replaces a source', () => {
    const l = merge([], [sp('A1AA', 7e6, 0, 'tci'), sp('B1BB', 7.01e6, 0, 'tci'), sp('C1CC', 7.02e6, 0)], 0);
    expect(remove(l, 'tci', 'A1AA').map((s) => s.call)).toEqual(['B1BB', 'C1CC']);
    expect(remove(l, 'tci', '').map((s) => s.call)).toEqual(['C1CC']);
    expect(replaceSource(l, 'cluster', [sp('D1DD', 7.03e6, 0)], 0).map((s) => s.call)).toEqual(['A1AA', 'B1BB', 'D1DD']);
  });

  it('reads POTA', () => {
    const now = Date.parse('2026-12-10T01:45:00Z');
    const [s] = fromPota(
      [
        { activator: 'n4okn', frequency: '7076', mode: 'FT8', reference: 'US-0662', name: 'A Park', spotTime: '2026-12-10T01:41:07', spotter: 'N4OKN', comments: 'QRT', expire: 1285 },
        { activator: 'bad call!', frequency: '7076' },
        { activator: 'K1ABC', frequency: 'x' },
      ],
      now,
    );
    expect(s).toMatchObject({ source: 'pota', call: 'N4OKN', hz: 7_076_000, mode: 'FT8', ref: 'US-0662', comment: 'US-0662 · A Park · QRT' });
    expect(s!.timeMs).toBe(Date.parse('2026-12-10T01:41:07Z'));
    expect(s!.expiresMs).toBe(now + 1_285_000);
    expect(fromPota({ not: 'a list' }, now)).toEqual([]);
  });

  it('reads PSKReporter (through the server)', () => {
    const [s] = fromPsk([{ call: 'K0GUT', hz: 14_075_510, mode: 'FT8', timeMs: 160_000, snr: -5, locator: 'FN20qo' }], 200_000);
    expect(s).toMatchObject({ source: 'psk', call: 'K0GUT', hz: 14_075_510, comment: 'FN20qo -5 dB', snr: -5, expiresMs: 160_000 + 15 * 60_000 });
  });

  it('reads the server’s spots', () => {
    expect(fromWire({ source: 'tci', call: 'DL1ABC', hz: 14_025_000n, mode: 'CW', comment: '', spotter: '', timeMs: 5n, argb: 0 }, 10)).toMatchObject({ source: 'tci', hz: 14_025_000, timeMs: 5 });
    expect(fromWire({ source: 'nonsense', call: 'X', hz: 1n, mode: '', comment: '', spotter: '', timeMs: 0n, argb: 0 }, 10)).toBeNull();
  });

  it('knows the bands in view', () => {
    expect(bandsIn(14.0e6, 14.35e6)).toEqual(['20m']);
    expect(bandsIn(7.2e6, 10.12e6)).toEqual(['40m', '30m']);
    expect(bandsIn(15e6, 16e6)).toEqual([]);
  });

  it('tunes to a spot’s mode', () => {
    expect(tuneFor({ hz: 14_025_000, mode: 'CW' })).toEqual({ mode: Mode.CWU, data: false });
    expect(tuneFor({ hz: 7_150_000, mode: 'SSB' })).toEqual({ mode: Mode.LSB, data: false });
    expect(tuneFor({ hz: 5_357_000, mode: 'SSB' })).toEqual({ mode: Mode.USB, data: false });
    expect(tuneFor({ hz: 14_250_000, mode: 'SSB' })).toEqual({ mode: Mode.USB, data: false });
    expect(tuneFor({ hz: 7_074_000, mode: 'FT8' })).toEqual({ mode: Mode.USB, data: true });
    expect(tuneFor({ hz: 7_078_000, mode: 'JTTY' })).toEqual({ mode: Mode.USB, data: true });
    expect(tuneFor({ hz: 7_074_000, mode: '' })).toEqual({ mode: null, data: false });
    expect(tuneFor({ hz: 14_236_000, mode: 'FreeDV' })).toEqual({ mode: Mode.RADE, data: false });
    expect(tuneFor({ hz: 7_177_000, mode: 'RADE' })).toEqual({ mode: Mode.RADE, data: false });
  });

  it('lays labels out in rows, newest first, and finds them again', () => {
    const l = [sp('OLD1', 14_000_100, 1), sp('NEW1', 14_000_100, 9), sp('MID1', 14_000_120, 5), sp('FAR1', 14_002_000, 2), sp('OUT1', 15e6, 9)];
    // 10 Hz a pixel from 14.000 MHz, 400 px wide, labels 40 px: three at the same place fill three rows; one fits
    // nowhere with two rows.
    const p = layout(l, 14e6, 10, 400, 2, () => 40);
    expect(p.map((q) => `${q.spot.call}@${q.row}`)).toEqual(['NEW1@0', 'MID1@1', 'FAR1@0']);
    expect(p[0]!.x).toBe(0); // (clamped to the edge)
    expect(hit(p, 10, 20 + 15 + 3, 20, 15)?.call).toBe('MID1');
    expect(hit(p, 200, 20 + 3, 20, 15)?.call).toBe('FAR1');
    expect(hit(p, 300, 23, 20, 15)).toBeNull();
    expect(hit(p, 10, 5, 20, 15)).toBeNull();
  });

  it('colours and ages', () => {
    expect(argbCss(0)).toBeNull();
    expect(argbCss(0xffff0000)).toBe('rgba(255,0,0,1.00)');
    expect(age(30_000)).toBe('now');
    expect(age(5 * 60_000)).toBe('5m');
    expect(age(130 * 60_000)).toBe('2h');
  });
});

describe('FreeDV Reporter as spots', () => {
  const st = (o: Partial<Parameters<typeof fromFreedv>[0][number]>) => ({ callsign: 'g4abc', grid: 'IO91', freqHz: 7_177_000n, mode: 'RADEV1', transmitting: false, lastTx: '', lastUpdate: '', message: '', rxCallsign: '', rxSnr: NaN, version: '', ...o });
  it('every station with a frequency and a callsign, or those transmitting', () => {
    const now = Date.parse('2026-12-18T12:00:00Z');
    const list = [
      st({ transmitting: true, lastTx: '2026-12-18T11:59:50Z', message: ' QRV ', rxCallsign: 'vk5dgr', rxSnr: 4.4 }),
      st({ callsign: 'VK5DGR', freqHz: 14_236_000n, lastUpdate: '2026-12-18T11:00:00Z' }),
      st({ callsign: 'F5NPK', freqHz: 0n }),
      st({ callsign: 'not a call!' }),
    ];
    const all = fromFreedv(list, true, now);
    expect(all.map((s) => [s.call, s.hz, s.mode, s.argb])).toEqual([
      ['G4ABC', 7_177_000, 'RADEV1', FREEDV_TX_ARGB],
      ['VK5DGR', 14_236_000, 'RADEV1', 0],
    ]);
    expect(all[0]).toMatchObject({ source: 'freedv', comment: 'IO91 · transmitting · heard VK5DGR +4 dB · QRV', timeMs: now - 10_000 });
    expect(all[1]!.timeMs).toBe(now - 3600_000);
    expect(fromFreedv(list, false, now).map((s) => s.call)).toEqual(['G4ABC']);
    // (tuned to: RADE)
    expect(tuneFor(all[0]!)).toEqual({ mode: Mode.RADE, data: false });
  });
});

describe('a spot’s tooltip', () => {
  const base: Spot = { source: 'cluster', call: 'DL1ABC', hz: 14_025_000, mode: 'CW', comment: '599 tnx', spotter: 'SP5XYZ', timeMs: 0, expiresMs: 1, argb: 0 };
  it('says who, where, the mode, who spotted it, and what a click does', () => {
    expect(spotTitle(base)).toBe('DL1ABC · 14025.0 kHz · CW\nDX cluster (SP5XYZ): 599 tnx\nClick: tune to it in CWU');
    expect(spotTitle({ ...base, mode: '', comment: 'up 5' })).toBe('DL1ABC · 14025.0 kHz · no mode given\nDX cluster (SP5XYZ): up 5\nClick: tune to it (the mode stays as it is)');
    expect(spotTitle({ ...base, source: 'psk', mode: 'FT8', spotter: '', comment: '', hz: 14_075_500 })).toBe('DL1ABC · 14075.5 kHz · FT8\nPSKReporter\nClick: tune to it in USB, data');
  });
});

describe('the DX cluster by default', () => {
  const base = { pota: false, psk: false, tci: true, labels: true, rbn: false, rbnHost: RBN, rbnRate: 10, clusterStartup: '', rbnStartup: '', worked: false, workedColours: WORKED_COLOURS, eibi: false, freedv: false, voice: true, sig: SIG_DEFAULTS };
  const kept = new Map<string, string>();
  beforeEach(() => {
    kept.clear();
    vi.stubGlobal('localStorage', { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => void kept.set(k, v) });
  });
  afterEach(() => vi.unstubAllGlobals());
  it('is followed where nothing was chosen', () => {
    expect(loadCfg()).toMatchObject({ cluster: true, host: 'cluster.ubersdr.org:7000' });
    // (another spot setting saved before there was a default, no cluster named)
    saveCfg({ ...base, cluster: false, host: '', pota: true });
    expect(loadCfg()).toMatchObject({ cluster: true, host: CLUSTER, pota: true });
  });
  it('stays off, or on another cluster, as chosen', () => {
    saveCfg({ ...base, cluster: false, host: CLUSTER });
    expect(loadCfg().cluster).toBe(false);
    saveCfg({ ...base, cluster: true, host: 'dx.example.net:7300' });
    expect(loadCfg()).toMatchObject({ cluster: true, host: 'dx.example.net:7300' });
  });
});

describe('RBN, the consoles and posting a spot', () => {
  const kept = new Map<string, string>();
  beforeEach(() => {
    kept.clear();
    vi.stubGlobal('localStorage', { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => void kept.set(k, v) });
  });
  afterEach(() => vi.unstubAllGlobals());
  it('is a source of its own, off, at 10 spots a second, its server the network’s', () => {
    expect(SOURCES).toContain('rbn');
    expect(loadCfg()).toMatchObject({ rbn: false, rbnHost: 'telnet.reversebeacon.net:7000', rbnRate: 10, clusterStartup: '', rbnStartup: '', worked: false });
    expect(loadCfg().workedColours).toEqual({ dxcc: '#ff3030', band: '#ff8c00', mode: '#ffd700', worked: '#606060' });
  });
  it('keeps its settings in their bounds', () => {
    kept.set('hl2trx.spots', JSON.stringify({ rbnRate: 500, rbnHost: ' ', workedColours: { dxcc: 'red', band: '#ABCDEF' }, rbnStartup: 7 }));
    const c = loadCfg();
    expect(c.rbnRate).toBe(100);
    expect(c.rbnHost).toBe(RBN);
    expect(c.workedColours).toEqual({ ...WORKED_COLOURS, band: '#abcdef' });
    expect(c.rbnStartup).toBe('');
    kept.set('hl2trx.spots', JSON.stringify({ rbnRate: 0 }));
    expect(loadCfg().rbnRate).toBe(1);
    kept.set('hl2trx.spots', JSON.stringify({ rbnRate: 'x' }));
    expect(loadCfg().rbnRate).toBe(10);
  });
  it('sends the startup commands line by line, the empty ones left out', () => {
    expect(startupLines(' set/name Ann \n\n  \naccept/spot\r')).toEqual(['set/name Ann', 'accept/spot']);
    expect(startupLines(Array.from({ length: 30 }, (_, i) => `c${i}`).join('\n'))).toHaveLength(20);
  });
  it('takes RBN’s spots so many at a time, in order, the oldest dropped past the limit', () => {
    const r = (n: number) => sp(`K${n}AA`, 14_025_000, n, 'rbn');
    let q = enqueue([], [r(1), r(2), r(3)]);
    const [a, rest] = dequeue(q, 2);
    expect(a.map((s) => s.call)).toEqual(['K1AA', 'K2AA']);
    expect(rest.map((s) => s.call)).toEqual(['K3AA']);
    q = enqueue(rest, [r(4), r(5)], 2);
    expect(q.map((s) => s.call)).toEqual(['K4AA', 'K5AA']);
    expect(dequeue(q, 10)[1]).toEqual([]);
  });
  it('keeps a console’s last lines', () => {
    expect(appendLines(['a', 'b'], ['c', 'd'], 3)).toEqual(['b', 'c', 'd']);
  });
  it('sends only one printable line as a command', () => {
    expect(cleanCommand('  sh/dx 20 ')).toBe('sh/dx 20');
    for (const bad of ['', '  ', 'a\nbye', 'caf\u00e9', 'x'.repeat(241)]) expect(cleanCommand(bad)).toBe('');
  });
  it('posts a spot as the cluster’s DX command, a remark always given', () => {
    expect(dxCommand(14025, 'dl1abc', '')).toBe('DX 14025.0 DL1ABC Spotted via hl2trx');
    expect(dxCommand(7074.04, 'K1ABC', '  FT8   CQ ')).toBe('DX 7074.0 K1ABC FT8 CQ');
    expect(dxCommand(0, 'K1ABC', '')).toBe('');
    expect(dxCommand(14025, 'NOCALL', '')).toBe('');
    expect(dxCommand(14025, 'K1ABC', 'x\u0007')).toBe('');
  });
});

describe('EiBi', () => {
  it('broadcasts as spots, one per frequency', async () => {
    const { fromEibi, eibiRanges, merge: m } = await import('./spots');
    const j = { broadcasts: [{ hz: 5_975_000, station: 'BBC', mode: 'AM', comment: 'Schedule: 21:00 - 22:00 UTC' }, { hz: 6_195_000, station: 'BBC', mode: 'AM', comment: '' }, { hz: 0, station: 'X' }, { hz: 7e6, station: ' ' }] };
    const s = fromEibi(j, 1000);
    expect(s.map((x) => [x.source, x.call, x.hz, x.mode, x.spotter])).toEqual([
      ['eibi', 'BBC', 5_975_000, 'AM', 'EiBi'],
      ['eibi', 'BBC', 6_195_000, 'AM', 'EiBi'],
    ]);
    expect(s[0]!.expiresMs).toBe(1000 + 3_600_000);
    expect(m([], s, 2000).length).toBe(2);
    expect(fromEibi(null, 0)).toEqual([]);
    expect(eibiRanges([{ center: 6e6, span: 500e3 }, { center: 19.2e6, span: 38.4e6 }], 9_412_345)).toBe('5750000-6250000,9380000-9440000');
    expect(eibiRanges([], null)).toBe('');
  });
});
