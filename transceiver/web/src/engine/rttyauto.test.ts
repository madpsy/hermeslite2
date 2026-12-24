// The decoder's own class, its receiver and the server's transmitter pretended: a station answers in Baudot time.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { DataTxState } from '../wire/gen/control_pb';
import { DataTxState_State as St } from '../wire/gen/control_pb';

const h = vi.hoisted(() => ({ take: null as null | ((m: unknown) => void), tx: null as null | { id: number; text: string; hz: number; ends: boolean; on: (s: unknown) => void }, ready: true, sent: [] as { text: string; hz: number }[], id: 0, cancelled: 0 }));
vi.mock('./decoders/rttypool', () => ({
  open: (_k: string, _r: number, _o: unknown, f: (m: unknown) => void) => void (h.take = f),
  close: () => {},
  set: () => {},
  audio: () => {},
  find: async () => null,
  poolState: () => ({ state: 'ready' }),
  onPoolState: () => () => {},
}));
vi.mock('./datatx', async () => ({
  DataState: (await import('../wire/gen/control_pb')).DataTxState_State,
  ready: () => h.ready,
  start: (a: { text: string; audioHz: number }, on: (s: unknown) => void) => ((h.tx = { id: ++h.id, text: a.text, hz: a.audioHz, ends: false, on }), h.id),
  append: (_id: number, t: string, end = false) => {
    if (h.tx) [h.tx.text, h.tx.ends] = [h.tx.text + t, h.tx.ends || end];
  },
  cancel: () => {
    h.cancelled++;
    const t = h.tx!;
    h.tx = null;
    t.on({ state: St.CANCELLED, sent: t.text, sentChars: 3, pending: 0, reason: '' });
  },
}));

import { RttyInstance } from './decoders/rtty';
import { CQ_FRESH_MS, NO_MORE_MS, RttyAuto, WAIT_MS, lastCq, rttyMemory, type Env } from './rttyauto';
import { RTTY_MEMORIES } from './cwmem';
import { MAX_CQS, type Got, type Kind } from './rttyseq';

const SAYS: Record<Kind, string> = { cq: 'CQ TEST M0ABC M0ABC CQ\n', call: 'M0ABC M0ABC\n', exch: '{CALL} 599 001 001 {CALL}\n', spexch: '{CALL} TU 599 001 001 M0ABC\n', tu: 'TU M0ABC TEST\n', agn: 'AGN AGN\n', repeat: '599 001 001\n' };
const CHAR_MS = 165;

function make(o: Partial<{ me: string; needExch: boolean; keepOn: boolean; logs: boolean; why: string }> = {}) {
  const logged: string[] = [];
  const w = { dial: 14_080_000 };
  const inst = new RttyInstance(1, { kind: 'rtty', lossless: true, opts: { baud: 45.45, shift: 170, markHz: 2125, polarity: 'auto', usos: true, afc: true } } as never, () => w.dial, { levelDb: () => 0, source: () => 0 } as never);
  const env: Env = {
    now: () => Date.now(),
    me: () => o.me ?? 'M0ABC',
    needExch: () => o.needExch ?? true,
    keepOn: () => o.keepOn ?? true,
    dialHz: () => w.dial,
    text: (k, call) => (o.why ? { why: o.why } : { text: SAYS[k].replace(/\{CALL\}/g, call) }),
    log: async (call: string, g: Got) => (logged.push([call, g.rst, g.exch].join(' ').trim()), o.logs ?? true),
  };
  const auto = new RttyAuto(inst, env);
  /** Time, and the transmitter: what's asked goes out at Baudot's speed. */
  const go = async (ms: number) => {
    for (let t = 0; t < ms; t += 100) {
      if (h.tx && h.tx.ends) {
        const t0 = h.tx as typeof h.tx & { left?: number };
        t0.left ??= t0.text.length * CHAR_MS;
        t0.on({ state: St.ON_AIR, sent: t0.text, sentChars: Math.max(1, t0.text.length - Math.ceil(t0.left / CHAR_MS)), pending: 1, reason: '' } as Partial<DataTxState>);
        t0.left -= 100;
        if (t0.left <= 0) {
          h.tx = null;
          h.sent.push({ text: t0.text.trim(), hz: t0.hz });
          t0.on({ state: St.DONE, sent: t0.text, sentChars: t0.text.length, pending: 0, reason: '' });
        }
      }
      await vi.advanceTimersByTimeAsync(100);
    }
  };
  const status = (state: number, hiHz = 2125) => h.take!({ type: 'status', gen: 0, state, hiHz, snrDb: 12, reverse: false, quality: 1, afcHz: 0 });
  const lock = (locked: boolean) => h.take!({ type: 'lock', gen: 0, locked });
  /** They send, a character at a time. */
  const they = async (text: string, hz = 2125, sure = '9') => {
    status(2, hz);
    lock(true);
    for (const c of text) {
      h.take!({ type: 'text', gen: 0, text: c, sure });
      await go(CHAR_MS);
    }
    status(0, hz);
    lock(false);
  };
  /** Until ours has gone (in `s` at most). */
  const ours = async () => {
    for (let i = 0; i < 300 && h.tx; i++) await go(100);
  };
  const said = () => h.sent.splice(0).map((x) => x.text);
  return { inst, auto, w, go, they, ours, said, status, logged, phase: () => auto.get().phase, note: () => auto.get().note };
}

describe('RTTY QSOs on the clock', () => {
  beforeEach(() => {
    vi.useFakeTimers({ now: 1_800_000_000_000 });
    Object.assign(h, { take: null, tx: null, ready: true, sent: [], cancelled: 0 });
  });
  afterEach(() => vi.useRealTimers());

  it('sends nothing until it’s started, whatever is read', async () => {
    const m = make();
    await m.they('M0ABC DE K1ABC K1ABC KN ');
    await m.they('CQ TEST K1ABC K1ABC CQ ');
    await m.go(60_000);
    expect(m.said()).toEqual([]);
    expect(h.tx).toBeNull();
    expect(m.auto.get().cq).toMatchObject({ call: 'K1ABC', hz: 2125 });
  });

  it('running: CQ, a caller 60 Hz off, the exchange on our own tones, logged, TU, the next one', async () => {
    const m = make();
    m.auto.run();
    await m.ours();
    expect(m.said()).toEqual(['CQ TEST M0ABC M0ABC CQ']);
    await m.go(1600);
    await m.they('K1ABC K1ABC ', 2185);
    await m.go(1000);
    expect(m.auto.get()).toMatchObject({ phase: 'exchange', their: 'K1ABC' });
    await m.ours();
    expect(h.sent[0]!.hz).toBe(2125);
    expect(m.said()).toEqual(['K1ABC 599 001 001 K1ABC']);
    await m.go(1600);
    await m.they('M0ABC 599 042 042 M0ABC ', 2185);
    await m.go(1000);
    expect(m.logged).toEqual(['K1ABC 599 042']);
    await m.ours();
    expect(m.said()).toEqual(['TU M0ABC TEST']);
    expect(m.auto.get()).toMatchObject({ phase: 'cq', done: 1, note: 'logged K1ABC 599 042' });
    await m.go(1600);
    await m.they('N1XX N1XX ');
    await m.go(1000);
    expect(m.auto.get().their).toBe('N1XX');
  });

  it('answering: on the caller’s tones, logged when they go on, then done', async () => {
    const m = make();
    await m.they('CQ TEST K1ABC K1ABC CQ ', 1900);
    await m.go(1000);
    const cq = m.auto.get().cq!;
    m.auto.answer(cq.call, cq.hz);
    await m.ours();
    expect(h.sent[0]!.hz).toBe(1900);
    await m.go(1600);
    await m.they('M0ABC 599 014 014 M0ABC ', 1900);
    await m.go(1000);
    await m.ours();
    expect(m.said()).toEqual(['M0ABC M0ABC', 'K1ABC TU 599 001 001 M0ABC']);
    await m.go(1600);
    await m.they('TU K1ABC TEST ', 1900);
    await m.go(1000);
    expect(m.logged).toEqual(['K1ABC 599 014']);
    expect(m.phase()).toBe('idle');
    await m.go(60_000);
    expect(m.said()).toEqual([]);
  });

  it('no answers: a CQ every few seconds, then it stops by itself', async () => {
    const m = make();
    m.auto.run();
    await m.go(MAX_CQS * (WAIT_MS.cq + 26 * CHAR_MS) + 20_000);
    expect(m.said()).toHaveLength(MAX_CQS);
    expect([m.phase(), m.note()]).toEqual(['idle', `no answer to ${MAX_CQS} CQs`]);
  });

  it('never over someone: waits while a signal is there, and for text to end', async () => {
    const m = make();
    m.auto.run();
    await m.ours();
    m.said();
    await m.go(1600);
    m.status(2);
    await m.go(WAIT_MS.cq + 5000);
    expect(h.tx).toBeNull();
    await m.they('K1ABC '.repeat(6));
    expect(h.tx).toBeNull();
    await m.go(1000);
    expect(m.auto.get().their).toBe('K1ABC');
    // (the signal still there, idling, nothing more read: ended)
    const n = make();
    n.auto.run();
    await n.ours();
    await n.go(1600);
    await n.they('K1ABC K1ABC ');
    n.status(2);
    await n.go(NO_MORE_MS - 500);
    expect(n.phase()).toBe('cq');
    await n.go(1000);
    expect(n.phase()).toBe('exchange');
  });

  it('the operator’s hand stops it: Stop, Halt, sending, a retune, the window closed', async () => {
    const a = make();
    a.auto.run();
    await a.go(500);
    a.auto.stop();
    expect([h.cancelled, a.phase(), a.note()]).toEqual([1, 'idle', 'stopped']);
    const b = make();
    b.auto.run();
    await b.go(500);
    b.inst.halt();
    await b.go(300);
    expect([b.phase(), b.note()]).toEqual(['idle', 'stopped']);
    const c = make();
    c.auto.run();
    await c.ours();
    await c.go(500);
    c.inst.send('HELLO');
    await c.go(300);
    expect([c.phase(), c.note()]).toEqual(['idle', 'you’re sending: over to you']);
    h.tx = null;
    const d = make();
    d.auto.run();
    await d.ours();
    d.w.dial += 500;
    await d.go(300);
    expect([d.phase(), d.note()]).toEqual(['idle', 'the receiver was retuned: stopped']);
    h.sent.length = 0;
    const e = make();
    e.auto.run();
    await e.go(500);
    e.auto.close();
    await e.go(60_000);
    expect([h.sent.length, h.tx]).toEqual([0, null]);
  });

  it('not sent: says why, and doesn’t go on trying', async () => {
    const a = make({ me: '' });
    a.auto.run();
    expect([a.phase(), a.note()]).toEqual(['idle', 'your callsign isn’t set']);
    h.ready = false;
    const b = make();
    b.auto.run();
    expect([b.phase(), b.note()]).toEqual(['idle', 'not sent: the transmitter isn’t ready (no radio, or not connected)']);
    h.ready = true;
    const c = make({ why: 'no text' });
    c.auto.run();
    expect([c.phase(), c.note()]).toEqual(['idle', 'no text']);
    const d = make();
    d.auto.run();
    h.tx!.on({ state: St.REFUSED, sent: '', sentChars: 0, pending: 0, reason: 'out of band' });
    h.tx = null;
    await d.go(500);
    expect([d.phase(), d.note()]).toEqual(['idle', 'not sent: out of band']);
    await d.go(60_000);
    expect(h.tx).toBeNull();
  });

  it('not logged: stops, and says so', async () => {
    const m = make({ logs: false });
    m.auto.run();
    await m.ours();
    await m.go(1600);
    await m.they('K1ABC ');
    await m.go(1000);
    await m.ours();
    await m.go(1600);
    await m.they('599 7 7 ');
    await m.go(1500);
    expect([m.phase(), m.note()]).toEqual(['idle', 'K1ABC 599 7 wasn’t logged: stopped']);
  });

  it('not confirmed: left to the operator, logged once if they say so', async () => {
    const m = make();
    m.auto.answer('K1ABC');
    await m.ours();
    await m.go(1600);
    await m.they('M0ABC 599 014 014 ');
    await m.go(60_000);
    expect(m.logged).toEqual([]);
    expect(m.auto.get().unconfirmed).toMatchObject({ call: 'K1ABC', got: { exch: '014' } });
    m.auto.settle(true);
    m.auto.settle(true);
    await m.go(100);
    expect(m.logged).toEqual(['K1ABC 599 014']);
    expect(m.note()).toBe('logged K1ABC 599 014');
  });

  it('a second start is refused while one runs; an old CQ isn’t offered', async () => {
    const m = make();
    await m.they('CQ CQ DE K1ABC K1ABC K ');
    m.auto.run();
    m.auto.answer('K1ABC');
    expect(m.auto.get().running).toBe(true);
    m.auto.stop();
    await m.go(CQ_FRESH_MS + 1000);
    expect(m.auto.get().cq).toBeNull();
  });
});

describe('what it sends, what it offers', () => {
  it('the memories by what they send; the usual ones where there’s none', () => {
    const kinds: Kind[] = ['cq', 'exch', 'tu', 'call', 'spexch', 'repeat', 'agn'];
    expect(kinds.map((k) => RTTY_MEMORIES.findIndex((m) => m.text === rttyMemory(RTTY_MEMORIES, k)))).toEqual([0, 1, 2, 3, 4, 5, 6]);
    const mine = [{ label: '', key: '', text: 'CQ CQ DE {MYCALL} {MYCALL} PSE K{NL}' }, { label: '', key: '', text: '{CALL} DE {MYCALL} UR {RST} NAME ANN K{NL}' }];
    expect(rttyMemory(mine, 'cq')).toBe(mine[0]!.text);
    expect(rttyMemory(mine, 'spexch')).toBe(mine[1]!.text);
    expect(rttyMemory(mine, 'agn')).toBe('AGN AGN{NL}');
  });
  it('the newest CQ, once its call is whole', () => {
    expect(lastCq('CQ TEST K1ABC K1ABC CQ ')).toBe('K1ABC');
    expect(lastCq('CQ CQ DE K1ABC K1ABC PSE K ')).toBe('K1ABC');
    expect(lastCq('CQ DX NA N1XX ')).toBe('N1XX');
    expect(lastCq('CQ K1ABC K N1XX DE K1ABC 599 K ')).toBe('K1ABC');
    expect(lastCq('TU W9XYZ TEST ')).toBe('W9XYZ');
    expect(lastCq('CQ TEST K1AB')).toBeNull();
    expect(lastCq('N1XX DE K1ABC 599 K ')).toBeNull();
    expect(lastCq('')).toBeNull();
  });
});
