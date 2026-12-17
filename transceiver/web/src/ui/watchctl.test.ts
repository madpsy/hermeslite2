import { describe, expect, it, vi } from 'vitest';

// (Leaflet wants a browser to load in; the page's storage is a stand-in)
vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {} });
});

import type { NoteIn } from '../engine/notify';
import * as Wt from '../engine/watch';
import { CAT, ftSeen, Watcher, type Env, type Seen } from './watchctl';

const ENT: Record<string, { name: string; continent: string; iso2: string }> = {
  '3D2': { name: 'Fiji', continent: 'OC', iso2: 'FJ' },
  '3Y0': { name: 'Bouvet', continent: 'AF', iso2: 'BV' },
  M9: { name: 'England', continent: 'EU', iso2: 'GB' },
  G: { name: 'England', continent: 'EU', iso2: 'GB' },
  K: { name: 'United States', continent: 'NA', iso2: 'US' },
};

function setup({ cfg: cfgIn, ...p }: Partial<Omit<Env, 'cfg'>> & { cfg?: Partial<Wt.WatchCfg> } = {}) {
  let now = 1_000_000_000_000;
  let keyed = false;
  const posted: NoteIn[] = [];
  const cfg: Wt.WatchCfg = { ...Wt.DEFAULT_WATCH, ...cfgIn };
  const env: Env = {
    now: () => now,
    me: () => 'M9PSY',
    cfg: () => cfg,
    entity: (c) => ENT[Object.keys(ENT).find((k) => c.startsWith(k)) ?? ''] ?? null,
    slot: () => ({ worked: 'dxcc', confirmed: 'dxcc' }),
    workedBands: () => [],
    evidence: () => null,
    inQso: () => false,
    ftAuto: () => false,
    loggedRecently: () => false,
    keyed: () => keyed,
    dx: () => [],
    post: (n) => posted.push(n),
    ...p,
  };
  const w = new Watcher(env);
  return { w, posted, at: (ms: number) => (now += ms), key: (k: boolean) => ((keyed = k), w.keyed(k)), cfg };
}

const cq = (p: Partial<Seen> = {}): Seen => ({ call: '3D2AG', band: '20m', mode: 'FT8', hz: 14_075_500, tuneHz: 14_074_000, snr: -12, at: 0, source: 'decoder', rx: 2, cq: true, cqTo: '', grid: 'RH91', text: 'CQ 3D2AG RH91', ...p });
const fiji = (p: Partial<Wt.Wanted> = {}): Wt.Wanted => ({ ...Wt.newWanted('a'), entities: ['Fiji'], ...p });

describe('the wanted list', () => {
  it('a CQ from a wanted entity: one alert, freshened while it goes on, a new one after a gap', () => {
    const { w, posted, at } = setup({ cfg: { wanted: [fiji({ note: 'need 20m' })] } });
    w.heard(cq());
    expect(posted).toHaveLength(1);
    const n = posted[0]!;
    expect(n).toMatchObject({ category: CAT.cq, level: 'alarm', title: '3D2AG, Fiji, calling CQ', quiet: true });
    expect(n.body).toBe('14.074 FT8 −12 dB · new one · need 20m');
    expect(n.actions?.map((a) => a.label)).toEqual(['Tune', 'Open decoder', 'Snooze 30 min']);
    expect(n.actions?.[0]?.args).toEqual({ hz: 14_074_000, mode: 'FT8' });
    at(15_000);
    w.heard(cq());
    expect(posted[1]!.coalesce).toBe(n.coalesce);
    at(5 * 60_000);
    w.heard(cq());
    expect(posted[2]!.coalesce).not.toBe(n.coalesce);
  });
  it('not while in a QSO with it, not logged already, not snoozed, not a spot unless asked', () => {
    expect(setup({ cfg: { wanted: [fiji()] }, inQso: () => true }).w.heard(cq())).toBeUndefined();
    const a = setup({ cfg: { wanted: [fiji()] }, inQso: () => true });
    a.w.heard(cq());
    expect(a.posted).toEqual([]);
    const b = setup({ cfg: { wanted: [fiji()] }, loggedRecently: () => true });
    b.w.heard(cq());
    expect(b.posted).toEqual([]);
    const c = setup({ cfg: { wanted: [fiji()] } });
    c.w.snooze('e:Fiji', 30);
    c.w.heard(cq());
    expect(c.posted).toEqual([]);
    c.at(31 * 60_000);
    c.w.heard(cq());
    expect(c.posted).toHaveLength(1);
    const d = setup({ cfg: { wanted: [fiji()] } });
    d.w.heard(cq({ source: 'spot', spotSource: 'RBN', spotter: 'DK9IP' }));
    expect(d.posted).toEqual([]);
    const e = setup({ cfg: { wanted: [fiji()], wantedSpots: true } });
    e.w.heard(cq({ source: 'spot', spotSource: 'RBN', spotter: 'DK9IP', mode: 'CW', rx: undefined }));
    expect(e.posted[0]!.body).toContain('spotted (RBN by DK9IP)');
    expect(e.posted[0]!.title).toBe('3D2AG, Fiji, spotted on 20m CW');
    expect(e.posted[0]!.actions?.map((a) => a.label)).toEqual(['Tune', 'Snooze 30 min']);
  });
  it('heard me: my call sent counts, a report of me counts, none: nothing', () => {
    const a = setup({ cfg: { wanted: [fiji({ heardMe: 'strict' })] } });
    a.w.heard(cq());
    expect(a.posted).toEqual([]);
    a.w.calledMe(cq({ cq: false, text: 'M9PSY 3D2AG -15' }));
    a.posted.length = 0;
    a.at(20 * 60_000);
    a.w.heard(cq());
    expect(a.posted[0]!.body).toContain('sent your call 20 min ago');
    const b = setup({ cfg: { wanted: [fiji({ heardMe: 'strict' })] }, evidence: () => ({ kind: 'hears', snr: -15, ageMs: 4 * 60_000 }) });
    b.w.heard(cq());
    expect(b.posted[0]!.body).toContain('heard you at −15 dB, 4 min ago');
  });
  it('held while transmitting, out after (expired ones dropped)', () => {
    const { w, posted, key, at } = setup({ cfg: { wanted: [fiji()] } });
    key(true);
    w.heard(cq());
    w.heard(cq({ call: '3D2XX' }));
    expect(posted).toEqual([]);
    at(10_000);
    key(false);
    expect(posted.map((n) => n.title)).toEqual(['3D2AG, Fiji, calling CQ', '3D2XX, Fiji, calling CQ']);
    key(true);
    w.heard(cq());
    at(3 * 60_000);
    key(false);
    expect(posted).toHaveLength(2);
  });
  it('a QRT spot is no CQ', () => {
    const { w, posted } = setup({ cfg: { wanted: [fiji()], wantedSpots: true } });
    w.heard(cq({ source: 'spot', text: 'QRT tnx' }));
    expect(posted).toEqual([]);
  });
});

describe('called me', () => {
  it('an FT message to me, unless the sequencer is answering', () => {
    const a = setup();
    a.w.calledMe(cq({ cq: false, text: 'M9PSY 3D2AG -15' }));
    expect(a.posted[0]).toMatchObject({ category: CAT.me, level: 'alarm', title: '3D2AG is calling you' });
    const b = setup({ ftAuto: (rx) => rx === 2 });
    b.w.calledMe(cq({ cq: false }));
    expect(b.posted).toEqual([]);
    const c = setup({ ftAuto: (rx) => rx === 2, slot: () => ({ worked: 'worked', confirmed: 'worked' }) });
    c.w.calledMe(cq({ cq: false, rx: 5 }));
    expect(c.posted[0]!.level).toBe('warn');
  });
  it('CW: not within 3 minutes of my transmitting (a QSO)', () => {
    const { w, posted, key, at } = setup();
    key(true);
    key(false);
    at(60_000);
    w.calledMe(cq({ mode: 'CW', cq: false, text: 'M9PSY DE 3D2AG K' }));
    expect(posted).toEqual([]);
    at(3 * 60_000);
    w.calledMe(cq({ mode: 'CW', cq: false, text: 'M9PSY DE 3D2AG K' }));
    expect(posted).toHaveLength(1);
  });
  it('my call said in a transcript', () => {
    const { w, posted } = setup();
    w.saidMyCall(1, 14_205_000, 'SSB', 'mike nine papa sierra yankee you are five nine');
    expect(posted[0]).toMatchObject({ category: CAT.me, title: 'Your call heard on 14.205 SSB' });
  });
  it("an FT decode read as heard, to me or not; AP decodes doubted", () => {
    const d = { message: 'M9PSY 3D2AG -15', snr: -14.6, freq: 1500, dialHz: 14_074_000, lowConfidence: false, ap: 0, periodMs: 5 };
    expect(ftSeen(d, 'FT8', 'decoder', 'M9PSY', 2)).toMatchObject({ toMe: true, seen: { call: '3D2AG', band: '20m', hz: 14_075_500, tuneHz: 14_074_000, snr: -15, rx: 2, cq: false } });
    expect(ftSeen({ ...d, ap: 2 }, 'FT8', 'skimmer', 'M9PSY')!.seen.lowConfidence).toBe(true);
    expect(ftSeen({ ...d, message: 'CQ DX 3D2AG RH91' }, 'FT8', 'skimmer', 'M9PSY')!.seen).toMatchObject({ cq: true, cqTo: 'DX', grid: 'RH91' });
  });
});

describe('the watchlist and DXpeditions', () => {
  const day = 86_400_000;
  it('a watched call, once in 30 minutes', () => {
    const { w, posted, at } = setup({ cfg: { words: ['K1*'] } });
    w.heard(cq({ call: 'K1ABC', grid: 'FN42' }));
    w.heard(cq({ call: 'K1ABC', grid: 'FN42' }));
    expect(posted.map((n) => [n.title, n.coalesce])).toEqual([
      ['K1ABC heard on 20m FT8', 'wl:K1ABC:20m#1'],
      ['K1ABC heard on 20m FT8', 'wl:K1ABC:20m#1'],
    ]);
    expect(posted[0]!.body).toContain('watching K1*');
    at(31 * 60_000);
    w.heard(cq({ call: 'K1ABC' }));
    expect(posted[2]!.coalesce).toBe('wl:K1ABC:20m#2');
  });
  it('an announced DXpedition heard: once a band and mode a day; QRT; its last day', () => {
    const now = 1_000_000_000_000;
    const d = { call: '3Y0J', prefixOnly: false, entity: 'Bouvet', startUnix: (now - 5 * day) / 1000, endUnix: (now + 3600_000) / 1000, dates: '', active: true, info: '' };
    const { w, posted } = setup({ dx: () => [d] });
    w.heard(cq({ call: '3Y0J', grid: '' }));
    expect(posted[0]).toMatchObject({ category: CAT.dx, level: 'alarm', title: '3Y0J heard on 20m FT8: Bouvet' });
    expect(posted[0]!.coalesce).toMatch(/^dx:3Y0J:20m:FT8:\d+$/);
    w.heard(cq({ call: '3Y0J', source: 'spot', text: 'QRT, tnx' }));
    expect(posted[1]).toMatchObject({ title: '3Y0J QRT' });
    w.tick();
    expect(posted[2]).toMatchObject({ title: '3Y0J (Bouvet) ends today', body: "Bouvet isn't in your log" });
  });
  it("a DXpedition's last day: not when worked and not wanted", () => {
    const now = 1_000_000_000_000;
    const d = { call: '3Y0J', prefixOnly: false, entity: 'Bouvet', startUnix: (now - 5 * day) / 1000, endUnix: (now + 3600_000) / 1000, dates: '', active: true, info: '' };
    const { w, posted } = setup({ dx: () => [d], workedBands: () => ['20m'] });
    w.tick();
    expect(posted).toEqual([]);
  });
});

describe('health and confirmations', () => {
  it('health posted while transmitting, not held', () => {
    const { w, posted, key } = setup();
    key(true);
    w.txOver({ startMs: 3, freqHz: 14_074_000, band: '20m', mode: 'FT8', result: 'transmit time-out (600 s)', cut: true, faults: [], swrAvg: 0, swrMax: 0, peakW: 0, amp: '' });
    expect(posted[0]).toMatchObject({ category: CAT.health, level: 'warn', title: 'TX stopped: the transmit time-out (600 s)' });
  });
  it('new confirmations: not on the first index', () => {
    const { w, posted } = setup();
    const idx = (conf: number[]): Wt.ConfIndex => ({ id: [1], book: [1], call: ['3Y0J'], band: ['20m'], mode: ['CW'], conf });
    w.logIndex({ id: [], book: [], call: [], band: [], mode: [] }, idx([1]), 1, () => 'Bouvet');
    expect(posted).toEqual([]);
    w.logIndex(idx([0]), idx([1]), 1, () => 'Bouvet');
    expect(posted[0]).toMatchObject({ category: CAT.confirmed, level: 'success', title: '3Y0J confirmed: Bouvet, DXCC 1' });
  });
});

describe('band openings', () => {
  it('said with a Tune to the band', () => {
    const { w, posted, at } = setup();
    const t0 = 1_000_000_000_000;
    for (let t = 0; t <= 75 * 60_000; t += 15_000) w.cycle('6m', 50_313_000, t0 + t);
    for (let i = 0; i < 8; i++) w.openings.add('6m', 'EU', `G${i}AA`, t0 + 70 * 60_000, -10);
    at(75 * 60_000);
    w.checkOpenings();
    expect(posted[0]).toMatchObject({ category: CAT.opening, title: '6m open to Europe: 8 stations in 10 min' });
    expect(posted[0]!.actions?.[0]?.args).toEqual({ hz: 50_313_000, mode: 'FT8' });
  });
});
