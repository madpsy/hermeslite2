// The bookmarks as the page works them: what's saved from a point or a receiver, what a recall sends (and never), and
// two pages at one list, over a stand-in for the server's API that keeps to its rules (server: station::bookmarks).

import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {}, dispatchEvent: () => true });
  g.document = { addEventListener: () => {}, visibilityState: 'visible' };
});
const attach = vi.hoisted(() => vi.fn());
vi.mock('./decwin', async (orig) => ({ ...(await orig<object>()), attach }));

import { create } from '@bufbuild/protobuf';
import { useStore } from '../store';
import * as B from '../engine/bookmarks';
import * as C from '../engine/rxcaps';
import { useNotify, runAction } from '../engine/notify';
import type { Spot } from '../engine/spots';
import { KiwiDemod, Mode, ReceiverParamsSchema, ReceiverStateSchema, type ReceiverParams } from '../wire/gen/control_pb';
import * as bm from './bmctl';
import * as tune from './tunectl';

// ---- the server's side
let rows: B.Bookmark[] = [];
let nextId = 1;
let version = 1;
let down = false;
const reply = (status: number, j: unknown) => ({ ok: status < 400, status, json: () => Promise.resolve(j) }) as Response;
const server = vi.fn((url: string, init: RequestInit): Promise<Response> => {
  if (down) return Promise.reject(new TypeError('Failed to fetch'));
  const body = (init.body ? JSON.parse(init.body as string) : {}) as { bookmarks: B.Bookmark[]; ids: number[]; patch: { set?: Record<string, unknown> }; from: string; to: string };
  const did = (j: object) => (version++, Promise.resolve(reply(200, j)));
  switch (`${init.method} ${url.replace('/api/bookmarks', '')}`) {
    case 'GET ':
      return Promise.resolve(reply(200, { version, bookmarks: structuredClone(rows) }));
    case 'POST ': {
      const add = body.bookmarks.map((b) => ({ ...b, id: nextId++, created_ms: Date.now(), updated_ms: 0, used_ms: b.used_ms ?? 0 }));
      if (add.some((b) => !b.name)) return Promise.resolve(reply(400, { error: 'a bookmark needs a name' }));
      rows.push(...add);
      return did({ ids: add.map((b) => b.id) });
    }
    case 'PATCH ': {
      const hit = rows.filter((b) => body.ids.includes(b.id));
      if (!hit.length) return Promise.resolve(reply(404, { error: 'no such bookmark: it has been deleted' }));
      const { set, ...rest } = body.patch;
      for (const b of hit) {
        Object.assign(b, rest);
        for (const [k, v] of Object.entries(set ?? {})) if (v === null) delete b.set[k as B.SettingKey];
          else Object.assign(b.set, { [k]: v });
      }
      return did({ changed: hit.length, gone: [] });
    }
    case 'POST /delete': {
      const ids = body.ids;
      const deleted = rows.filter((b) => ids.includes(b.id));
      rows = rows.filter((b) => !ids.includes(b.id));
      return did({ deleted });
    }
    case 'POST /group':
      for (const b of rows) if (b.group === body.from) b.group = body.to;
      return did({ changed: 1 });
    case 'POST /used':
      return Promise.resolve(reply(200, { ok: true }));
  }
  return Promise.resolve(reply(500, {}));
});

(globalThis as Record<string, unknown>).fetch = server;

// ---- the page's
type Sent = { case: string; value: { receiverId?: number; clientRef?: bigint; params?: Partial<ReceiverParams> } };
let sent: Sent[] = [];
let toast = '';
const st = () => useStore.getState();
let nextRx = 0;
/** Receivers at these: a fresh id each time (the dial last sent to one is remembered for a moment). */
const rx = (hz: number, params: object = {}, more: object = {}) => {
  const id = ++nextRx;
  const r = create(ReceiverStateSchema, { receiverId: id, params: create(ReceiverParamsSchema, { freqMhz: BigInt(Math.round(hz)) * 1000n, mode: Mode.USB, lowHz: 100, highHz: 2800, ...params }), ...more });
  useStore.setState({ receivers: { ...st().receivers, [id]: r }, selectedRx: st().selectedRx ?? id });
  return id;
};
const mk = (p: Partial<B.Bookmark>): B.Bookmark => ({ ...B.blank({ name: 'x', hz: 7e6 }), id: 90, created_ms: 1, updated_ms: 1, used_ms: 0, ...p });
const updates = () => sent.filter((m) => m.case === 'receiverUpdate').map((m) => m.value.params!);
const toasts = () => useNotify.getState().toasts.map((t) => t.note);
const flush = async () => {
  for (let i = 0; i < 20; i++) await Promise.resolve();
};
const press = async (label: string) => {
  const n = toasts().findLast((x) => x.actions.some((a) => a.label === label))!;
  expect((await runAction(n.actions.find((a) => a.label === label)!, n, { full: true, now: Date.now(), ask: () => true })).ok).toBe(true);
  await flush();
};
const twoMetres = [{ name: '2m', rfHz: 144e6, ifHz: 28e6, widthHz: 2e6, rxOc: 0, txOc: 0, maxDrive: 4, pa: false }];

beforeEach(() => {
  rows = [];
  sent = [];
  toast = '';
  down = false;
  attach.mockClear();
  server.mockClear();
  useNotify.setState({ toasts: [], history: [] });
  bm.useBm.setState({ list: [], version: 0, denied: '', show: true, hidden: [], editing: null, managing: false, last: null });
  useStore.setState({
    receivers: {},
    selectedRx: null,
    txRx: null,
    tx: null,
    track: null,
    locked: {},
    decoders: {},
    spots: [],
    xvtr: '',
    bound: 1 as never,
    radios: [{ radioId: 1, transverters: twoMetres }] as never,
    access: 'full',
    send: (m: unknown) => void sent.push(m as Sent),
  } as never);
});
/** The words of the last passing notice. */
const last = () => (toast = toasts().at(-1)?.title ?? '');

describe('one made', () => {
  const at = (hz: number, r: number | null, spot: Spot | null = null) => bm.draftHere({ hz, rx: r, spot });
  const spot = (call: string, hz: number, mode = 'CW'): Spot => ({ source: 'cluster', call, hz, mode, comment: 'up 2', spotter: 'x', timeMs: 0, expiresMs: Infinity, argb: 0 });

  it('the receiver as it is, wherever on the pane the click was', () => {
    const a = rx(14_100_123);
    st().set({ steps: { USB: 500 } });
    for (const hz of [14_074_212, 14_100_123, 14_349_000]) expect(at(hz, a)).toMatchObject({ name: '14.100.123 USB', hz: 14_100_123, mode: 'USB', low: 100, high: 2800, set: {}, shown: true });
    // (a pane with none of its own in view: the selected one)
    st().set({ selectedRx: a });
    expect(at(7.1e6, null)).toMatchObject({ hz: 14_100_123, mode: 'USB' });
  });
  it('neither RIT nor the CW pitch moves it: it’s where the dial is', () => {
    const a = rx(14.02e6, { mode: Mode.CWU, lowHz: -250, highHz: 250, cwPitchHz: 700, rit: { on: true, hz: 350 } });
    expect(at(14_033_000, a)).toMatchObject({ hz: 14.02e6, mode: 'CWU', low: -250, high: 250 });
  });
  it('on a transverter’s band, at its frequency on the air', () => {
    st().set({ xvtr: '2m' });
    expect(at(28_350_100, rx(28.3e6))).toMatchObject({ hz: 144.3e6, name: '144.300.00 USB' });
    // (a receiver that isn't the radio's has no transverter)
    expect(at(28.35e6, rx(28.3e6, {}, { ubersdr: {} })).hz).toBe(28.3e6);
  });
  it('with no receiver at all: the point, as one made there would be', () => {
    st().set({ selectedRx: null });
    expect(at(7_100_020, null)).toMatchObject({ mode: 'LSB', low: -2800, high: -100, hz: 7.1e6 });
    expect(at(0, null).hz).toBeGreaterThan(0);
  });
  it('on a spot’s label: its call, mode and exact frequency; beside one, the receiver', () => {
    const a = rx(14.1e6);
    expect(at(14.02e6, a, spot('OH2BH', 14_025_300))).toMatchObject({ name: 'OH2BH', hz: 14_025_300, mode: 'CWU', notes: 'CW · up 2' });
    useStore.setState({ spots: [spot('OH2BH', 14_025_300)], spotCfg: { ...st().spotCfg, labels: true } });
    expect(at(14_025_300, a)).toMatchObject({ name: '14.100.00 USB', hz: 14.1e6 });
  });
  it('from the receiver, saved in one go; the notice takes it back', async () => {
    rx(14_074_123);
    expect(await bm.addHere()).toBe(true);
    await flush();
    expect(rows).toMatchObject([{ name: '14.074.123 USB', hz: 14_074_123, mode: 'USB', low: 100, high: 2800 }]);
    expect(bm.useBm.getState().list).toHaveLength(1);
    expect(last()).toBe('Bookmarked 14.074.123 USB');
    await press('Undo');
    expect(rows).toEqual([]);
  });
  it('pressed again at the same place says it’s there already, and adds another only if asked', async () => {
    rx(14_076_000);
    await bm.addHere();
    await bm.refresh();
    expect(await bm.addHere()).toBe(false);
    expect(last()).toBe('Already bookmarked: 14.076.00 USB');
    expect(rows).toHaveLength(1);
    await press('Add another');
    expect(rows).toHaveLength(2);
  });
  it('without one, or when it can’t be saved, says so', async () => {
    expect(await bm.addHere()).toBe(false);
    expect(last()).toContain('No receiver');
    rx(7e6);
    down = true;
    expect(await bm.addHere()).toBe(false);
    expect(last()).toBe('Not saved: the server didn’t answer');
    down = false;
    useStore.setState({ access: 'listen' });
    expect(await bm.addHere()).toBe(false);
    expect(last()).toContain('Sign in');
    expect(rows).toEqual([]);
  });
});

describe('a recall', () => {
  it('sends the frequency, mode and filter, and nothing the bookmark doesn’t hold', () => {
    rx(14.1e6);
    expect(bm.recall(mk({ hz: 7.1e6, mode: 'LSB', low: -2800, high: -100 }))).toBe(true);
    expect(sent).toHaveLength(1);
    expect(updates()).toEqual([{ freqMhz: 7_100_000_000n, mode: Mode.LSB, lowHz: -2800, highHz: -100 }]);
    sent = [];
    bm.recall(mk({ hz: 7.2e6 }));
    expect(updates()).toEqual([{ freqMhz: 7_200_000_000n }]);
  });
  it('sends all it does hold, in one change', () => {
    const a = rx(14.1e6, { notches: { on: false, list: [{ freqMhz: 5n, widthHz: 50, on: true }], anf: false } });
    const set: B.Settings = { pitch: 700, agc: { speed: 4 }, squelch: { on: true, snrDb: 9 }, nr: { enabled: true, strength: 0.5 }, nb: { kind: 1, level: 40 }, anf: true, rit: { on: true, hz: 50 }, step: 100, decoder: 'cw' };
    bm.recall(mk({ hz: 7.03e6, mode: 'CWU', low: -250, high: 250, set }));
    const { step: _s, decoder: _d, anf: _a, pitch, ...rest } = set;
    expect(updates()).toHaveLength(1);
    expect(updates()[0]).toMatchObject({ freqMhz: 7_030_000_000n, mode: Mode.CWU, cwPitchHz: pitch, ...rest, notches: { on: false, anf: true, list: [{ widthHz: 50 }] } });
    expect(st().steps.CWU).toBe(100);
    expect(attach).toHaveBeenCalledWith(a, 'cw', 7.03e6);
  });
  it('has the mode’s usual filter without one, LSB’s the other way up', () => {
    rx(14.1e6);
    bm.recall(mk({ hz: 7.1e6, mode: 'LSB' }));
    const p = updates()[0]!;
    expect(p.lowHz! < p.highHz! && p.highHz! < 0).toBe(true);
  });
  it('never keys: nothing but receivers is ever sent', () => {
    rx(14.1e6);
    for (const decoder of [undefined, 'ft8']) bm.recall(mk({ hz: 7.1e6, mode: 'USB', set: { split: 5000, ...(decoder ? { decoder } : {}) } }));
    expect(new Set(sent.map((m) => m.case))).toEqual(new Set(['receiverUpdate', 'receiverCreate']));
  });
  it('while keyed: refused on the transmitter’s receiver, or where it would move the transmitter; another tunes', () => {
    const a = rx(14.1e6);
    const b = rx(7.1e6);
    useStore.setState({ tx: { keyed: true } as never });
    const go = (r: number, p: Partial<B.Bookmark> = {}) => {
      useNotify.setState({ toasts: [] });
      return [bm.recall(mk(p), r), last()];
    };
    expect(go(a)).toEqual([false, 'Not while transmitting']);
    // (the transmitter follows the selected one: selecting B would move it)
    expect(go(b)).toEqual([false, 'Not while transmitting']);
    // (locked to B: A may be tuned, unless it's to set split, or takes B along)
    useStore.setState({ txRx: b });
    expect(go(b)).toEqual([false, 'Not while transmitting']);
    expect(go(a, { set: { split: 0 } })).toEqual([false, 'Not while transmitting']);
    useStore.setState({ track: { a, b, offset: 0 } });
    expect(go(a)).toEqual([false, 'Not while transmitting']);
    expect(sent).toEqual([]);
    expect([st().selectedRx, st().txRx]).toEqual([a, b]);
    useStore.setState({ track: null });
    expect(go(a)[0]).toBe(true);
    expect(sent).toHaveLength(1);
  });
  it('out of the radio’s range: refused and said, nothing moved to the edge', () => {
    rx(14.1e6);
    expect(bm.recall(mk({ hz: 50.1e6, set: { decoder: 'ft8', step: 10 } }))).toBe(false);
    expect(last()).toBe('50.100.00 is out of the radio’s range (to 38.4 MHz), and no transverter covers it');
    expect([sent, attach.mock.calls]).toEqual([[], []]);
  });
  it('on a transverter’s band puts it in use; refused elsewhere, leaves the one in use alone', () => {
    rx(14.1e6);
    expect(bm.recall(mk({ hz: 144.3e6 }))).toBe(true);
    expect([st().xvtr, updates()[0]!.freqMhz]).toEqual(['2m', 28_300_000_000n]);
    bm.recall(mk({ hz: 432e6 }));
    expect(st().xvtr).toBe('2m');
    bm.recall(mk({ hz: 7.1e6 }));
    expect(st().xvtr).toBe('');
  });
  it('on a receiver elsewhere: within its range, without the radio’s transverter, in the modes it has', () => {
    const u = rx(7e6, {}, { ubersdr: { description: { minHz: 10e3, maxHz: 30e6 } } });
    expect(bm.recall(mk({ hz: 144.3e6 }), u)).toBe(false);
    expect(last()).toBe('144.300.00 is out of that receiver’s range (0.01–30 MHz)');
    expect([sent.length, st().xvtr]).toEqual([0, '']);
    const k = rx(7e6, {}, { kiwi: { demod: KiwiDemod.BOX } });
    expect(bm.recall(mk({ name: 'R', hz: 14.236e6, mode: 'RADE', low: 600, high: 2400, set: { nb: { kind: 2, level: 5 }, anf: true } }), k)).toBe(true);
    expect(updates()).toEqual([{ freqMhz: 14_236_000_000n }]);
    expect(last()).toContain('no RADE there');
  });
  it('a filter wider than a receiver has is the widest it has, about the same middle', () => {
    expect(bm.modeFor(B.blank({ mode: 'IQ', low: -20_000, high: 20_000 }), { ...C.HERE, maxWidthHz: 24_000 })).toMatchObject({ params: { lowHz: -12_000, highHz: 12_000 }, left: expect.stringContaining('24 kHz') as string });
  });
  it('a locked receiver stays, and says so', () => {
    const a = rx(14.1e6);
    useStore.setState({ locked: { [a]: true } });
    expect(bm.recall(mk({}))).toBe(false);
    expect(last()).toContain('locked');
    expect(sent).toEqual([]);
  });
  it('with split: the other VFO, or a new one, carries the transmitter; 0 takes it off', () => {
    const a = rx(14.1e6);
    bm.recall(mk({ hz: 14.195e6, mode: 'USB', low: 100, high: 2800, set: { split: 5000 } }));
    const made = sent.find((m) => m.case === 'receiverCreate')!;
    expect(made.value).toMatchObject({ clientRef: 3n, params: { freqMhz: 14_200_000_000n, mode: Mode.USB } });
    const b = rx(3.7e6);
    sent = [];
    bm.recall(mk({ hz: 7.05e6, mode: 'LSB', low: -2800, high: -100, set: { split: -2000 } }));
    expect(sent.map((m) => [m.value.receiverId, m.value.params!.freqMhz, m.value.params!.mode])).toEqual([[a, 7_050_000_000n, Mode.LSB], [b, 7_048_000_000n, Mode.LSB]]);
    expect(st().txRx).toBe(b);
    bm.recall(mk({ hz: 7.05e6, set: { split: 0 } }));
    expect(st().txRx).toBeNull();
  });
  it('with no receiver: one is made there as it says; with no radio either, says what’s missing', () => {
    const make = vi.fn();
    bm.make.fn = make;
    expect(bm.recall(mk({ hz: 144.3e6, mode: 'USB', low: 100, high: 2800 }), null)).toBe(true);
    expect(make).toHaveBeenCalledWith(28.3e6, { mode: Mode.USB, lowHz: 100, highHz: 2800 });
    expect(bm.recall(mk({ hz: 1296e6 }), null)).toBe(false);
    useStore.setState({ bound: null });
    expect(bm.recall(mk({}), null)).toBe(false);
    expect(last()).toContain('choose a radio');
    expect(make).toHaveBeenCalledTimes(1);
  });
  it('what’s taken from a receiver’s settings puts them back', () => {
    const p = { agc: { speed: 4, gainDb: 30, hangMs: 500 }, squelch: { on: true, snrDb: 8, hangMs: 700 }, nr: { enabled: true, strength: 0.75, model: 1 }, nb: { kind: 1, level: 30, fill: 0 }, rit: { on: true, hz: -40 }, cwPitchHz: 650, mode: Mode.CWU };
    const a = rx(7.03e6, p);
    const set = bm.settingsOf(a);
    expect(Object.keys(set).sort()).toEqual(['agc', 'anf', 'nb', 'nr', 'pitch', 'rit', 'split', 'squelch', 'step']);
    expect(JSON.parse(JSON.stringify(set))).toEqual(set);
    bm.recall(mk({ hz: 7e6, set }));
    expect(updates()[0]).toMatchObject({ agc: p.agc, squelch: p.squelch, nr: p.nr, nb: p.nb, rit: p.rit, cwPitchHz: 650 });
  });
});

describe('next and previous', () => {
  it('go along them from the dial, past any out of range, and say which', () => {
    rx(7.1e6);
    const l = [mk({ id: 1, name: 'A', hz: 7e6 }), mk({ id: 2, name: 'B', hz: 7.2e6 }), mk({ id: 3, name: 'C', hz: 7.2e6 }), mk({ id: 4, name: 'sat', hz: 435e6 })];
    bm.useBm.setState({ list: l });
    const seen: string[] = [];
    for (const d of [1, 1, 1, -1, -1]) {
      bm.step(d);
      seen.push(last());
    }
    expect(seen).toEqual(['B', 'C', 'A', 'C', 'B']);
    // (one notice, not a pile)
    expect(toasts()).toHaveLength(1);
    bm.useBm.setState({ list: [] });
    expect(bm.step(1)).toBe(false);
    expect(last()).toContain('No bookmarks yet');
  });
  it('leave out the groups left off the spectrum', () => {
    rx(7.1e6);
    bm.useBm.setState({ list: [mk({ id: 1, name: 'A', hz: 7.2e6, group: 'X' }), mk({ id: 2, name: 'B', hz: 7.3e6 })], hidden: ['X'] });
    bm.step(1);
    expect(last()).toBe('B');
  });
});

describe('two pages at one list', () => {
  const editor = () => structuredClone(B.draftOf(rows[0]!));
  beforeEach(async () => {
    rows = [mk({ id: 50, name: 'Net', hz: 7.1e6, set: { step: 100 } })];
    nextId = 51;
    await bm.refresh();
  });
  it('each change keeps the other’s', async () => {
    const [one, two] = [editor(), editor()];
    expect(await bm.change([50], B.patchOf(one, { ...one, name: 'Net 1', set: { step: 100, anf: true } }))).toBe('ok');
    expect(await bm.change([50], B.patchOf(two, { ...two, notes: 'Sundays', set: { step: 500 } }))).toBe('ok');
    expect(rows[0]).toMatchObject({ name: 'Net 1', notes: 'Sundays', set: { step: 500, anf: true } });
  });
  it('a change to one deleted meanwhile doesn’t bring it back, and is said', async () => {
    const mine = editor();
    rows = [];
    expect(await bm.change([50], B.patchOf(mine, { ...mine, name: 'Back' }))).toBe('gone');
    await flush();
    expect(rows).toEqual([]);
    expect(bm.useBm.getState().list).toEqual([]);
    expect(await bm.changeSay([50], { shown: false })).toBe(false);
    expect(last()).toContain('deleted on another page');
  });
  it('the other page’s change is read when the server says so, once', async () => {
    rows[0]!.name = 'Renamed';
    version++;
    server.mockClear();
    bm.seen(version);
    bm.seen(version);
    await flush();
    expect(bm.useBm.getState().list[0]!.name).toBe('Renamed');
    const asked = server.mock.calls.length;
    bm.seen(version);
    expect(server.mock.calls.length).toBe(asked);
  });
  it('a delete is put back whole by its notice, and a second delete of it does nothing', async () => {
    const was = structuredClone(rows[0]!);
    await bm.remove([50]);
    expect(rows).toEqual([]);
    await bm.remove([50]);
    expect(last()).toBe('Already deleted');
    await press('Undo');
    expect(rows).toHaveLength(1);
    expect(B.draftOf(rows[0]!)).toEqual(B.draftOf(was));
    expect(rows[0]!.id).not.toBe(50);
  });
  it('an added one deleted takes its own notice with it: one Undo left, of the delete', async () => {
    rx(7.2e6);
    await bm.addHere();
    await bm.remove([rows.at(-1)!.id]);
    expect(toasts().map((t) => t.title)).toEqual(['Deleted 7.200.00 USB']);
  });
  it('a list that can’t be read says why, and keeps the last one', async () => {
    down = true;
    await bm.refresh();
    expect(bm.useBm.getState()).toMatchObject({ denied: 'the server didn’t answer', list: [{ name: 'Net' }] });
  });
});

describe('the markers', () => {
  it('those shown, in groups not left out, on the pane’s frequencies', () => {
    bm.useBm.setState({
      list: [mk({ id: 1, hz: 14.1e6, mode: 'USB' }), mk({ id: 2, hz: 7.1e6, mode: 'LSB', low: -2800, high: -100 }), mk({ id: 3, hz: 7.2e6, shown: false }), mk({ id: 4, hz: 3.7e6, group: 'X' }), mk({ id: 5, hz: 144.3e6 })],
      hidden: ['X'],
    });
    const at = () => bm.marks().map((m) => [m.id, m.hz]);
    expect(at()).toEqual([[2, 7.1e6], [1, 14.1e6]]);
    expect(bm.marks()[0]!.band).toEqual([7_097_200, 7_099_900]);
    // (the transverter in use: its band on its IF)
    useStore.setState({ xvtr: '2m' });
    expect(at()).toEqual([[2, 7.1e6], [1, 14.1e6], [5, 28.3e6]]);
    bm.setShow(false);
    expect(at()).toEqual([]);
    bm.setShow(true);
  });
  it('the panes hear of a change once, whatever changed', () => {
    const f = vi.fn();
    const off = bm.watchMarks(f);
    bm.useBm.setState({ list: [mk({ id: 1 })] });
    expect(f.mock.calls.map(([m]) => (m as unknown[]).length)).toEqual([0, 1]);
    useStore.setState({ spots: [] });
    expect(f).toHaveBeenCalledTimes(2);
    off();
    bm.useBm.setState({ list: [] });
    expect(f).toHaveBeenCalledTimes(2);
  });
  it('a click on one gone since does nothing', () => {
    const a = rx(7e6);
    expect(bm.recallId(12345, a)).toBe(false);
    expect([sent, tune.dialOf(a)]).toEqual([[], 7e6]);
  });
  it('a group renamed stays left out, or not, as it was', async () => {
    rows = [mk({ id: 1, group: 'X' })];
    bm.hideGroup('X', true);
    await bm.regroup('X', 'Y');
    expect(bm.useBm.getState().hidden).toEqual(['Y']);
    await bm.regroup('Y', '');
    expect(bm.useBm.getState().hidden).toEqual([]);
  });
});
