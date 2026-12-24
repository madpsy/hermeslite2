import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { SIG_DEFAULTS } from './sigscan';
import { Mode } from '../wire/gen/control_pb';
import { age, argbCss, bandsIn, fromFreedv, FREEDV_TX_ARGB, fromPota, fromPsk, fromWire, hit, layout, merge, prune, remove, replaceSource, spotTitle, tuneFor, type Spot, CLUSTER, loadCfg, saveCfg, RBN, WORKED_COLOURS, startupLines, enqueue, dequeue, appendLines, cleanCommand, dxCommand, SOURCES, fromSota, fromWwff, refOf, refsNamed, labelOf } from './spots';
import { FILTER_DEFAULTS } from './spotfilter';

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
  const base = { pota: false, psk: false, tci: true, labels: true, rbn: false, rbnHost: RBN, rbnRate: 10, clusterStartup: '', rbnStartup: '', worked: false, workedColours: WORKED_COLOURS, eibi: false, freedv: false, voice: true, sig: SIG_DEFAULTS, sota: false, wwff: false, split: true, filter: FILTER_DEFAULTS };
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

// Two of the feeds' real answers, cut to a few spots and to what's read of them.
const SOTA_REAL = [
  { timeStamp: '2026-12-24T13:03:22.883451Z', activatorCallsign: '9A/S50TD', callsign: 'S50TD', comments: '[sotl.as]', frequency: 144.28, mode: 'SSB', summitCode: '9A/PH-029', summitName: 'Žbevnica', type: 'NORMAL' },
  { timeStamp: '2026-12-24T12:56:33.043505Z', activatorCallsign: '9A/S50TD', callsign: 'S50TD', comments: '[sotl.as]', frequency: 144.305, mode: 'SSB', summitCode: '9A/PH-029', summitName: 'Žbevnica', type: 'NORMAL' },
  { timeStamp: '2026-12-24T12:55:42.063452Z', activatorCallsign: 'IK6BAK/P', callsign: 'IK6BAK', comments: 'Tnx chasers', frequency: null, mode: '', summitCode: 'I/UM-022', summitName: 'Monte Cucco', type: 'QRT' },
  { timeStamp: '2026-12-24T12:45:03.020903Z', activatorCallsign: 'IK6BAK/P', callsign: 'RBNHOLE', comments: '[RBNHole] at IT9GSF 23 WPM 10 dB SNR', frequency: 10.1317, mode: 'CW', summitCode: 'I/UM-022', summitName: 'Monte Cucco', type: null },
  { timeStamp: '2026-12-24T12:41:32.518210Z', activatorCallsign: 'EB2GKK/P', callsign: 'EB2GKK', comments: 'Backing hr agn [sotl.as]', frequency: 145.525, mode: 'FM', summitCode: 'EA2/VI-040', summitName: 'Arrola', type: 'NORMAL' },
  { timeStamp: '2026-12-24T12:05:55.702114Z', activatorCallsign: 'IU3GKJ/P', callsign: 'IU3GKJ', comments: 'ALSO POTA IT-1574', frequency: 14.235, mode: 'SSB', summitCode: 'I/VE-235', summitName: 'Monte Venda', type: 'NORMAL' },
];
const WWFF_REAL = [
  { id: 178609, activator: 'DL3LJ', frequency_khz: 7016, mode: 'CW', reference: 'DLFF-0413', reference_name: 'Schwansener See', remarks: 'Re-spotted via RBN', spotter: 'PE5TT', spot_time: 1798117115 },
  { activator: 'KB3WAV', frequency_khz: 7188, mode: 'SSB', reference: 'KFF-5534', reference_name: 'Lake Erie Bluffs', remarks: 'Qrt', spotter: 'KB3WAV', spot_time: 1798115956 },
  { activator: 'KB3WAV', frequency_khz: 7188, mode: 'SSB', reference: 'KFF-5534', reference_name: 'Lake Erie Bluffs', remarks: '', spotter: 'KB3WAV', spot_time: 1798115000 },
  { activator: 'HB9CBR/P', frequency_khz: 21056, mode: 'CW', reference: 'HBFF-0606', reference_name: 'Chasseral', remarks: 'also SOTA HB/FR-036', spotter: 'HB9CBR', spot_time: 1798116000 },
  { activator: 'JF1AWC/1', frequency_khz: 21074, mode: 'FT8', reference: 'JAFF-0196', reference_name: 'Oku-Musashi', remarks: 'Re-spot from web', spotter: 'JF1AWC', spot_time: 1798093221 },
];

describe('SOTA’s and WWFF’s spots', () => {
  const now = Date.parse('2026-12-24T13:04:00Z');
  it('SOTA: each call’s newest, in Hz, its summit; none for one gone QRT, nor an old one', () => {
    const s = fromSota(SOTA_REAL, now + 120_000);
    expect(s.map((x) => [x.call, x.hz, x.mode, x.ref])).toEqual([
      ['9A/S50TD', 144_280_000, 'SSB', '9A/PH-029'],
      ['EB2GKK/P', 145_525_000, 'FM', 'EA2/VI-040'],
    ]);
    expect(s[0]).toMatchObject({ source: 'sota', spotter: 'S50TD', comment: '9A/PH-029 · Žbevnica · [sotl.as]', timeMs: Date.parse('2026-12-24T13:03:22.883Z') });
    // (earlier: the one gone QRT was still on, and the other's park is known beside its summit)
    const was = fromSota(SOTA_REAL.slice(3), Date.parse('2026-12-24T12:30:00Z'));
    expect(was.map((x) => x.call)).toEqual(['IK6BAK/P', 'EB2GKK/P', 'IU3GKJ/P']);
    expect(refOf(was[2]!, 'pota')).toBe('IT-1574');
    expect(refOf(was[2]!, 'sota')).toBe('I/VE-235');
  });
  it('WWFF: each call’s newest of the last hour, its area; none for one gone QRT', () => {
    const s = fromWwff(WWFF_REAL, now);
    expect(s.map((x) => [x.call, x.hz, x.mode, x.ref])).toEqual([
      ['DL3LJ', 7_016_000, 'CW', 'DLFF-0413'],
      ['HB9CBR/P', 21_056_000, 'CW', 'HBFF-0606'],
    ]);
    expect(refOf(s[1]!, 'sota')).toBe('HB/FR-036');
    expect(refOf(s[1]!, 'wwff')).toBe('HBFF-0606');
    expect(refOf(s[1]!, 'pota')).toBe('');
  });
  it('nothing from an empty, malformed or foreign answer', () => {
    for (const read of [fromSota, fromWwff])
      for (const bad of [[], {}, null, 'x', 5, [null], [{}], [[1]], [{ activator: 'DL3LJ', activatorCallsign: 'DL3LJ' }]]) expect(read(bad, now)).toEqual([]);
    expect(fromWwff([{ ...WWFF_REAL[0], frequency_khz: 'x' }, { ...WWFF_REAL[0], reference: '<b>' }, { ...WWFF_REAL[0], spot_time: null }, { ...WWFF_REAL[0], activator: 'A B' }], now)).toEqual([]);
    expect(fromSota([{ ...SOTA_REAL[0], frequency: null }, { ...SOTA_REAL[0], timeStamp: 'soon' }], now)).toEqual([]);
  });
  it('the split a comment says, in every feed and from the cluster', () => {
    expect(fromWwff([{ ...WWFF_REAL[0], remarks: 'UP 2' }], now)[0]!.splitHz).toBe(7_018_000);
    expect(fromSota([{ ...SOTA_REAL[0], comments: 'QSX 144.290' }], now)[0]!.splitHz).toBe(144_290_000);
    expect(fromPota([{ activator: 'K1ABC', frequency: '14040', mode: 'CW', reference: 'US-0001', spotTime: '2026-12-24T13:01:51', spotter: 'K2ABC', comments: 'up 1', name: 'Up 5 Park' }], now)[0]!.splitHz).toBe(14_041_000);
    const w = (comment: string, mode = 'CW') => fromWire({ source: 'cluster', call: '3Y0K', hz: 14_023_000n, mode, comment, spotter: 'G4XYZ', timeMs: BigInt(now), argb: 0 } as never, now)!;
    expect(w('UP 2').splitHz).toBe(14_025_000);
    expect('splitHz' in w('TNX UP LATE')).toBe(false);
    expect('splitHz' in w('UP 2', 'FT8')).toBe(false);
  });
  it('a split on its label and in its tooltip', () => {
    const s = { source: 'cluster', call: '3Y0K', hz: 14_023_000, mode: 'CW', comment: 'UP 2', spotter: '', timeMs: 0, expiresMs: 1, argb: 0, splitHz: 14_025_000 } as Spot;
    expect(labelOf(s)).toBe('3Y0K UP 2');
    expect(labelOf({ ...s, splitHz: undefined })).toBe('3Y0K');
    expect(spotTitle(s)).toContain('\nListens on 14025.0 kHz (UP 2)\nClick: tune to it in CWU, and set split to transmit where it listens');
    expect(spotTitle(s, false)).toMatch(/Click: tune to it in CWU$/);
  });
});

describe('references named in a comment', () => {
  it.each([
    ['also SOTA HB/FR-036', { sota: 'HB/FR-036' }],
    ['SOTA G/LD-001 cq', { sota: 'G/LD-001' }],
    ['w7a/mn-105', { sota: 'W7A/MN-105' }],
    ['DLFF-0413 / G/LD-001', { wwff: 'DLFF-0413', sota: 'G/LD-001' }],
    ['ALSO POTA IT-1574', { pota: 'IT-1574' }],
    ['POTA US-0001', { pota: 'US-0001' }],
    ['VEFF-0871 POTA CA-6594', { wwff: 'VEFF-0871', pota: 'CA-6594' }],
    // (tiles, castles and bunkers number theirs as parks do)
    ['TOTA OKR-1702', {}],
    ['US-0001', {}],
    ['NA-029', {}],
    ['599 5/9 tnx', {}],
    ['', {}],
  ])('%s', (c, want) => expect(refsNamed(c)).toEqual(want));
});
