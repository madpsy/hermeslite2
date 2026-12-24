import { beforeEach, describe, expect, it, vi } from 'vitest';

const mem = new Map<string, string>();
vi.stubGlobal('localStorage', {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => void mem.set(k, String(v)),
  removeItem: (k: string) => void mem.delete(k),
});
beforeEach(() => mem.clear());

import { Core, type FromCore, type ToCore } from './core';
import { HeardList, MAX } from './heard';
import { BANDS, chanId, dialOf, MODE, MODES, modesOn, ofChan, type SkimMode } from './modes';
import { SkimPool, type PoolChan, type Port } from './pool';
import * as S from './settings';
import { onSkimCycle, Skimmer } from './skimmer';
import * as F from './stats';
import { fixes, Timing } from './timing';
import type * as reporting from '../reporting';

/** 2026-12-12 12:00:00 UTC. */
const T0 = 1_797_076_800_000;

function frame(id: number, rate: number, utcMs: number, n: number, gap = false): ArrayBuffer {
  const b = new ArrayBuffer(24 + 4 * n);
  const d = new DataView(b);
  d.setUint8(0, 0x24);
  d.setUint8(1, 24);
  d.setUint16(2, id, true);
  d.setUint8(6, gap ? 1 : 0);
  d.setUint32(8, rate, true);
  d.setFloat32(12, 1e-9, true);
  d.setBigInt64(16, BigInt(Math.round(utcMs * 1000)) * 1000n, true);
  for (let i = 0; i < 2 * n; i++) d.setInt16(24 + 2 * i, 1000, true);
  return b;
}

describe('modes and bands', () => {
  it('each band has only the modes it has', () => {
    expect(BANDS.filter((b) => !modesOn(b).includes('ft4'))).toEqual(['160']);
    expect(BANDS.every((b) => modesOn(b).includes('ft8') && modesOn(b).includes('wspr'))).toBe(true);
    expect(BANDS.reduce((n, b) => n + modesOn(b).length, 0)).toBe(48);
    expect(dialOf('20', 'ft8')).toBe(14.074e6);
    expect(dialOf('60', 'ft4')).toBe(5.357e6);
    expect(dialOf('160', 'ft4')).toBeNull();
  });
  it('channel numbers are one each, and read back', () => {
    const ids = BANDS.flatMap((b) => modesOn(b).map((m) => ({ b, m, id: chanId(b, m) })));
    expect(new Set(ids.map((x) => x.id)).size).toBe(48);
    for (const x of ids) expect(ofChan(x.id)).toEqual({ band: x.b, mode: x.m });
    expect(ofChan(0)).toBeNull();
    expect(ofChan(1000)).toBeNull();
  });
  it('the decoder’s part of a period is a whole number of the slice’s samples', () => {
    for (const m of MODES) {
      expect(Number.isInteger((m.decodeAt * m.rate) / 12000)).toBe(true);
      expect(Number.isInteger(12000 / m.rate) && Number.isInteger(768000 / m.rate)).toBe(true);
    }
  });
});

describe('settings', () => {
  it('kept whole', () => {
    const d = S.defaults();
    const s: S.SkimSettings = {
      on: true,
      bands: [...d.bands].reverse().map((b) => ({ band: b.band, modes: ['wspr'] as SkimMode[] })),
      depth: { ft8: 3, ft4: 1, ft2: 2, js8: 0, wspr: 2 },
      psk: false,
      wsprnet: false,
      openFilters: false,
      threads: 5,
    };
    for (const k of Object.keys(d) as (keyof S.SkimSettings)[]) expect(s[k], k).not.toEqual(d[k]);
    S.save(s);
    expect(S.load()).toEqual(s);
  });
  it('reporting is on at first', () => {
    expect(S.load()).toMatchObject({ on: false, psk: true, wsprnet: true, depth: { ft8: 2, ft4: 3, ft2: 3, js8: 0, wspr: 3 } });
  });
  it('made sane', () => {
    const s = S.clean({ on: 'yes', bands: [{ band: '20', modes: ['ft4', 'cw', 'ft8'] }, { band: '20', modes: [] }, { band: '160', modes: ['ft4'] }, { band: '6' }, null], depth: { ft8: 9 }, threads: 99 });
    expect(s.on).toBe(false);
    expect(s.bands.slice(0, 2)).toEqual([{ band: '20', modes: ['ft8', 'ft4', 'ft2', 'js8'] }, { band: '160', modes: [] }]);
    expect(new Set(s.bands.map((b) => b.band)).size).toBe(10);
    expect(s.depth.ft8).toBe(3);
    expect(s.threads).toBe(S.MAX_THREADS);
    expect(S.clean(null)).toEqual(S.defaults());
  });
  it('JS8 on 40 and 20 m at first, FT2 on 20, 15 and 10 m', () => {
    const on = (m: SkimMode) => S.defaults().bands.flatMap((b) => (b.modes.includes(m) ? [b.band] : []));
    expect(on('js8')).toEqual(['40', '20']);
    expect(on('ft2')).toEqual(['20', '15', '10']);
    for (const m of ['ft8', 'ft4', 'wspr'] as const) expect(on(m)).toEqual(['40', '30', '20', '17', '15', '10']);
  });
  it('kept before there was FT2 or JS8: they come in on their bands, where the band is in use; unticked since, they stay so', () => {
    const old = { bands: [{ band: '20', modes: ['ft8'] }, { band: '40', modes: [] }, { band: '15', modes: ['wspr'] }], depth: { ft8: 2, ft4: 3, wspr: 3 } };
    const s = S.clean(old);
    expect(s.bands.slice(0, 3)).toEqual([{ band: '20', modes: ['ft8', 'ft2', 'js8'] }, { band: '40', modes: [] }, { band: '15', modes: ['ft2', 'wspr'] }]);
    const off = S.tick(S.tick(s, '20', 'js8', false), '20', 'ft2', false);
    expect(S.clean(JSON.parse(JSON.stringify(off))).bands[0]).toEqual({ band: '20', modes: ['ft8'] });
  });
  it('bands ticked and moved', () => {
    let s = S.tick(S.defaults(), '12', 'wspr', true);
    s = S.tick(s, '12', 'ft8', true);
    expect(s.bands.find((b) => b.band === '12')!.modes).toEqual(['ft8', 'wspr']);
    expect(S.tick(s, '160', 'ft4', true).bands.find((b) => b.band === '160')!.modes).toEqual([]);
    s = S.move(s, '10', '160');
    expect(s.bands.map((b) => b.band).slice(0, 2)).toEqual(['10', '160']);
    s = S.move(s, '10', '80');
    expect(s.bands.map((b) => b.band).slice(0, 3)).toEqual(['160', '80', '10']);
  });
  it('threads by the computer’s', () => {
    expect([1, 2, 4, 8, 10, 16, 32].map(S.autoThreads)).toEqual([1, 1, 1, 5, 7, 8, 8]);
  });
});

describe('a worker', () => {
  const setup = () => {
    const out: FromCore[] = [];
    const done: string[] = [];
    let clock = T0;
    const core = new Core(
      async (mode, dial) => ({
        decode: (x, periodMs) => {
          done.push(`${mode} ${dial / 1e3} ${new Date(periodMs).toISOString().slice(14, 22)} ${x.length}`);
          clock += 100;
          return MODE[mode].decoder === 'wspr' ? { wspr: [] } : { ft: [] };
        },
        close: () => done.push(`close ${dial / 1e3}`),
      }),
      (m) => out.push(m),
      () => clock,
    );
    const open = (band: string, mode: SkimMode) => core.message({ type: 'open', id: chanId(band, mode), mode, dial: dialOf(band, mode)!, opts: {} });
    /** `ms` of a channel's frames from `from`, 100 ms each. */
    const feed = (band: string, mode: SkimMode, from: number, ms: number) => {
      for (let t = 0; t < ms; t += 100) core.message({ type: 'iq', buf: frame(chanId(band, mode), MODE[mode].rate, from + t, MODE[mode].rate / 10, t === 0), at: from + t + 100 });
    };
    const settle = () => new Promise((r) => setTimeout(r, 250));
    return { core, out, done, open, feed, settle };
  };

  it('cuts each period at its decode point and decodes it as 12 kHz audio', async () => {
    const { out, done, open, feed, settle } = setup();
    open('20', 'ft8');
    feed('20', 'ft8', T0, 14_300);
    await settle();
    expect(done).toEqual([]);
    feed('20', 'ft8', T0 + 14_300, 200);
    await settle();
    expect(done).toEqual(['ft8 14074 00:00.00 180000']);
    const c = out.find((m) => m.type === 'cycle')!;
    expect(c).toMatchObject({ id: chanId('20', 'ft8'), periodMs: T0, ms: 100, fill: 1 });
  });

  it('all due at once: the one whose next period ends soonest first', async () => {
    const { done, open, feed, settle } = setup();
    open('20', 'wspr');
    open('40', 'ft8');
    open('20', 'ft4');
    feed('20', 'wspr', T0, 114_100);
    feed('40', 'ft8', T0 + 90_000, 14_500);
    feed('20', 'ft4', T0 + 105_000, 6_200);
    await settle();
    expect(done.map((d) => d.split(' ')[0])).toEqual(['ft8', 'ft4', 'wspr']);
  });

  it('a newer period overtakes one still waiting, and says so', async () => {
    const { out, done, open, feed, settle } = setup();
    open('20', 'ft8');
    feed('20', 'ft8', T0, 44_500);
    await settle();
    expect(out.filter((m) => m.type === 'skipped').map((m) => (m as { periodMs: number }).periodMs)).toEqual([T0, T0 + 15_000]);
    expect(done).toEqual(['ft8 14074 00:30.00 180000']);
  });

  it('most of a period missing: not decoded, and said so; its channel closed: nothing more', async () => {
    const { out, done, core, open, feed, settle } = setup();
    open('20', 'ft8');
    feed('20', 'ft8', T0 + 10_000, 4_600);
    await settle();
    expect(done).toEqual([]);
    expect(out).toMatchObject([{ type: 'short', periodMs: T0 }]);
    feed('20', 'ft8', T0 + 15_000, 14_500);
    core.message({ type: 'close', id: chanId('20', 'ft8') });
    await settle();
    expect(done).toEqual([]);
  });

  it('a decoder that fails says so', async () => {
    const out: FromCore[] = [];
    const core = new Core(
      () => Promise.reject(new Error('no file')),
      (m) => out.push(m),
    );
    core.message({ type: 'open', id: 1, mode: 'ft8', dial: 1.84e6, opts: {} });
    for (let t = 0; t < 14_500; t += 100) core.message({ type: 'iq', buf: frame(1, 4000, T0 + t, 400), at: T0 + t });
    await new Promise((r) => setTimeout(r, 30));
    expect(out.at(-1)).toMatchObject({ type: 'failed', message: 'no file' });
  });
});

describe('the pool', () => {
  const setup = () => {
    const ports: { got: ToCore[]; closed: boolean; say: (m: FromCore) => void; die: (w: string) => void }[] = [];
    let now = T0;
    const heard: FromCore[] = [];
    const fails: string[] = [];
    const pool = new SkimPool(
      (say, die): Port => {
        const p = { got: [] as ToCore[], closed: false, say, die };
        ports.push(p);
        return { post: (m) => p.got.push(m), close: () => (p.closed = true) };
      },
      (m) => heard.push(m),
      (w) => fails.push(w),
      () => now,
    );
    const ch = (band: string, mode: SkimMode): PoolChan => ({ id: chanId(band, mode), mode, dial: dialOf(band, mode)!, opts: { depth: 2 } });
    const cycle = (id: number, ms: number, periodMs = T0): void => {
      const w = pool.where(id);
      const live = ports.filter((p) => !p.closed);
      live[w]!.say({ type: 'cycle', id, periodMs, at: 0, done: 0, ms, fill: 1, found: { ft: [] } });
    };
    return { ports, pool, heard, fails, ch, cycle, at: (t: number) => (now = t) };
  };
  const bands = ['40', '30', '20', '17', '15', '10'];

  it('spreads the bands over its threads, no more threads than channels', () => {
    const { ports, pool, ch } = setup();
    pool.set(bands.map((b) => ch(b, 'ft8')), 3);
    expect(pool.threads).toBe(3);
    expect(ports.map((p) => p.got.filter((m) => m.type === 'open').length)).toEqual([2, 2, 2]);
    pool.set([ch('20', 'ft8')], 8);
    expect(pool.threads).toBe(1);
    expect(pool.where(chanId('20', 'ft8'))).toBe(0);
    pool.set([], 8);
    expect(ports.every((p) => p.closed)).toBe(true);
  });

  it('a channel stays where it is when others come and go, and takes a new depth there', () => {
    const { ports, pool, ch } = setup();
    pool.set([ch('40', 'ft8'), ch('20', 'ft8')], 4);
    const w = pool.where(chanId('20', 'ft8'));
    pool.set([ch('40', 'ft8'), { ...ch('20', 'ft8'), opts: { depth: 3 } }, ch('15', 'ft8')], 4);
    expect(pool.where(chanId('20', 'ft8'))).toBe(w);
    expect(ports[w]!.got.map((m) => m.type)).toEqual(['open', 'opts']);
  });

  it('two slow bands on one thread are parted, between periods only, and it then settles', () => {
    const { ports, pool, ch, cycle, at } = setup();
    pool.set(bands.map((b) => ch(b, 'ft8')), 3);
    const [a, b] = bands.map((x) => chanId(x, 'ft8')).filter((id, _, all) => pool.where(id) === pool.where(all[0]!)) as [number, number];
    at(T0 + 16_000);
    cycle(a, 3000);
    cycle(b, 3000);
    expect(pool.where(a)).toBe(pool.where(b));
    at(T0 + 14_900);
    cycle(b, 3000);
    expect(pool.where(a)).not.toBe(pool.where(b));
    const opens = () => ports.reduce((n, p) => n + p.got.filter((m) => m.type === 'open').length, 0);
    const n = opens();
    for (let k = 0; k < 20; k++) for (const x of bands) cycle(chanId(x, 'ft8'), [a, b].includes(chanId(x, 'ft8')) ? 3000 : 300);
    expect(opens() - n).toBeLessThanOrEqual(2);
    expect(pool.busiest()).toBeLessThan(0.25);
  });

  it('a worker that dies, or whose decoder fails, is replaced, with its channels', () => {
    const { ports, pool, fails, ch } = setup();
    pool.set([ch('40', 'ft8'), ch('20', 'ft8')], 1);
    ports[0]!.die('out of memory');
    expect(ports[0]!.closed).toBe(true);
    expect(ports[1]!.got.filter((m) => m.type === 'open')).toHaveLength(2);
    ports[1]!.say({ type: 'failed', id: chanId('20', 'ft8'), periodMs: T0, message: 'trap' });
    expect(ports[2]!.got.filter((m) => m.type === 'open')).toHaveLength(2);
    expect(fails).toEqual(['out of memory', 'trap']);
    // (the old one's last words go nowhere)
    ports[0]!.die('again');
    expect(ports).toHaveLength(3);
  });

  it('frames go to their channel’s thread', () => {
    const { ports, pool, ch } = setup();
    pool.set([ch('40', 'ft8'), ch('20', 'ft8')], 2);
    const id = chanId('20', 'ft8');
    expect(pool.frame(id, frame(id, 4000, T0, 4), T0)).toBe(true);
    expect(ports[pool.where(id)]!.got.at(-1)!.type).toBe('iq');
    expect(pool.frame(999, frame(999, 4000, T0, 4), T0)).toBe(false);
  });
});

describe('falling behind', () => {
  const P = 15_000;
  it('over the period, or a cycle dropped: behind; four good ones clear it', () => {
    const t = new Timing();
    t.took('ft8', T0, 2000);
    t.took('ft8', T0, 3000);
    expect(t.get('ft8')).toEqual({ ms: 3000, level: 'ok', bands: [], dropped: 0 });
    t.took('ft8', T0 + P, 15_100);
    expect(t.get('ft8').level).toBe('behind');
    for (let i = 2; i <= 4; i++) t.took('ft8', T0 + i * P, 2000);
    expect(t.get('ft8').level).toBe('behind');
    t.took('ft8', T0 + 5 * P, 2000);
    expect(t.get('ft8').level).toBe('ok');
    t.dropped('ft8', '10', T0 + 6 * P);
    t.dropped('ft8', '12', T0 + 6 * P);
    expect(t.get('ft8')).toMatchObject({ level: 'behind', bands: ['10', '12'], dropped: 2, ms: 2000 });
    expect(t.level()).toBe('behind');
    expect(t.get('wspr')).toMatchObject({ ms: null, level: 'ok' });
  });
  it('three quarters of it, three running: close', () => {
    const t = new Timing();
    t.took('ft4', T0, 6000);
    t.took('ft4', T0 + 7500, 6000);
    expect(t.get('ft4').level).toBe('ok');
    t.took('ft4', T0 + 15_000, 6000);
    expect(t.get('ft4').level).toBe('close');
    for (let i = 3; i < 7; i++) t.took('ft4', T0 + i * 7500, 500);
    expect(t.get('ft4').level).toBe('ok');
  });
  it('what would help: threads, depth, the last band', () => {
    const s = S.defaults();
    const f = fixes(s, 'ft8', 5, 8);
    expect(f.map((x) => x.text)).toEqual(['6 threads', 'FT8 at depth 1', 'no FT8 on 10 m']);
    expect(f[0]!.to.threads).toBe(6);
    expect(f[1]!.to.depth).toEqual({ ...s.depth, ft8: 1 });
    expect(f[2]!.to.bands.find((b) => b.band === '10')!.modes).toEqual(['ft4', 'ft2', 'wspr']);
    expect(fixes({ ...s, depth: { ...s.depth, ft8: 1 } }, 'ft8', 7, 8).map((x) => x.text)).toEqual(['no FT8 on 10 m']);
    // (JS8 has no depth)
    expect(fixes(s, 'js8', 7, 8).map((x) => x.text)).toEqual(['no JS8 on 20 m']);
  });
});

describe('figures', () => {
  it('each cell’s last cycle and total, kept', () => {
    let f = F.load(T0);
    expect(f).toEqual({ since: T0, cells: {} });
    f = F.decoded(f, '20', 'ft8', T0, [-3, -20, 5]);
    f = F.decoded(f, '20', 'ft8', T0 + 15_000, [-10]);
    f = F.decoded(f, '20', 'wspr', T0, []);
    f = F.decoded(f, '40', 'ft8', T0, [1, 2]);
    f = F.missed(F.missed(f, '20', 'ft8', 'short'), '20', 'ft8', 'dropped');
    expect(F.cell(f, '20', 'ft8')).toEqual({ last: 1, lastAt: T0 + 15_000, total: 4, cycles: 2, best: 3, short: 1, dropped: 1, lo: -20, hi: 5 });
    expect(F.sum(f, { band: '20' })).toEqual({ last: 1, total: 4 });
    expect(F.sum(f, { mode: 'ft8' })).toEqual({ last: 3, total: 6 });
    F.save(f);
    expect(F.load(0)).toEqual(f);
    mem.set(F.KEY, '{"since":1,"cells":{"20|ft8":{"total":"x"},"9|ft8":{}}}');
    expect(F.load(0)).toEqual({ since: 1, cells: { '20|ft8': F.EMPTY } });
  });
});

describe('who has been heard', () => {
  it('one a station, band and mode; its locator kept; the oldest go', () => {
    const h = new HeardList();
    const x = { call: 'K1ABC', band: '20', mode: 'ft8' as const, grid: 'FN42', hz: 14.0755e6, snr: -5, at: T0 };
    h.add(x);
    h.add({ ...x, grid: '', snr: -12, at: T0 + 15_000 });
    h.add({ ...x, band: '40' });
    expect(h.all()).toHaveLength(2);
    expect(h.all()[0]).toMatchObject({ band: '20', grid: 'FN42', snr: -12, best: -5, count: 2, first: T0, at: T0 + 15_000 });
    for (let i = 0; i < MAX; i++) h.add({ ...x, call: `A${i}` });
    expect(h.size).toBe(MAX);
    expect(h.all().some((y) => y.call === 'K1ABC')).toBe(false);
  });
});

describe('the skimmer', () => {
  const setup = () => {
    const ports: { got: ToCore[]; closed: boolean; say: (m: FromCore) => void }[] = [];
    let now = T0;
    const sent: { bands: { key: string; chans: { id: number; centerHz: number }[] }[]; take: boolean; openFilters: boolean }[] = [];
    const reports: reporting.Cycle[] = [];
    const notes: string[] = [];
    const s = new Skimmer({
      make: (say) => {
        const p = { got: [] as ToCore[], closed: false, say };
        ports.push(p);
        return { post: (m) => p.got.push(m), close: () => (p.closed = true) };
      },
      cores: 8,
      now: () => now,
      report: (c) => reports.push(c),
      behind: (t) => notes.push(t),
    });
    s.attach((m) => (sent.push(m.value as never), sent.length));
    const say = (m: FromCore) => ports.filter((p) => !p.closed).forEach((p) => p.got.some((g) => g.type === 'open' && g.id === m.id) && p.say(m));
    return { s, sent, ports, reports, notes, say, at: (t: number) => (now = t), live: () => ports.filter((p) => !p.closed).length };
  };
  const ft = (message: string, snr: number, lowConfidence = false) => ({ snr, dt: 0.1, freq: 1200, message, lowConfidence, ap: 0 });

  it('asks for what is ticked, when there’s a radio and it’s on', () => {
    const { s, sent, live } = setup();
    s.setRadio(1);
    expect(sent).toEqual([]);
    expect(live()).toBe(0);
    s.set({ ...s.settings, on: true });
    expect(sent.at(-1)!.take).toBe(true);
    expect(sent.at(-1)!.bands.map((b) => b.key)).toEqual(['40', '30', '20', '17', '15', '10']);
    expect(sent.at(-1)!.bands[2]!.chans.map((c) => c.centerHz)).toEqual([14_075_650, 14_081_650, 14_085_650, 14_079_650, 14_097_100]);
    // (FT2 and JS8 run on: no period for the server to keep whole)
    expect((sent.at(-1)!.bands[2]!.chans as unknown as { periodMs: number }[]).map((c) => c.periodMs)).toEqual([15_000, 7500, 0, 0, 120_000]);
    expect(live()).toBe(5);
    expect(s.get().state).toBe('running');
    // the connection lost, and back: carries on, not taken from another page
    s.setRadio(null);
    expect([live(), s.get().state]).toEqual([0, 'no radio']);
    s.setRadio(1);
    expect(sent.at(-1)!.take).toBe(false);
    expect(live()).toBe(5);
    s.set({ ...s.settings, on: false });
    expect(sent.at(-1)!.bands).toEqual([]);
    expect(live()).toBe(0);
  });

  it('on or off is each radio’s own', () => {
    const { s, sent, live } = setup();
    s.setRadio(1, '00:1c:c0:a2:3f:15');
    s.set({ ...s.settings, on: true });
    expect([s.get().state, live()]).toEqual(['running', 5]);
    // the receive-only radio: off there, nothing asked
    s.setRadio(null);
    const n = sent.length;
    s.setRadio(2, '00:1c:c0:a2:3f:14');
    expect([s.get().state, live(), sent.length]).toEqual(['off', 0, n]);
    // and back: on again
    s.setRadio(null);
    s.setRadio(1, '00:1c:c0:a2:3f:15');
    expect([s.get().state, live(), sent.at(-1)!.bands.length]).toEqual(['running', 5, 6]);
    expect([S.onFor('00:1c:c0:a2:3f:15'), S.onFor('00:1c:c0:a2:3f:14')]).toEqual([true, false]);
  });

  it('turned off here: off for the radio, whichever page runs it', () => {
    const { s, sent, live } = setup();
    s.set({ ...s.settings, on: true });
    s.setRadio(1);
    s.onState({ replaced: true, bands: [] } as never);
    expect(s.get().state).toBe('elsewhere');
    s.set({ ...s.settings, on: false });
    expect([sent.at(-1)!.bands, sent.at(-1)!.take]).toEqual([[], true]);
    expect([s.get().state, live()]).toEqual(['off', 0]);
  });

  it('off here, another page running it: turned off from here', () => {
    const { s, sent } = setup();
    s.setRadio(1, '00:1c:c0:a2:3f:15');
    const n = sent.length;
    s.stopRadio();
    expect(sent.length).toBe(n + 1);
    expect([sent.at(-1)!.bands, sent.at(-1)!.take]).toEqual([[], true]);
    expect(s.get().state).toBe('off');
  });

  it('turned off in another page: off here too, and not asked for again', () => {
    const { s, sent, live, at } = setup();
    s.setRadio(1, '00:1c:c0:a2:3f:15');
    s.set({ ...s.settings, on: true });
    expect(live()).toBe(5);
    s.onState({ replaced: false, stopped: true, bands: [] } as never);
    expect([s.get().state, live(), s.settings.on, S.onFor('00:1c:c0:a2:3f:15')]).toEqual(['off', 0, false, false]);
    const n = sent.length;
    at(T0 + 60_000);
    s.tick();
    expect(sent.length).toBe(n);
  });

  it('another page runs it: stands aside, looks again, and takes it when told to', () => {
    const { s, sent, live, at } = setup();
    s.set({ ...s.settings, on: true });
    s.setRadio(1);
    s.onState({ replaced: true, bands: [] } as never);
    expect([s.get().state, live()]).toEqual(['elsewhere', 0]);
    const n = sent.length;
    at(T0 + 5000);
    s.tick();
    expect(sent.length).toBe(n);
    at(T0 + 11_000);
    s.tick();
    expect([sent.length, sent.at(-1)!.take, live()]).toEqual([n + 1, false, 0]);
    // it had gone
    s.onState({ replaced: false, bands: [{ key: '20', ddc: 3, shared: false, rate: 48e3 }] } as never);
    expect([s.get().state, live(), s.get().bands['20']!.ddc]).toEqual(['running', 5, 3]);
    s.onState({ replaced: true, bands: [] } as never);
    s.take();
    expect([s.get().state, sent.at(-1)!.take]).toEqual(['running', true]);
  });

  it('a cycle’s decodes: the figures, who was heard, the QSOs window’s list, the report', () => {
    const { s, reports, say } = setup();
    s.set({ ...s.settings, on: true });
    s.setRadio(1);
    const id = chanId('20', 'ft8');
    say({ type: 'start', id, periodMs: T0, at: T0 + 14_400 });
    say({ type: 'cycle', id, periodMs: T0, at: T0 + 14_400, done: T0 + 16_000, ms: 900, fill: 1, found: { ft: [ft('CQ K1ABC FN42', -5), ft('W9XYZ K1ABC -10', -6), ft('CQ ZZ9ZZ AA00', -24, true)] } });
    const v = s.get();
    expect(F.cell(v.figures, '20', 'ft8')).toMatchObject({ last: 3, total: 3, cycles: 1 });
    expect(v.timing.ft8).toMatchObject({ ms: 1600, level: 'ok' });
    expect(s.heard.all().map((h) => [h.call, h.grid, h.count, h.hz])).toEqual([['K1ABC', 'FN42', 2, 14_075_200]]);
    expect(s.ftDecodes()).toHaveLength(3);
    expect(reports).toHaveLength(1);
    expect(reports[0]).toMatchObject({ mode: 'FT8', dialHz: 14.074e6, periodMs: T0, psk: true, skimmer: true });
    expect(reports[0]!.ft).toHaveLength(3);
    const w = { snr: -20.4, dt: 0, freq: 14.097099, drift: 0, message: 'G4ABC IO91 23', callsign: 'G4ABC', grid: 'IO91', power: 23, allWsprLine: 'line' };
    say({ type: 'cycle', id: chanId('20', 'wspr'), periodMs: T0, at: 0, done: 300, ms: 300, fill: 1, found: { wspr: [w, { ...w, callsign: '<...>', grid: '' }] } });
    expect(reports[1]).toMatchObject({ mode: 'WSPR', wspr: ['line', 'line'], psk: true, wsprnet: true });
    expect(s.heard.all().map((h) => h.call)).toEqual(['K1ABC', 'G4ABC']);
    expect(s.wsprDecodes()).toHaveLength(2);
  });

  it('FT2: each decode in its own period, in the figures, the lists and the reports', () => {
    const { s, reports, say } = setup();
    s.set({ ...s.settings, on: true });
    s.setRadio(1);
    const seen: string[] = [];
    const off = onSkimCycle((c) => seen.push(`${c.mode} ${c.periodMs - T0} ${c.ft.length}`));
    say({ type: 'cycle', id: chanId('20', 'ft2'), periodMs: T0, at: 0, done: 100, ms: 100, fill: 1, found: { ft: [{ ...ft('CQ K1ABC FN42', -5), periodMs: T0 }, { ...ft('CQ G4ABC IO91', -9), periodMs: T0 - 3750 }] } });
    say({ type: 'cycle', id: chanId('20', 'ft2'), periodMs: T0 + 3750, at: 0, done: 100, ms: 100, fill: 1, found: { ft: [] } });
    off();
    expect(seen).toEqual(['FT2 0 1', 'FT2 -3750 1', 'FT2 3750 0']);
    expect(s.ftDecodes().map((d) => [d.mode, d.periodMs - T0, d.dialHz])).toEqual([['ft2', 0, 14.084e6], ['ft2', -3750, 14.084e6]]);
    expect(F.cell(s.get().figures, '20', 'ft2')).toMatchObject({ last: 0, total: 2, cycles: 2, best: 2 });
    expect(reports.filter((r) => r.ft.length).map((r) => [r.mode, r.periodMs - T0, r.ft[0]!.message, r.skimmer])).toEqual([['FT2', 0, 'CQ K1ABC FN42', true], ['FT2', -3750, 'CQ G4ABC IO91', true]]);
    expect(s.heard.all().map((h) => [h.call, h.mode])).toEqual([['K1ABC', 'ft2'], ['G4ABC', 'ft2']]);
  });

  it('JS8: its frames in the figures, who was heard, its messages to the QSOs window, its spots reported', () => {
    const { s, reports, say } = setup();
    s.set({ ...s.settings, on: true });
    s.setRadio(1);
    const msgs: string[] = [];
    const off = onSkimCycle((c) => msgs.push(...(c.js8 ?? []).map((m) => `${m.from}>${m.to} ${m.cmd} ${m.num}`)));
    const at = { utc: T0, submode: 0, snr: -12, freq: 1200 };
    const frame = { ...at, dt: 0, kind: 3, quality: 1, unsure: false, frame: 'x', from: 'K1ABC', to: 'G4ABC', text: 'K1ABC: G4ABC SNR -07' };
    const message = { ...at, heard: T0 + 13_000, from: 'K1ABC', to: 'G4ABC', cmd: 'SNR', num: '-07', grid: '', text: '', relay: '', toMe: false, sum: true };
    const news = { frames: [frame, { ...frame, snr: -3, utc: T0 + 5000 }], messages: [message], rows: [], gone: [], runs: [], calls: [{ ...at, call: 'K1ABC', grid: 'FN42', cq: 0 }, { ...at, call: '<....>', grid: '', cq: 0 }], spots: [{ ...at, call: 'K1ABC', grid: 'FN42' }] };
    say({ type: 'cycle', id: chanId('40', 'js8'), periodMs: T0, at: 0, done: 100, ms: 100, fill: 1, found: { js8: news } });
    off();
    expect(F.cell(s.get().figures, '40', 'js8')).toMatchObject({ last: 2, total: 2, lo: -12, hi: -3 });
    expect(s.heard.all().map((h) => [h.call, h.mode, h.grid, h.hz])).toEqual([['K1ABC', 'js8', 'FN42', 7_079_200]]);
    expect(msgs).toEqual(['K1ABC>G4ABC SNR -07']);
    expect(s.ftDecodes().map((d) => [d.js8, d.message, d.shown])).toEqual([[true, 'G4ABC K1ABC -07', 'K1ABC: G4ABC SNR -07']]);
    expect(reports).toHaveLength(2);
    expect(reports[1]).toMatchObject({ mode: 'JS8', dialHz: 7.078e6, psk: false, skimmer: true, ft: [{ message: 'K1ABC: G4ABC SNR -07', snr: -12 }] });
    expect(reports[0]).toMatchObject({ mode: 'JS8', dialHz: 7.078e6, periodMs: T0, psk: true, wsprnet: false, skimmer: true, ft: [{ message: 'K1ABC: FN42', snr: -12, freq: 1200 }] });
  });

  it('behind: told once, and seen before a decode that never ends is over', () => {
    const { s, notes, say, at } = setup();
    s.set({ ...s.settings, on: true });
    s.setRadio(1);
    const id = chanId('20', 'ft8');
    say({ type: 'start', id, periodMs: T0, at: T0 + 14_400 });
    at(T0 + 25_000);
    s.tick();
    expect(s.get().level).toBe('ok');
    at(T0 + 30_000);
    s.tick();
    s.tick();
    expect(s.get().level).toBe('behind');
    expect(notes).toEqual(['The skimmer’s FT8 decoding is falling behind']);
    say({ type: 'skipped', id, periodMs: T0 + 15_000, at: T0 + 29_400 });
    expect(s.get().timing.ft8).toMatchObject({ dropped: 1, bands: ['20'] });
    expect(F.cell(s.get().figures, '20', 'ft8').dropped).toBe(1);
    // a lower depth: judged afresh
    s.set({ ...s.settings, depth: { ...s.settings.depth, ft8: 1 } });
    expect(s.get().timing.ft8.level).toBe('ok');
  });

  it('a refusal is its own', () => {
    const { s, sent } = setup();
    s.set({ ...s.settings, on: true });
    s.setRadio(1);
    expect(s.onError(999, 'x')).toBe(false);
    expect(s.onError(sent.length, 'too many')).toBe(true);
    expect(s.get().error).toBe('too many');
  });
});
