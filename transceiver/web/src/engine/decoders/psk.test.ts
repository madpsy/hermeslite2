import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { FromPsk, Heard } from './pskpool';

// (the pool: what it's told, and what it says)
const p = vi.hoisted(() => ({ on: null as null | ((m: unknown) => void), told: [] as unknown[][], state: { state: 'ready' } as { state: string; error?: string }, changed: null as null | (() => void), found: null as unknown }));
vi.mock('./pskpool', () => ({
  open: (key: string, rate: number, opts: unknown, on: (m: unknown) => void) => void ((p.on = on), p.told.push(['open', rate, opts])),
  close: () => p.told.push(['close']),
  set: (_: string, opts: unknown, gen: number, seconds: number) => p.told.push(['set', opts, gen, seconds]),
  pick: (_: string, id: number, opts: unknown, gen: number) => p.told.push(['pick', id, opts, gen]),
  audio: (_: string, dial: number, x: Float32Array) => p.told.push(['audio', dial, x.length]),
  find: async () => p.found,
  poolState: () => p.state,
  onPoolState: (f: () => void) => ((p.changed = f), () => (p.changed = null)),
}));

import * as datatx from '../datatx';
import type { DataTxState } from '../../wire/gen/control_pb';
import { PskInstance } from './psk';
import { pskSpec, type PskSpec } from './spec';

const sig = (id: number, hz: number, ch: Partial<Heard> = {}): Heard => ({ id, hz, snrDb: 3, state: 2, mode: 'psk31', reverse: false, imd: null, ...ch });
const spec = (o: Partial<PskSpec['opts']> = {}): PskSpec => ({ ...pskSpec(), opts: { ...pskSpec().opts, ...o } });

let dial = 14.07e6;
let now = 1_000_000;
const say = (m: Record<string, unknown>) => p.on!({ key: 'k', ...m } as unknown as FromPsk);
const make = (o: Partial<PskSpec['opts']> = {}) => new PskInstance(1, spec(o), () => dial, { source: () => 'PSK31 on A', levelDb: () => -3 }, () => now);
const band = (heard: Heard[], said: { id: number; text: string; fresh?: boolean }[] = [], d = 0) => say({ type: 'band', dial: d, heard, said: said.map((s) => ({ fresh: false, sure: '9'.repeat(s.text.length), ...s })) });
const status = (ch: Record<string, unknown> = {}) => say({ type: 'status', gen: 0, state: 2, hz: 1003.2, snrDb: 4, reverse: false, quality: 0.9, imd: null, really: null, ...ch });

/** The server: what's asked of it, and its word on the over. */
const asked: { case: string; value: Record<string, unknown> }[] = [];
const over = () => asked.filter((a) => a.case === 'dataTx').at(-1)!.value;
const server = (s: Partial<DataTxState>) => datatx.received({ id: over().id, sent: '', sentChars: 0, pending: 0, reason: '', ...s } as DataTxState);

beforeEach(() => {
  p.told = [];
  p.state = { state: 'ready' };
  p.found = null;
  dial = 14.07e6;
  asked.length = 0;
  datatx.attach((m) => asked.push(m as never));
  datatx.setEncoders([{ id: 'psk' }] as never);
});

describe('a PSK decoder', () => {
  it('reads: the text on a line, with where and how strong; backspaces taken back', () => {
    const i = make();
    expect(i.get().status).toBe('ready');
    status();
    say({ type: 'text', gen: 0, text: 'helxo', sure: '99999' });
    say({ type: 'text', gen: 0, text: '\b\blo', sure: '9998' });
    expect(i.get().lines).toMatchObject([{ text: 'hello', sure: '99998', hz: 1003.2, snr: 4, freqHz: 14.07e6 }]);
    // (another reading's: not this one's)
    say({ type: 'text', gen: 7, text: 'no', sure: '99' });
    status({ gen: 7, hz: 5 });
    expect(i.get().lines[0]!.text).toBe('hello');
    expect(i.get().rx.hz).toBe(1003.2);
    i.stop();
    say({ type: 'text', gen: 0, text: 'no', sure: '99' });
    expect(i.get().lines[0]!.text).toBe('hello');
  });

  it('the pool failing is said', () => {
    p.state = { state: 'error', error: 'HTTP 404' };
    expect(make().get()).toMatchObject({ status: 'error', error: 'HTTP 404' });
  });

  it('lists the passband, by frequency, each with its text', () => {
    const i = make();
    band([sig(2, 1800), sig(1, 700)], [{ id: 1, text: 'CQ CQ de M0ABC M0ABC k' }, { id: 2, text: 'abc' }]);
    expect(i.get().signals.map((s) => [s.id, s.text])).toEqual([[1, 'CQ CQ de M0ABC M0ABC k'], [2, 'abc']]);
    // more, after a silence: on a new line; started afresh: only that; gone: gone
    now += 6000;
    band([sig(1, 700), sig(2, 1800)], [{ id: 1, text: 'pse' }, { id: 2, text: 'new', fresh: true }]);
    expect(i.get().signals.map((s) => s.text)).toEqual(['CQ CQ de M0ABC M0ABC k\npse', 'new']);
    band([sig(2, 1800)]);
    expect(i.get().signals.map((s) => s.id)).toEqual([2]);
    // (and the QSO window has the CQ yet)
    expect(i.get().overs.map((d) => d.message)).toEqual(['CQ M0ABC']);
    // (never more kept than a list shows of it)
    band([sig(2, 1800)], [{ id: 2, text: 'x'.repeat(2000) }]);
    expect(i.get().signals[0]!.text).toHaveLength(600);
    expect(i.get().signals[0]!.sure).toHaveLength(600);
    // another dial's: not these
    band([], [], 5);
    expect(i.get().signals).toHaveLength(1);
  });

  it('a signal picked goes on where it had got to, its text a line', () => {
    const i = make();
    band([sig(4, 1512.34, { mode: 'qpsk31', reverse: true })], [{ id: 4, text: '\nCQ CQ de M0A' }]);
    expect(i.reads(i.get().signals[0]!)).toBe(false);
    p.told = [];
    const opts = i.pick(4)!;
    expect(opts).toMatchObject({ mode: 'qpsk31', hz: 1512.3 });
    expect(p.told).toEqual([['pick', 4, opts, 1]]);
    expect(i.get().lines.at(-1)).toMatchObject({ text: 'CQ CQ de M0A', hz: 1512.34 });
    expect(i.get().lines.at(-1)!.sure).toHaveLength(12);
    // the spec follows: no second retune
    i.setSpec({ ...pskSpec(), opts });
    expect(p.told.at(-1)).toEqual(['set', opts, 1, 0]);
    // (what was on its way when it was picked, then its own reading)
    band([sig(4, 1512.34, { mode: 'qpsk31', reverse: true })], [{ id: 4, text: 'B' }]);
    status({ gen: 1, hz: 1512.3, reverse: true });
    band([sig(4, 1512.34, { mode: 'qpsk31', reverse: true })], [{ id: 4, text: 'C ' }]);
    say({ type: 'text', gen: 1, text: 'C ', sure: '99' });
    expect(i.get().lines.at(-1)!.text).toBe('CQ CQ de M0ABC ');
    // it's answered the way round it was heard
    expect(i.txAs()).toEqual({ hz: 1512.3, reverse: true });
    // picked again: nothing changes; one that has gone: null
    p.told = [];
    expect(i.pick(4)).toBe(opts);
    expect(i.pick(99)).toBeNull();
    expect(p.told).toEqual([]);
  });

  it('what was clicked: a signal of the list’s, one found there, or nothing', async () => {
    const i = make();
    band([sig(1, 1000), sig(2, 1060)]);
    expect(await i.near(1040)).toEqual({ id: 2, hz: 1060, mode: 'psk31' });
    expect(await i.near(1500)).toBeNull();
    p.found = { hz: 1511, mode: 'psk63' };
    expect(await i.near(1500)).toEqual({ hz: 1511, mode: 'psk63' });
  });

  it('a new frequency or mode reads what was there; the AFC or squelch doesn’t', () => {
    const i = make();
    p.told = [];
    i.setSpec(spec({ afc: false }));
    i.setSpec(spec({ afc: false, hz: 1500 }));
    i.setSpec(spec({ afc: false, hz: 1500, mode: 'psk63' }));
    expect(p.told.map((t) => [t[2], t[3]])).toEqual([[0, 0], [1, 10], [2, 10]]);
    expect(i.get().rx).toMatchObject({ state: 0, hz: 1500 });
  });

  it('the dial moved: everything there forgotten', () => {
    const i = make();
    band([sig(1, 700)], [{ id: 1, text: 'abc' }]);
    say({ type: 'text', gen: 0, text: 'abc', sure: '999' });
    dial = 7.04e6;
    i.feed(new Float32Array(4800), 1, now, false);
    expect(i.get().signals).toEqual([]);
    expect(i.get().lines.map((l) => [l.text, l.freqHz])).toEqual([['abc', 14.07e6], ['', 7.04e6]]);
    expect(p.told.at(-1)).toEqual(['audio', 1, 1200]);
    // (what the old dial's had yet to say)
    band([sig(1, 700)], [{ id: 1, text: 'late' }]);
    expect(i.get().signals).toEqual([]);
  });
});

describe('PSK sent', () => {
  it('goes out where the station is, and stays there for the QSO', () => {
    const i = make();
    status({ hz: 1003.24 });
    expect(i.send('Hello Köln\n')).toBeNull();
    expect(over()).toMatchObject({ encoder: 'psk', audioHz: 1003.2, text: '\nHello Köln\n', levelDb: -3, source: 'PSK31 on A', options: { mode: 'psk31' } });
    server({ state: datatx.DataState.ON_AIR, sent: '\nHello Köln\n', sentChars: 6, pending: 6 });
    expect(i.get()).toMatchObject({ tx: 'on', lines: [{ text: 'Hello Köln\n', tx: { sent: 5 } }] });
    server({ state: datatx.DataState.DONE, sent: '\nHello Köln\n', sentChars: 12 });
    expect(i.get()).toMatchObject({ tx: 'idle' });
    // he drifts, or answers a little off: we don't walk after him
    status({ hz: 1011 });
    i.send('more');
    expect(over().audioHz).toBe(1003.2);
    server({ state: datatx.DataState.DONE, sent: '\nmore', sentChars: 5 });
    // another frequency: there
    i.setSpec(spec({ hz: 2000 }));
    i.send('more');
    expect(over().audioHz).toBe(2000);
  });

  it('QPSK the way round it’s read, or as set', () => {
    const i = make({ mode: 'qpsk31' });
    expect(i.txAs().reverse).toBe(false);
    status({ reverse: true });
    // (still, between his overs)
    status({ reverse: false, state: 0 });
    i.send('hi');
    expect(over().options).toEqual({ mode: 'qpsk31', reverse: '1' });
    expect(make({ mode: 'qpsk31', sense: 'reverse' }).txAs().reverse).toBe(true);
    expect(make({ mode: 'psk31', sense: 'reverse' }).txAs().reverse).toBe(false);
  });

  it('refused: said, and no line of it', () => {
    const i = make();
    i.send('hi');
    server({ state: datatx.DataState.REFUSED, reason: 'someone else is transmitting' });
    expect(i.get()).toMatchObject({ tx: 'idle', txError: 'someone else is transmitting' });
    expect(i.get().lines.filter((l) => l.tx)).toEqual([]);
    // the connection lost part way: what had gone out by then, stopped
    i.send('hello');
    server({ state: datatx.DataState.ON_AIR, sent: '\nhello', sentChars: 3, pending: 3 });
    datatx.attach(null);
    expect(i.get()).toMatchObject({ tx: 'idle' });
    expect(i.get().lines.at(-1)).toMatchObject({ text: 'hello', tx: { sent: 2, stopped: true } });
    expect(i.send('hi')).toMatch(/isn’t ready/);
  });

  it('our own over, heard here, is no station’s', () => {
    const i = make();
    i.send('CQ CQ de M9ZZZ M9ZZZ k');
    server({ state: datatx.DataState.ON_AIR, sent: '\nCQ', sentChars: 1, pending: 2 });
    band([sig(1, 1001), sig(2, 1500)], [{ id: 1, text: 'CQ CQ de M9ZZZ M9ZZZ k ' }, { id: 2, text: 'CQ de M0ABC M0ABC k ' }]);
    expect(i.get().overs.map((d) => d.message)).toEqual(['CQ M0ABC']);
    expect(i.get().signals.map((s) => s.text)).toEqual(['', 'CQ de M0ABC M0ABC k ']);
    server({ state: datatx.DataState.DONE, sent: '\nCQ', sentChars: 3 });
    now += 3000;
    band([sig(1, 1001)], [{ id: 1, text: 'M9ZZZ de K1ABC K1ABC k ' }]);
    expect(i.get().overs.at(-1)!.message).toBe('M9ZZZ K1ABC');
  });
});
