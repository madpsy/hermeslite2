// A program on the session's WSJT-X UDP messages, from the page's side: its QSOs told to the server, and what the
// program asks done by the QSO driver, never transmitting unless it's allowed to.

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const mem = new Map<string, string>();
(globalThis as { localStorage?: unknown }).localStorage ??= {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => void mem.set(k, v),
};
(globalThis as { window?: unknown }).window ??= globalThis;

const started: { id: number; a: { text: string; slotMs?: number }; on: (s: { id: number; state: number; sent?: string }) => void }[] = [];
const cancels: { id: number; now: boolean }[] = [];
const updates: { id: number; text?: string }[] = [];
vi.mock('./datatx', () => ({
  DataState: { QUEUED: 0, ARMED: 1, ON_AIR: 2, DONE: 3, CANCELLED: 4, REFUSED: 5, FAILED: 6 },
  ready: () => true,
  onChange: () => () => {},
  check: async (_e: string, text: string) => ({ id: 0, ok: true, sent: text, kind: 'standard', error: '' }),
  start: (a: (typeof started)[number]['a'], on: (typeof started)[number]['on']) => started.push({ id: started.length + 1, a, on }),
  update: (id: number, c: { text?: string }) => void updates.push({ id, ...c }),
  cancel: (id: number, now: boolean) => void cancels.push({ id, now }),
}));

interface Inst {
  mode: 'ft8' | 'ft4';
  st: { decoding: number | null; last: { periodMs: number } | null };
  cleared: number;
}
const insts = new Map<number, Inst>();
const face = (i: Inst) => ({ get mode() { return i.mode; }, get: () => i.st, clear: () => void i.cleared++, onDecodes: () => () => {}, limit: () => {} }); // prettier-ignore
vi.mock('./decoders/host', () => ({
  instance: (rx: number) => (insts.has(rx) ? face(insts.get(rx)!) : undefined),
  ftInstances: () => [...insts].map(([rx, i]) => [rx, face(i)]),
  onChange: () => () => {},
  setNoSpots: () => {},
}));

import * as D from './digilink';
import * as F from './ftqso';
import * as marks from './ftmarks';
import * as station from './station';

const T0 = Date.UTC(2026, 11, 10, 12, 0, 0);
const at = (ms: number) => vi.advanceTimersByTimeAsync(T0 + ms - Date.now());
const said: string[] = [];
const others: boolean[] = [];
let out: { case: string; value: Record<string, unknown> }[] = [];
let open = true;
let dial = 14_074_000;
let off = () => {};

const mk = (rx: number) => F.of(rx, insts.get(rx)!.mode, { dialHz: () => dial, source: () => 'FT8 on A' });
const reply = (message: string, may: boolean, o: { modifiers?: number; dialHz?: number; rx?: number; mode?: string; periodMs?: number } = {}) =>
  D.request({
    mayTransmit: may,
    what: {
      case: 'reply',
      value: {
        receiverId: o.rx ?? 1,
        mode: o.mode ?? 'FT8',
        dialHz: o.dialHz ?? 14_074_000,
        periodMs: BigInt(o.periodMs ?? T0),
        modifiers: o.modifiers ?? 0,
        heard: { snr: -7, freq: 1234, message, dt: 0.1, lowConfidence: false },
      },
    },
  } as never);
const ask = (what: { case: string; value: unknown }, mayTransmit = false) => D.request({ mayTransmit, what } as never);
const states = () => out.filter((m) => m.case === 'digiState').map((m) => m.value);

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(T0);
  mem.clear();
  station.saveStation({ call: 'W9XYZ', locator: 'EN37ab' });
  for (const a of [started, cancels, updates, said, others]) a.length = 0;
  out = [];
  open = true;
  dial = 14_074_000;
  insts.clear();
  insts.set(1, { mode: 'ft8', st: { decoding: null, last: { periodMs: T0 } }, cleared: 0 });
  off = D.attach({
    send: (m) => open && (out.push(m as never), true),
    driver: (rx) => (insts.has(rx) ? mk(rx) : null),
    dialHz: () => dial,
    me: () => station.loadStation(),
    say: (t) => void said.push(t),
    haltOthers: (now) => void others.push(now),
  });
});
afterEach(() => {
  off();
  for (const [rx] of F.all()) F.drop(rx);
  station.move('');
  marks.put([], true, 0);
  vi.useRealTimers();
});

describe('the QSO as the server is told it', () => {
  it('is told from the start, before any QSO, then once for each change', async () => {
    await at(1000);
    expect(states()).toEqual([
      expect.objectContaining({ receiverId: 1, mode: 'FT8', dialHz: 14_074_000, dxCall: '', txOn: false, myCall: 'W9XYZ', myGrid: 'EN37ab', activity: 0, gone: false }),
    ]);
    const q = mk(1);
    await at(15_100);
    await q.doubleClick({ id: 1, periodMs: T0, mode: 'ft8', snr: -7, dt: 0, freq: 1234, dialHz: dial, message: 'CQ K1ABC FN42', lowConfidence: false, ap: 0 }, []);
    await at(15_300);
    started[0]!.on({ id: 1, state: 2, sent: 'K1ABC W9XYZ EN37' });
    insts.get(1)!.st.decoding = T0;
    await at(15_500);
    expect(states().at(-1)).toMatchObject({ dxCall: 'K1ABC', dxGrid: 'FN42', report: '-7', txOn: true, transmitting: true, decoding: true, rxHz: 1234, txHz: 1234, txMessage: 'K1ABC W9XYZ EN37' });
    const n = out.length;
    await at(16_500);
    expect(out).toHaveLength(n);
    q.act((s) => s.setSpecOp('HOUND'));
    await at(16_700);
    expect(states().at(-1)).toMatchObject({ activity: 7, txOn: false });
  });

  it('is told all again on a new connection, and that a decoder went', async () => {
    open = false;
    await at(500);
    expect(out).toEqual([]);
    open = true;
    await at(700);
    expect(out).toHaveLength(1);
    D.connected();
    await at(900);
    expect(out).toHaveLength(2);
    insts.clear();
    await at(1100);
    expect(states().at(-1)).toMatchObject({ receiverId: 1, gone: true });
    await at(2000);
    expect(out).toHaveLength(3);
  });

  it('tells the decoder turned to last after the others, and the operator’s touch', async () => {
    insts.set(2, { mode: 'ft4', st: { decoding: null, last: null }, cleared: 0 });
    mk(1).prio = 5;
    mk(2).prio = 4;
    D.operated();
    await at(200);
    expect(states().map((s) => [s.receiverId, s.touchedMs])).toEqual([[2, T0], [1, T0]]); // prettier-ignore
  });

  it('says when the watchdog stopped it, until the operator is back', async () => {
    const q = mk(1);
    q.act((s) => (s.s.watchdogMin = 1));
    q.act((s) => (s.s.maxCalls = 0));
    q.enableTx(true);
    q.seq.idleMinutes = 5;
    await at(400);
    expect([q.seq.auto, q.dogged, states().at(-1)!.watchdog]).toEqual([false, true, true]);
    await at(1000);
    q.act(() => {});
    await at(1200);
    expect([q.dogged, states().at(-1)!.watchdog]).toEqual([false, false]);
  });
});

describe('a decode answered from the program', () => {
  it('allowed: as a double-click, Enable Tx on, my over in the other period', async () => {
    await at(14_500);
    reply('CQ K1ABC FN42', true);
    await at(16_000);
    const q = F.existing(1)!;
    expect([q.seq.auto, q.seq.dxCall, q.seq.rxFreq]).toEqual([true, 'K1ABC', 1234]);
    expect(started.map((s) => s.a)).toEqual([expect.objectContaining({ text: 'K1ABC W9XYZ EN37', slotMs: T0 + 15_000 })]);
  });

  it('not allowed: the QSO set up, Enable Tx left off, nothing sent; said what to press', async () => {
    await at(14_500);
    reply('CQ K1ABC FN42', false);
    await at(80_000);
    const q = F.existing(1)!;
    expect([q.seq.auto, q.seq.dxCall, q.seq.s.quickCall]).toEqual([false, 'K1ABC', true]);
    expect(started).toEqual([]);
    expect(q.note).toContain('press Enable Tx');
    // (the operator's own double-click still turns it on)
    q.enableTx(true);
    await at(104_500);
    expect(started[0]!.a.text).toBe('K1ABC W9XYZ EN37');
  });

  it('not allowed, with Enable Tx on: nothing changes, not even the station', async () => {
    const q = mk(1);
    await at(14_500);
    reply('CQ K1ABC FN42', true);
    await at(16_000);
    reply('CQ G4XYZ IO91', false);
    await at(16_500);
    expect([q.seq.auto, q.seq.dxCall]).toEqual([true, 'K1ABC']);
    expect(q.note).toContain('not while Enable Tx is on');
    expect(updates).toEqual([]);
  });

  it('allowed, but a message that is no CQ nor sign-off: set up only, unless Hold Tx Freq is on', async () => {
    reply('G4XYZ K1ABC -10', true);
    await at(100);
    const q = F.existing(1)!;
    expect([q.seq.auto, q.seq.dxCall]).toEqual([false, 'K1ABC']);
    q.act((s) => (s.s.holdTxFreq = true));
    reply('G4XYZ DL1ABC -10', true);
    await at(200);
    expect([q.seq.auto, q.seq.dxCall]).toEqual([true, 'DL1ABC']);
    q.act((s) => (s.s.holdTxFreq = false));
    q.enableTx(false);
    reply('G4XYZ F5ABC RR73', true);
    await at(300);
    expect([q.seq.auto, q.seq.dxCall]).toEqual([true, 'F5ABC']);
  });

  it('with "double-click sets Tx enable" off, never turns it on', async () => {
    mk(1).act((s) => (s.s.quickCall = false));
    reply('CQ K1ABC FN42', true);
    await at(100);
    expect(F.existing(1)!.seq.auto).toBe(false);
  });

  it('Shift moves the Tx frequency, Alt leaves Enable Tx off', async () => {
    mk(1).act((s) => (s.s.holdTxFreq = true));
    reply('CQ K1ABC FN42', true, { modifiers: 8 });
    await at(100);
    const q = F.existing(1)!;
    expect([q.seq.auto, q.seq.dxCall, q.seq.txFreq]).toEqual([false, 'K1ABC', 1500]);
    reply('CQ K1ABC FN42', true, { modifiers: 2 });
    await at(200);
    expect(q.seq.txFreq).toBe(1234);
  });

  it('their sign-off again while my 73 goes out: that QSO isn’t begun again', async () => {
    const q = mk(1);
    q.seq.dxCall = 'K1ABC';
    q.cur = { id: 9, slotMs: T0, text: 'K1ABC W9XYZ 73', audioHz: 1500, state: 'on', sent: 'K1ABC W9XYZ 73' };
    const was = q.seq.snap();
    reply('W9XYZ K1ABC RR73', true);
    await at(50);
    expect(q.seq.snap()).toEqual(was);
    q.cur = null;
  });

  it('a decode of another dial, a stopped decoder or another mode: refused, and said', async () => {
    dial = 7_074_000;
    reply('CQ K1ABC FN42', true);
    dial = 14_074_000;
    reply('CQ K1ABC FN42', true, { rx: 7 });
    reply('CQ K1ABC FN42', true, { mode: 'FT4' });
    await at(20_000);
    expect(said).toHaveLength(3);
    expect(started).toEqual([]);
    expect(F.existing(1)?.seq.dxCall ?? '').toBe('');
  });

  it('is not the operator being there: the operator timeout still stops it', async () => {
    const q = mk(1);
    q.act((s) => {
      s.s.operatorMin = 10;
      s.s.watchdogMin = 0;
      s.s.maxCalls = 0;
    });
    const touched = q.seq.touchedAt;
    await at(9 * 60_000);
    reply('CQ K1ABC FN42', true);
    await at(9 * 60_000 + 100);
    expect([q.seq.auto, q.seq.touchedAt]).toEqual([true, touched]);
    q.seq.qsoProgress = 0;
    q.seq.setTxMsg(6);
    await at(10 * 60_000 + 500);
    expect(q.seq.auto).toBe(false);
    expect(q.note).toContain('No operator action');
  });
});

describe('transmitting stopped by the program', () => {
  /** Calling K1ABC, on the air. */
  async function onAir() {
    await at(14_500);
    reply('CQ K1ABC FN42', true);
    await at(16_000);
    started[0]!.on({ id: 1, state: 2 });
    return F.existing(1)!;
  }

  it('at once, whether or not requests may transmit', async () => {
    const q = await onAir();
    ask({ case: 'halt', value: { autoOnly: false } }, false);
    expect([q.seq.auto, cancels]).toEqual([false, [{ id: 1, now: true }]]);
    expect(q.note).toContain('another program');
    expect(others).toEqual([true]);
    started[0]!.on({ id: 1, state: 4 });
    await at(80_000);
    expect(started).toHaveLength(1);
  });

  it('after the over on the air', async () => {
    const q = await onAir();
    ask({ case: 'halt', value: { autoOnly: true } });
    expect([q.seq.auto, cancels, others]).toEqual([false, [], [false]]);
    started[0]!.on({ id: 1, state: 3 });
    await at(80_000);
    expect(started).toHaveLength(1);
  });

  it('every decoder of the page; one doing nothing is left alone', async () => {
    insts.set(2, { mode: 'ft8', st: { decoding: null, last: null }, cleared: 0 });
    const a = mk(1);
    const b = mk(2);
    b.enableTx(true);
    a.note = '';
    ask({ case: 'halt', value: { autoOnly: false } });
    expect([a.seq.auto, b.seq.auto, a.note]).toEqual([false, false, '']);
  });
});

describe('a free text from the program', () => {
  const text = (t: string, send: boolean, may: boolean) => ask({ case: 'freeText', value: { text: t, send } }, may);

  it('set in Tx 5; chosen only if it may transmit; Enable Tx never touched', async () => {
    text('tnx bob 73', false, true);
    const q = F.existing(1)!;
    expect([q.seq.tx[5], q.seq.ntx, q.seq.auto]).toEqual(['TNX BOB 73', 6, false]);
    text('NEW', true, false);
    expect([q.seq.tx[5], q.seq.ntx]).toEqual(['NEW', 6]);
    expect(q.note).toContain('Tx 5');
    text('SENT', true, true);
    expect([q.seq.tx[5], q.seq.ntx, q.seq.auto]).toEqual(['SENT', 5, false]);
    // (an empty one sent: what's there; an empty one not sent: cleared)
    text('', true, true);
    expect(q.seq.tx[5]).toBe('SENT');
    text('', false, true);
    expect(q.seq.tx[5]).toBe('');
    await at(60_000);
    expect(started).toEqual([]);
  });

  it('not allowed: can’t change the free text going out', async () => {
    text('HELLO', true, true);
    const q = F.existing(1)!;
    q.enableTx(true);
    await at(15_000);
    text('OTHER', false, false);
    expect(q.seq.tx[5]).toBe('HELLO');
    text('OTHER', true, false);
    expect(q.seq.tx[5]).toBe('HELLO');
  });

  it('goes to the one decoder in use, not to every one', () => {
    insts.set(2, { mode: 'ft8', st: { decoding: null, last: null }, cleared: 0 });
    mk(1).prio = 1;
    mk(2).prio = 2;
    text('ONE', false, true);
    expect([F.existing(1)!.seq.tx[5], F.existing(2)!.seq.tx[5]]).toEqual(['', 'ONE']);
    F.existing(1)!.enableTx(true);
    text('TWO', false, true);
    expect(F.existing(1)!.seq.tx[5]).toBe('TWO');
  });

  it('with no decoder on: nothing', () => {
    insts.clear();
    expect(() => text('X', true, true)).not.toThrow();
    expect(F.all()).toEqual([]);
  });
});

describe('the decodes cleared, callsigns marked, another locator', () => {
  it('clears one pane or both, and doesn’t tell the program back', async () => {
    const q = mk(1);
    q.rxIds.add(5);
    await at(1000);
    out = [];
    ask({ case: 'clear', value: 1 });
    expect([insts.get(1)!.cleared, q.rxIds.size, q.rxFrom]).toEqual([0, 0, T0 + 1000]);
    q.rxIds.add(6);
    ask({ case: 'clear', value: 0 });
    expect([insts.get(1)!.cleared, q.rxIds.size]).toEqual([1, 1]);
    ask({ case: 'clear', value: 2 });
    expect([insts.get(1)!.cleared, q.rxIds.size]).toEqual([2, 0]);
    expect(out.filter((m) => m.case === 'digiCleared')).toEqual([]);
    // (the operator's Clear does)
    D.clear(1, face(insts.get(1)!) as never);
    expect(insts.get(1)!.cleared).toBe(3);
    expect(out.at(-1)).toEqual({ case: 'digiCleared', value: { receiverId: 1 } });
  });

  it('marks a call wherever it is, and one for the last period only there', () => {
    const m = (call: string, background: string, foreground = '', last = false) => ({ call, background, foreground, last });
    const mark = (calls: unknown[], reset = false) => ask({ case: 'highlights', value: { calls, reset } });
    expect(marks.pieces('CQ K1ABC FN42', T0)).toEqual([{ text: 'CQ K1ABC FN42' }]);
    mark([m('K1ABC', '#ffff00'), m('DL1ABC', '#000080', '', true), m('G4XYZ', '', '#101010'), m('EVIL', 'url(x)')]);
    expect(marks.pieces('CQ K1ABC FN42', T0)).toEqual([{ text: 'CQ ' }, { text: 'K1ABC', bg: '#ffff00', fg: '#000000' }, { text: ' FN42' }]);
    expect(marks.pieces('<K1ABC> W9XYZ RR73', 0)[0]).toMatchObject({ text: '<K1ABC>', bg: '#ffff00' });
    expect(marks.pieces('CQ DL1ABC JO62', T0)[1]).toEqual({ text: 'DL1ABC', bg: '#000080', fg: '#ffffff' });
    expect(marks.pieces('CQ DL1ABC JO62', T0 + 15_000)).toHaveLength(1);
    expect(marks.pieces('CQ G4XYZ', T0)[1]).toEqual({ text: 'G4XYZ', bg: '#ffffff', fg: '#101010' });
    expect(marks.pieces('CQ EVIL', T0)).toHaveLength(1);
    expect(marks.pieces('CQ K1ABCD', T0)).toHaveLength(1);
    mark([m('K1ABC', '')]);
    expect(marks.pieces('CQ K1ABC FN42', T0)).toHaveLength(1);
    mark([], true);
    expect(marks.pieces('CQ G4XYZ', T0)).toHaveLength(1);
  });

  it('goes out as the program’s locator until the operator changes theirs; never kept', async () => {
    const q = mk(1);
    let told = 0;
    const un = station.onStation(() => told++);
    ask({ case: 'locator', value: 'IO91wm' });
    expect([station.loadStation().locator, station.keptStation().locator, q.seq.myGrid, told]).toEqual(['IO91wm', 'EN37ab', 'IO91', 1]);
    expect(q.seq.tx[6]).toBe('CQ W9XYZ IO91');
    expect(JSON.parse(mem.get('hl2trx.station') ?? localStorage.getItem('hl2trx.station')!)).toMatchObject({ locator: 'EN37ab' });
    station.saveStation({ call: 'W9XYZ', locator: 'JO01aa' });
    expect(station.loadStation().locator).toBe('JO01aa');
    ask({ case: 'locator', value: 'IO91wm' });
    ask({ case: 'locator', value: '' });
    expect(station.loadStation().locator).toBe('JO01aa');
    ask({ case: 'locator', value: 'rubbish' });
    expect(station.loadStation().locator).toBe('JO01aa');
    un();
  });
});
