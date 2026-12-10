import { describe, expect, it } from 'vitest';
import { bind, classify, fromHid, fromMidi, hidDefaults, relative, shuttleRate, targetsFor, type HidState } from './controllers';

describe('controllers', () => {
  it('reads relative knobs in each encoding', () => {
    expect([relative(65, 'offset'), relative(62, 'offset')]).toEqual([1, -2]);
    expect([relative(1, 'twos'), relative(127, 'twos'), relative(125, 'twos')]).toEqual([1, -1, -3]);
    expect([relative(2, 'signbit'), relative(65, 'signbit'), relative(67, 'signbit')]).toEqual([2, -1, -3]);
  });

  it('tells knobs, faders and buttons apart by what they send', () => {
    expect(classify([65, 65, 66, 63])).toEqual({ kind: 'knob', enc: 'offset' });
    expect(classify([1, 1, 2, 127, 126])).toEqual({ kind: 'knob', enc: 'twos' });
    expect(classify([1, 2, 65, 66])).toEqual({ kind: 'knob', enc: 'signbit' });
    expect(classify([127, 0])).toEqual({ kind: 'button' });
    expect(classify([10, 20, 35, 50, 64, 80])).toEqual({ kind: 'fader' });
    expect(classify([])).toEqual({ kind: 'fader' });
  });

  it('reads MIDI messages', () => {
    const none = () => undefined;
    expect(fromMidi([0x90, 36, 100], 'Pad', none)).toMatchObject({ id: 'midi:Pad:note:1:36', kind: 'button', down: true });
    expect(fromMidi([0x90, 36, 0], 'Pad', none)).toMatchObject({ kind: 'button', down: false });
    expect(fromMidi([0x81, 36, 0], 'Pad', none)).toMatchObject({ id: 'midi:Pad:note:2:36', down: false });
    expect(fromMidi([0xe0, 0x7f, 0x7f], 'Pad', none)).toMatchObject({ kind: 'fader', value: 1 });
    // A CC: a fader until it's known to be a knob or a button.
    expect(fromMidi([0xb0, 21, 127], 'DJ:1', none)).toMatchObject({ id: 'midi:DJ 1:cc:1:21', kind: 'fader', value: 1 });
    expect(fromMidi([0xb0, 21, 127], 'DJ', () => ({ kind: 'knob', enc: 'twos' }))).toMatchObject({ kind: 'knob', delta: -1 });
    expect(fromMidi([0xb0, 21, 127], 'DJ', () => ({ kind: 'button' }))).toMatchObject({ kind: 'button', down: true });
    expect(fromMidi([0xf8], 'DJ', none)).toBeNull();
  });

  it('reads a ShuttleXpress', () => {
    const s: HidState = {};
    expect(fromHid(0x0b33, 0x0020, new Uint8Array([0, 10, 0, 0, 0]), s)).toEqual([]); // (the first report: where the jog is)
    expect(fromHid(0x0b33, 0x0020, new Uint8Array([0, 12, 0, 0, 0]), s)).toMatchObject([{ id: 'hid:shuttle:jog', delta: 2 }]);
    // The jog counter wraps; the ring turned two notches back; button 3 down.
    const e = fromHid(0x0b33, 0x0020, new Uint8Array([0xfe, 254, 0, 4, 0]), { jog: 1, ring: 0, buttons: 0 });
    expect(e).toMatchObject([
      { id: 'hid:shuttle:jog', delta: -3 },
      { id: 'hid:shuttle:ring', kind: 'fader', value: 5 / 14 },
      { id: 'hid:shuttle:btn3', down: true },
    ]);
  });

  it('reads a PowerMate', () => {
    const s: HidState = {};
    expect(fromHid(0x077d, 0x0410, new Uint8Array([0, 0xff, 0, 0, 0, 0]), s)).toMatchObject([{ id: 'hid:powermate:knob', delta: -1 }]);
    expect(fromHid(0x077d, 0x0410, new Uint8Array([1, 0, 0, 0, 0, 0]), s)).toMatchObject([{ id: 'hid:powermate:btn', down: true }]);
    expect(fromHid(0x077d, 0x0410, new Uint8Array([1, 0, 0, 0, 0, 0]), s)).toEqual([]);
  });

  it('shuttles faster further out', () => {
    expect([0, 1, 2, 3, 7].map((n) => shuttleRate(0.5 + n / 14))).toEqual([0, 1, 2, 4, 64]);
    expect(shuttleRate(0.5 - 3 / 14)).toBe(-4);
  });

  it('binds one target an input, and offers what fits', () => {
    let l = bind([], { input: 'a', name: 'A', kind: 'knob', target: { t: 'vfo' } });
    l = bind(l, { input: 'a', name: 'A', kind: 'knob', target: { t: 'volume' } });
    expect(l).toEqual([{ input: 'a', name: 'A', kind: 'knob', target: { t: 'volume' } }]);
    expect(targetsFor('knob').map((t) => t.target.t)).toContain('vfo');
    expect(targetsFor('button').some((t) => t.target.t === 'ptt')).toBe(true);
    expect(hidDefaults(0x0b33).find((b) => b.input === 'hid:shuttle:jog')?.target).toEqual({ t: 'vfo' });
  });
});
