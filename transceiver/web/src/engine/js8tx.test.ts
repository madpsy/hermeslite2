import { describe, expect, it } from 'vitest';
import { create } from '@bufbuild/protobuf';
import { DataTxCheckedSchema, DataTxStateSchema, DataTxState_State as St, type DataTxState } from '../wire/gen/control_pb';
import { ASK_MS, Js8Tx, WAIT_MS, type Line } from './js8tx';
import type { DataTxAsk } from './datatx';
import type { Speed } from './js8';

const T0 = 1_791_417_600_000;

function rig(frames = 2) {
  const s = { now: T0 + 1000, dial: 7_078_000, hz: 1000, speed: 'normal' as Speed, problem: '', ready: true, connected: true, error: '' };
  const asks: { id: number; a: DataTxAsk; on: (s: DataTxState) => void }[] = [];
  const cancelled: [number, boolean][] = [];
  const said: string[] = [];
  let ids = 0;
  const checks: [string, string, Record<string, string>][] = [];
  const tx = new Js8Tx({
    now: () => s.now,
    ready: () => s.ready,
    start: (a, on) => {
      if (!s.connected) return null;
      asks.push({ id: ++ids, a, on });
      return ids;
    },
    cancel: (id, now) => void cancelled.push([id, now]),
    check: (encoder, text, o) => {
      checks.push([encoder, text, o]);
      return Promise.resolve(create(DataTxCheckedSchema, s.error ? { ok: false, error: s.error } : { ok: true, kind: `${frames} frames`, sent: JSON.stringify(Array.from({ length: frames }, (_, i) => ({ frame: `FRAME${i}------`, kind: i ? 2 : 1, text: `${i}` }))) }));
    },
    me: () => ({ call: 'K1ABC', grid: 'FN42' }),
    receiverId: 1,
    dialHz: () => s.dial,
    audioHz: () => s.hz,
    speed: () => s.speed,
    levelDb: () => -3,
    source: () => 'JS8 on B',
    problem: () => s.problem,
    changed: (l: Line) => void said.push(`${l.id} ${l.state} ${l.sent}${l.why ? ` ${l.why}` : ''}`),
  });
  const state = (st: St, reason = '', i = asks.length - 1) => asks[i]!.on(create(DataTxStateSchema, { state: st, reason }));
  const at = (ms: number) => {
    s.now = T0 + ms;
    tx.tick();
  };
  return { s, tx, asks, cancelled, said, checks, state, at };
}

describe('sending a line', () => {
  it('a frame a period, asked for just before each, at the frequency it began on', async () => {
    const r = rig();
    expect(await r.tx.send(' hello ', 'W9XYZ')).toBe('');
    expect(r.checks[0]).toEqual(['js8-normal', ' hello ', { call: 'K1ABC', grid: 'FN42', to: 'W9XYZ', identify: '1' }]);
    expect(r.tx.lines()[0]).toMatchObject({ said: 'HELLO', to: 'W9XYZ', state: 'waiting' });
    expect(r.asks).toHaveLength(0);
    r.at(15_000 - ASK_MS - 100);
    expect(r.asks).toHaveLength(0);
    r.at(15_000 - ASK_MS);
    expect(r.asks[0]!.a).toMatchObject({ encoder: 'js8-normal', slotMs: T0 + 15_000, text: 'FRAME0------', options: { kind: '1' }, dialHz: 7_078_000, audioHz: 1000, levelDb: -3, receiverId: 1, source: 'JS8 on B' });
    r.state(St.ON_AIR);
    r.state(St.ON_AIR);
    expect(r.tx.lines()[0]).toMatchObject({ state: 'sending', sent: 1 });
    // (the Tx frequency moved by the operator: this line stays where it was)
    r.s.hz = 2000;
    r.at(28_000);
    r.state(St.DONE);
    r.at(28_400);
    expect(r.asks).toHaveLength(1);
    r.at(28_500);
    expect(r.asks[1]!.a).toMatchObject({ slotMs: T0 + 30_000, text: 'FRAME1------', options: { kind: '2' }, audioHz: 1000 });
    r.state(St.ON_AIR);
    r.at(43_000);
    r.state(St.DONE);
    expect(r.tx.busy).toBe(false);
    expect(r.said).toEqual(['1 waiting 0', '1 sending 1', '1 sending 2', '1 done 2']);
    r.at(60_000);
    expect(r.asks).toHaveLength(2);
  });
  it('lines go one after the other; Halt stops what’s on the air and drops the rest', async () => {
    const r = rig(1);
    await r.tx.send('A', '');
    await r.tx.send('B', '');
    r.at(14_000);
    r.state(St.ON_AIR);
    r.tx.halt();
    expect(r.cancelled).toEqual([[1, true]]);
    expect(r.tx.busy).toBe(false);
    expect(r.said.slice(-2)).toEqual(['1 stopped 1 Stopped', '2 stopped 0 Stopped']);
    // (word of it afterwards changes nothing)
    r.state(St.CANCELLED);
    r.at(60_000);
    expect(r.asks).toHaveLength(1);
  });
  it('never at a dial it wasn’t begun on', async () => {
    const r = rig();
    await r.tx.send('A', '');
    r.at(14_000);
    r.state(St.ON_AIR);
    r.s.dial = 14_078_000;
    r.at(16_000);
    expect(r.cancelled).toEqual([[1, true]]);
    expect(r.said.at(-1)).toBe('1 stopped 1 Stopped: the receiver was retuned');
    r.at(29_000);
    expect(r.asks).toHaveLength(1);
  });
  it('says why not, before anything goes', async () => {
    const r = rig();
    r.s.problem = 'Set your callsign first';
    expect(await r.tx.send('A', '')).toBe('Set your callsign first');
    r.s.problem = '';
    r.s.ready = false;
    expect(await r.tx.send('A', '')).toMatch(/isn’t ready/);
    r.s.ready = true;
    r.s.error = 'there is nothing to send';
    expect(await r.tx.send('A', '')).toBe('There is nothing to send');
    expect(r.tx.busy).toBe(false);
    expect(r.asks).toHaveLength(0);
  });
  it('…also if it came up while the server was asked, or before the next frame', async () => {
    const r = rig();
    const p = r.tx.send('A', '');
    r.s.problem = 'The receiver isn’t in USB';
    expect(await p).toBe('The receiver isn’t in USB');
    r.s.problem = '';
    await r.tx.send('A', '');
    r.at(14_000);
    r.state(St.ON_AIR);
    r.at(28_000);
    r.state(St.DONE);
    r.s.problem = 'The receiver isn’t in USB';
    r.at(29_000);
    expect(r.asks).toHaveLength(1);
    expect(r.said.at(-1)).toBe('1 stopped 1 The receiver isn’t in USB');
  });
  it('waits while another decoder of the session’s has the transmitter, not for ever', async () => {
    const r = rig(1);
    await r.tx.send('A', '');
    r.at(14_000);
    r.state(St.REFUSED, 'this session already has a transmission');
    expect(r.tx.note).toMatch(/^Waiting/);
    r.at(14_100);
    expect(r.asks).toHaveLength(1);
    r.at(29_000);
    expect(r.asks).toHaveLength(2);
    r.state(St.REFUSED, 'this session already has a transmission');
    r.at(14_000 + WAIT_MS + 1000);
    r.state(St.REFUSED, 'this session already has a transmission');
    expect(r.tx.busy).toBe(false);
    expect(r.said.at(-1)).toMatch(/something else of this session/);
  });
  it('any other refusal, a failure or a lost connection ends it and what it says is said', async () => {
    const r = rig(3);
    await r.tx.send('A', '');
    r.at(14_000);
    r.state(St.REFUSED, 'transmitting is locked');
    expect(r.said.at(-1)).toBe('1 stopped 0 Stopped: transmitting is locked');
    await r.tx.send('B', '');
    r.at(29_000);
    r.state(St.ON_AIR);
    r.state(St.FAILED, 'the radio went away');
    expect(r.said.at(-1)).toBe('2 stopped 1 Stopped: the radio went away');
    r.s.connected = false;
    await r.tx.send('C', '');
    r.at(59_000);
    expect(r.said.at(-1)).toBe('3 stopped 0 Stopped: not connected');
  });
  it('a period already begun isn’t begun late', async () => {
    const r = rig(1);
    r.s.now = T0 + 15_100;
    await r.tx.send('A', '');
    r.at(15_200);
    expect(r.asks).toHaveLength(0);
    r.at(28_600);
    expect(r.asks[0]!.a.slotMs).toBe(T0 + 30_000);
  });
});

describe('the lines that go by themselves', () => {
  it('after none of the operator’s, before nobody: the operator’s go first', async () => {
    const r = rig(1);
    await r.tx.send('AUTO', 'K1ABC', { by: T0 + 300_000 });
    await r.tx.send('MINE', '');
    expect(r.tx.lines().map((l) => l.said)).toEqual(['MINE', 'AUTO']);
    expect(r.tx.operators).toBe(true);
  });
  it('are dropped past their time, or as their switch goes off, the operator’s kept', async () => {
    const r = rig(1);
    await r.tx.send('AUTO', 'K1ABC', { by: T0 + 5_000 });
    r.at(5_100);
    expect(r.said.at(-1)).toBe('1 stopped 0 Too late to answer');
    await r.tx.send('AUTO', 'K1ABC', { by: T0 + 300_000 });
    r.at(14_000);
    r.state(St.ON_AIR);
    await r.tx.send('MINE', '');
    r.tx.dropAuto('off');
    expect(r.cancelled).toEqual([[1, true]]);
    expect(r.tx.lines().map((l) => l.said)).toEqual(['MINE']);
  });
});
