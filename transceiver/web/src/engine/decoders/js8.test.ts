import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { create } from '@bufbuild/protobuf';
import { DataTxCheckedSchema, DataTxStateSchema, DataTxState_State as St, type DataTxState } from '../../wire/gen/control_pb';
import type { News } from '../js8';

const h = vi.hoisted(() => ({
  open: null as null | { set: number; fn: (m: { dial: number; news: unknown }) => void },
  audio: [] as { utc: number; dial: number; n: number }[],
  listen: [] as number[],
  state: { state: 'ready', making: false } as { state: string; making: boolean; error?: string },
  watch: [] as (() => void)[],
  spots: [] as { periodMs: number; dialHz: number; mode: string; ft: { message: string }[] }[],
  asks: [] as { a: { text: string; audioHz: number }; on: (s: unknown) => void }[],
  cancelled: 0,
  logged: [] as Record<string, string>[],
}));
vi.mock('./js8pool', () => ({
  open: (_k: string, set: number, _me: unknown, fn: (m: { dial: number; news: unknown }) => void) => void (h.open = { set, fn }),
  listen: (_k: string, set: number) => void h.listen.push(set),
  station: () => {},
  audio: (_k: string, utc: number, dial: number, x: Float32Array) => void h.audio.push({ utc, dial, n: x.length }),
  close: () => void (h.open = null),
  onPoolState: (f: () => void) => (h.watch.push(f), () => {}),
  poolState: () => h.state,
  behind: () => false,
}));
vi.mock('../reporting', () => ({ cycle: (c: never) => void h.spots.push(c) }));
vi.mock('../datatx', () => ({
  ready: () => true,
  start: (a: never, on: never) => h.asks.push({ a, on }),
  cancel: () => void h.cancelled++,
  check: () => Promise.resolve(create(DataTxCheckedSchema, { ok: true, kind: '1 frame', sent: '[{"frame":"ABCDEFGHIJKL","kind":3,"text":"X"}]' })),
}));
vi.mock('../logbook', () => ({ logQso: (f: Record<string, string>) => (h.logged.push(f), Promise.resolve(true)) }));

import { Js8Instance, logFields } from './js8';
import { js8Spec } from './spec';

const T0 = 1_791_417_600_000;
let dial = 7_078_000;
let away = 0;
let i: Js8Instance;
const none = (): News => ({ frames: [], messages: [], rows: [], gone: [], calls: [], spots: [], runs: [] });
const msg = (p: object) => ({ utc: T0, heard: T0, submode: 0, snr: -7, freq: 900, from: 'K1ABC', to: 'W9XYZ', cmd: 'SNR?', num: '', grid: '', text: '', relay: '', toMe: true, sum: true, ...p });
const call = (p: object = {}) => ({ call: 'K1ABC', utc: T0, submode: 0, snr: -7, freq: 900, grid: 'FN42', cq: 0, ...p });
const hears = (n: Partial<News>, on = dial) => h.open!.fn({ dial: on, news: { ...none(), ...n } });

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(T0 + 1000);
  Object.assign(h, { audio: [], listen: [], spots: [], asks: [], cancelled: 0, logged: [], state: { state: 'ready', making: false } });
  dial = 7_078_000;
  away = 0;
  i = new Js8Instance(1, js8Spec(), () => dial, {
    source: () => 'JS8 on B',
    levelDb: () => 0,
    me: () => ({ call: 'W9XYZ', grid: 'EN61' }),
    info: () => '',
    status: () => '',
    problem: () => '',
    awayMs: () => away,
    awayMaxMs: () => 360_000,
  });
});
afterEach(() => {
  i.stop();
  vi.useRealTimers();
});

describe('a receiver’s JS8 decoder', () => {
  it('its audio goes in at 12 kHz, stamped by when it was at the antenna', () => {
    expect(h.open!.set).toBe(15);
    i.feed(new Float32Array(4800), 1, T0 + 500, false);
    i.feed(new Float32Array(9600), 2, T0 + 600, false);
    expect(h.audio.map((x) => [x.n, x.dial])).toEqual([[1200, dial], [1200, dial]]);
    // (the filter's delay off the stamp: some ms)
    expect(T0 + 500 - h.audio[0]!.utc).toBeGreaterThan(0);
    expect(T0 + 500 - h.audio[0]!.utc).toBeLessThan(10);
    expect(h.audio[1]!.utc - h.audio[0]!.utc).toBe(100);
  });
  it('another dial: nobody’s there; what was heard before it is left out', () => {
    hears({ calls: [call()] });
    expect(i.get().stations.map((s) => s.call)).toEqual(['K1ABC']);
    dial = 14_078_000;
    i.feed(new Float32Array(480), 1, T0, false);
    expect(i.get().stations).toEqual([]);
    hears({ calls: [call()] }, 7_078_000);
    expect(i.get().stations).toEqual([]);
    hears({ calls: [call()] }, 14_078_000);
    expect(i.get().stations).toHaveLength(1);
    // (a nudge isn't another band)
    dial += 10;
    i.feed(new Float32Array(480), 1, T0, false);
    expect(i.get().stations).toHaveLength(1);
  });
  it('our own signal, heard on another receiver, is no station heard and no spot', () => {
    const l = [call({ call: 'W9XYZ' }), call()];
    hears({ calls: l, spots: l });
    expect(i.get().stations.map((s) => s.call)).toEqual(['K1ABC']);
    expect(h.spots.flatMap((s) => s.ft.map((f) => f.message))).toEqual(['K1ABC: FN42']);
  });
  it('spots go to the server by period, each lot once, with the grid', () => {
    const spot = (c: string, utc: number, grid = '') => ({ call: c, utc, submode: 0, snr: -7, freq: 900, grid });
    hears({ spots: [spot('K1ABC', T0, 'FN42'), spot('G4ABC', T0 + 15_000)] });
    hears({ spots: [spot('DL1ABC', T0)] });
    expect(h.spots.map((s) => [s.periodMs - T0, s.dialHz, s.mode, s.ft.map((f) => f.message)])).toEqual([
      [0, dial, 'JS8', ['K1ABC: FN42']],
      [15_000, dial, 'JS8', ['G4ABC:']],
      [1, dial, 'JS8', ['DL1ABC:']],
    ]);
  });
  it('…not with its switch off', () => {
    const j = new Js8Instance(2, js8Spec(), () => dial, { source: () => '', levelDb: () => 0, me: () => ({ call: '', grid: '' }), info: () => '', status: () => '', problem: () => '', awayMs: () => 0, awayMaxMs: () => 1 }, () => false);
    hears({ spots: [{ call: 'K1ABC', utc: T0, submode: 0, snr: 0, freq: 900, grid: '' }] });
    expect(h.spots).toEqual([]);
    j.stop();
  });
  it('a message is told once; one that can’t end is told as far as it came', () => {
    const got: string[] = [];
    i.onMessage((m) => got.push(`${m.from} ${m.cmd}${m.text}`));
    hears({ messages: [msg({})] });
    hears({ messages: [msg({})] });
    hears({ frames: [{ utc: T0, submode: 0, snr: -7, dt: 0, freq: 1500, kind: 1, quality: 1, unsure: false, frame: '', from: 'G4ABC', to: 'W9XYZ', text: 'G4ABC: W9XYZ HELLO THE' }] });
    vi.advanceTimersByTime(120_000);
    expect(got).toEqual(['K1ABC SNR?', 'G4ABC HELLO THE …']);
    expect(i.get().msgs.map((m) => m.cut)).toEqual([false, true]);
  });
  it('sends a line, seen in the list as it goes; Halt stops it', async () => {
    expect(await i.send('HELLO', 'K1ABC')).toBe('');
    expect(i.get().msgs[0]).toMatchObject({ from: 'W9XYZ', to: 'K1ABC', text: 'HELLO', tx: { state: 'waiting', frames: 1, auto: false } });
    vi.advanceTimersByTime(12_600);
    expect(h.asks[0]!.a).toMatchObject({ text: 'ABCDEFGHIJKL', audioHz: 1500 });
    h.asks[0]!.on(create(DataTxStateSchema, { state: St.ON_AIR }) as DataTxState);
    expect(i.get().msgs[0]!.tx).toMatchObject({ state: 'sending', sent: 1 });
    i.halt();
    expect(h.cancelled).toBe(1);
    expect(i.get().lines).toEqual([]);
    expect(i.get().msgs[0]!.tx).toMatchObject({ state: 'stopped', why: 'Stopped' });
  });
  it('answers nothing by itself until told to, and Halt ends that too', async () => {
    hears({ messages: [msg({})] });
    vi.advanceTimersByTime(30_000);
    expect(i.get().lines).toEqual([]);
    i.auto.set(true);
    hears({ calls: [call()], messages: [msg({ utc: T0 + 30_000 })] });
    await vi.advanceTimersByTimeAsync(200);
    expect(i.get().lines).toHaveLength(1);
    expect(i.get().lines[0]).toMatchObject({ to: 'K1ABC', said: 'SNR -07', auto: true });
    i.halt();
    expect(i.get().auto).toMatchObject({ on: false, note: 'Automatic answers went off: you stopped the transmitter' });
    expect(i.get().lines).toEqual([]);
  });
  it('…nor over a station sending on our frequency, nor with nobody here', async () => {
    i.auto.set(true);
    hears({ rows: [{ freq: 1520, utc: T0, snr: '-07 dB', speed: 'N', cq: false, toMe: false, end: false, text: 'G4ABC: HEL' }], messages: [msg({})] });
    expect(i.onMine()?.freq).toBe(1520);
    await vi.advanceTimersByTimeAsync(5000);
    expect(i.get().lines).toEqual([]);
    away = 400_000;
    hears({ gone: [1520], messages: [msg({ from: 'DL1ABC' })] });
    await vi.advanceTimersByTimeAsync(5000);
    expect(i.get().lines).toEqual([]);
    expect(i.get().auto.paused).toMatch(/Nobody here/);
  });
  it('what’s being sent on our frequency is over when its end comes, or some periods pass', () => {
    const r = { freq: 1500, utc: T0, snr: '-07 dB', cq: false, toMe: false, end: false, text: 'X' };
    hears({ rows: [{ ...r, speed: 'N' }] });
    expect(i.onMine()).not.toBeNull();
    hears({ rows: [{ ...r, speed: 'N', end: true }] });
    expect(i.onMine()).toBeNull();
    for (const [speed, s] of [['T', 15], ['U', 10], ['F', 25], ['S', 75]] as const) {
      vi.setSystemTime(T0 + 1000);
      hears({ rows: [{ ...r, speed }] });
      expect(i.onMine(), speed).not.toBeNull();
      vi.setSystemTime(T0 + s * 1000);
      expect(i.onMine(), speed).toBeNull();
    }
  });
  it('the contact to log: when it was, both reports', async () => {
    hears({ calls: [call()], messages: [msg({ cmd: 'SNR', num: '-11' })] });
    await i.send('SNR -07', 'K1ABC');
    vi.advanceTimersByTime(13_000);
    h.asks[0]!.on(create(DataTxStateSchema, { state: St.ON_AIR }) as DataTxState);
    const q = i.qso('K1ABC');
    expect(q).toMatchObject({ call: 'K1ABC', grid: 'FN42', sent: '-07', rcvd: '-11', timeOn: T0, freqHz: dial + 1500, myCall: 'W9XYZ', myGrid: 'EN61' });
    await i.log(q);
    expect(h.logged[0]).toMatchObject({ CALL: 'K1ABC', MODE: 'MFSK', SUBMODE: 'JS8', RST_SENT: '-07', RST_RCVD: '-11', BAND: '40m' });
  });
  it('new speeds to listen to go to the receiver; the decoder’s failure is said', () => {
    i.setSpec({ ...js8Spec(), opts: { speed: 'ultra', listen: ['normal', 'ultra'], txHz: 900 } });
    expect(h.listen).toEqual([17]);
    h.state = { state: 'error', making: false, error: 'no memory' };
    for (const f of h.watch) f();
    expect(i.get()).toMatchObject({ status: 'error', error: 'no memory' });
  });
});

it('logs a JS8 contact as ADIF has it', () => {
  const at = Date.UTC(2026, 11, 24, 23, 59, 30);
  expect(logFields({ call: 'K1ABC', grid: 'FN42', freqHz: 7_079_500, timeOn: at, timeOff: at + 60_000, sent: '-07', rcvd: '', myCall: 'W9XYZ', myGrid: 'EN61', comment: '' })).toEqual({
    CALL: 'K1ABC', GRIDSQUARE: 'FN42', MODE: 'MFSK', SUBMODE: 'JS8', RST_SENT: '-07', QSO_DATE: '20261224', TIME_ON: '235930', QSO_DATE_OFF: '20261225', TIME_OFF: '000030',
    FREQ: '7.079500', BAND: '40m', STATION_CALLSIGN: 'W9XYZ', MY_GRIDSQUARE: 'EN61',
  });
});
