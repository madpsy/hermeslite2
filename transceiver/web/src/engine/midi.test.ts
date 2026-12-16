import { describe, expect, it } from 'vitest';
import * as M from './midi';

const P = (ctl?: (id: string) => M.Ctl | undefined, pair?: (ch: number, n: number) => boolean | undefined) => new M.Parser('DJ:1', ctl, pair);

describe('reading MIDI', () => {
  it('notes: buttons with their velocity (note-on 0 is a release)', () => {
    const p = P();
    expect(p.read([0x90, 36, 100])).toEqual([{ id: 'midi:DJ 1:note:1:36', name: 'DJ:1 · note 36 (ch 1)', kind: 'button', down: true, velocity: 100 }]);
    expect(p.read([0x90, 36, 0])).toMatchObject([{ kind: 'button', down: false }]);
    expect(p.read([0x8f, 36, 64])).toMatchObject([{ id: 'midi:DJ 1:note:16:36', down: false }]);
  });

  it('aftertouch (poly and channel) as a value, marked so it is ignored unless bound; program change as a press', () => {
    const p = P();
    expect(p.read([0xa0, 36, 127])).toMatchObject([{ id: 'midi:DJ 1:pat:1:36', kind: 'fader', value: 1, aux: true }]);
    expect(p.read([0xd1, 64])).toMatchObject([{ id: 'midi:DJ 1:at:2', kind: 'fader', aux: true }]);
    expect(p.read([0xc0, 5])).toMatchObject([
      { id: 'midi:DJ 1:pc:1:5', down: true },
      { id: 'midi:DJ 1:pc:1:5', down: false },
    ]);
    expect(p.read([0xf8])).toEqual([]);
  });

  it('pitch bend as a 14-bit fader', () => {
    const p = P();
    expect(p.read([0xe0, 0x7f, 0x7f])).toMatchObject([{ id: 'midi:DJ 1:pb:1', kind: 'fader', value: 1 }]);
    expect(p.read([0xe0, 0, 0x40])[0]).toMatchObject({ value: 8192 / 16383 });
  });

  it('a CC: a fader until known as a knob (its encoding) or a button', () => {
    expect(P().read([0xb0, 21, 127])).toMatchObject([{ id: 'midi:DJ 1:cc:1:21', kind: 'fader', value: 1 }]);
    expect(P(() => ({ kind: 'knob', enc: 'twos' })).read([0xb0, 21, 127])).toMatchObject([{ kind: 'knob', delta: -1 }]);
    expect(P(() => ({ kind: 'knob', enc: 'offset' })).read([0xb0, 21, 61])).toMatchObject([{ kind: 'knob', delta: -3 }]);
    expect(P(() => ({ kind: 'knob', enc: 'signbit' })).read([0xb0, 21, 66])).toMatchObject([{ kind: 'knob', delta: -2 }]);
    expect(P(() => ({ kind: 'knob', enc: 'signbit2' })).read([0xb0, 21, 66])).toMatchObject([{ kind: 'knob', delta: 2 }]);
    expect(P(() => ({ kind: 'button' })).read([0xb0, 21, 127])).toMatchObject([{ kind: 'button', down: true, velocity: 127 }]);
    expect(P(() => ({ kind: 'button' })).read([0xb0, 21, 0])).toMatchObject([{ kind: 'button', down: false }]);
  });

  it('a 14-bit CC: found when its LSB follows its MSB, or paired outright', () => {
    const p = P();
    p.read([0xb0, 7, 64]);
    p.read([0xb0, 39, 0]);
    expect(p.found14.has('1:7')).toBe(true);
    expect(p.read([0xb0, 7, 127])).toMatchObject([{ id: 'midi:DJ 1:cc14:1:7', kind: 'fader', value: (127 << 7) / 16383 }]);
    expect(p.read([0xb0, 39, 127])).toMatchObject([{ id: 'midi:DJ 1:cc14:1:7', value: 1 }]);
    const q = P(undefined, (_c, n) => n === 1);
    expect(q.read([0xb0, 1, 0x40])).toMatchObject([{ id: 'midi:DJ 1:cc14:1:1' }]);
    // A relative 14-bit knob reads its delta around the middle.
    const k = P(() => ({ kind: 'knob', enc: 'offset' }), () => true);
    k.read([0xb0, 2, 64]);
    expect(k.read([0xb0, 34, 3])).toMatchObject([{ kind: 'knob', delta: 3 }]);
  });

  it('NRPN: the parameter chosen, its data (MSB alone, or once its LSB comes), increment and decrement as a knob', () => {
    const p = P();
    expect(p.read([0xb0, 99, 1])).toEqual([]);
    expect(p.read([0xb0, 98, 2])).toEqual([]);
    expect(p.read([0xb0, 6, 64])).toMatchObject([{ id: 'midi:DJ 1:nrpn:1:130', kind: 'fader', value: (64 << 7) / 16383 }]);
    expect(p.read([0xb0, 38, 127])).toMatchObject([{ id: 'midi:DJ 1:nrpn:1:130', value: ((64 << 7) | 127) / 16383 }]);
    // (now it's known to send an LSB: its MSB waits for it)
    expect(p.read([0xb0, 6, 10])).toEqual([]);
    expect(p.read([0xb0, 96, 0])).toMatchObject([{ kind: 'knob', delta: 1 }]);
    expect(p.read([0xb0, 97, 3])).toMatchObject([{ kind: 'knob', delta: -3 }]);
    // RPN null deselects: data entry goes back to being a plain CC.
    p.read([0xb0, 101, 127]);
    p.read([0xb0, 100, 127]);
    expect(p.read([0xb0, 6, 1])).toMatchObject([{ id: 'midi:DJ 1:cc:1:6' }]);
  });

  it('learns what a CC is from what it sends', () => {
    expect(M.classify([65, 65, 66, 63])).toEqual({ kind: 'knob', enc: 'offset' });
    expect(M.classify([1, 1, 2, 127, 126])).toEqual({ kind: 'knob', enc: 'twos' });
    expect(M.classify([127, 0, 127, 0])).toEqual({ kind: 'button' });
    expect(M.classify([10, 12, 15, 17, 20])).toEqual({ kind: 'fader' });
  });
});

describe('back to the controller', () => {
  it('lights an LED, a ring, a 14-bit and an NRPN control, a motor fader', () => {
    expect(M.led('midi:DJ 1:note:2:36', true)).toEqual([[0x91, 36, 127]]);
    expect(M.led('midi:DJ 1:note:2:36', false, 127, 5)).toEqual([[0x91, 36, 5]]);
    expect(M.led('midi:DJ 1:cc:1:20', true, 3)).toEqual([[0xb0, 20, 3]]);
    expect(M.out('midi:DJ 1:cc:1:20', 0.5)).toEqual([[0xb0, 20, 64]]);
    expect(M.out('midi:DJ 1:cc14:1:7', 1)).toEqual([
      [0xb0, 7, 127],
      [0xb0, 39, 127],
    ]);
    expect(M.out('midi:DJ 1:nrpn:1:130', 0)).toEqual([
      [0xb0, 99, 1],
      [0xb0, 98, 2],
      [0xb0, 6, 0],
      [0xb0, 38, 0],
    ]);
    expect(M.out('midi:DJ 1:pb:3', 1)).toEqual([[0xe2, 0x7f, 0x7f]]);
    expect(M.out('hid:shuttle:jog', 1)).toBeNull();
    expect(M.idParts('midi:A B:cc:1:20')).toEqual({ device: 'A B', type: 'cc', ch: 1, n: 20 });
  });

  it('a meter on level LEDs: smooth, or to a segment', () => {
    expect(M.meterValue(-73, -127, -13)).toBeCloseTo(54 / 114);
    expect(M.meterValue(-73, -127, -13, 8)).toBe(4 / 8);
    expect(M.meterValue(NaN, 0, 1)).toBe(0);
    expect(M.meterValue(99, 0, 1)).toBe(1);
  });

  it('sends only changes, at most one every 50 ms a control, the last change kept for its turn', () => {
    const l = new M.OutLimiter(50);
    expect(l.offer('a', [[1]], 0)).toEqual([[1]]);
    expect(l.offer('a', [[1]], 10)).toBeNull();
    expect(l.offer('a', [[2]], 20)).toBeNull();
    expect(l.offer('a', [[3]], 30)).toBeNull();
    expect(l.waiting).toBe(true);
    expect(l.due(40)).toEqual([]);
    expect(l.due(60)).toEqual([[3]]);
    expect(l.offer('b', [[9]], 61)).toEqual([[9]]);
    l.reset();
    expect(l.offer('a', [[3]], 62)).toEqual([[3]]);
  });
});
