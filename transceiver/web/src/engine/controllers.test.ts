import { describe, expect, it, vi } from 'vitest';
import * as C from './controllers';
import { bind, classify, fromHid, fromMidi, hidDefaults, relative, shuttleRate, type Binding, type HidState } from './controllers';
import * as Cat from './catalogue';

const mem = new Map<string, string>();
vi.stubGlobal('localStorage', {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => void mem.set(k, String(v)),
  removeItem: (k: string) => void mem.delete(k),
});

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

  it('binds one entry an input in each layer, and offers what fits', () => {
    let l = bind([], { input: 'a', name: 'A', kind: 'knob', fn: 'tune.vfo', map: { m: 'adjust' } });
    l = bind(l, { input: 'a', name: 'A', kind: 'knob', fn: 'audio.volume', map: { m: 'adjust' } });
    l = bind(l, { input: 'a', name: 'A', kind: 'knob', fn: 'rx.rit', map: { m: 'adjust' }, layer: 1 });
    expect(l.map((b) => b.fn)).toEqual(['audio.volume', 'rx.rit']);
    expect(C.bindingFor(l, 'a', 0)?.fn).toBe('audio.volume');
    expect(C.bindingFor(l, 'a', 1)?.fn).toBe('rx.rit');
    // (a layer with nothing of its own leaves the base binding)
    expect(C.bindingFor(l, 'a', 2)?.fn).toBe('audio.volume');
    expect(Cat.fnsFor('knob').map((f) => f.id)).toContain('tune.vfo');
    expect(Cat.fnsFor('button').some((f) => f.id === 'tx.ptt')).toBe(true);
    expect(hidDefaults(0x0b33).find((b) => b.input === 'hid:shuttle:jog')).toMatchObject({ fn: 'tune.vfo', map: { m: 'adjust' } });
  });

  it("reads the bindings kept before the catalogue as the same bindings, and nothing saved as none", () => {
    localStorage.removeItem('hl2trx.controllers');
    expect(C.load()).toEqual({ midi: false, bindings: [], meters: [] });
    const old = {
      midi: true,
      bindings: [
        { input: 'midi:X:cc:1:1', name: 'K', kind: 'knob', enc: 'offset', target: { t: 'vfo' } },
        { input: 'midi:X:cc:1:2', name: 'F', kind: 'fader', target: { t: 'volume' } },
        { input: 'midi:X:note:1:36', name: 'P', kind: 'button', target: { t: 'ptt' } },
        { input: 'midi:X:note:1:37', name: 'T', kind: 'button', target: { t: 'pttToggle' } },
        { input: 'midi:X:note:1:38', name: 'A', kind: 'button', target: { t: 'action', id: 'split' } },
        { input: 'midi:X:note:1:39', name: 'N', kind: 'button', target: { t: 'action', id: 'gone.away' } },
      ],
    };
    localStorage.setItem('hl2trx.controllers', JSON.stringify(old));
    const s = C.load();
    expect(s.midi).toBe(true);
    expect(s.bindings.map((b) => [b.fn, b.map])).toEqual([
      ['tune.vfo', { m: 'adjust' }],
      ['audio.volume', { m: 'set', takeover: false }],
      ['tx.ptt', { m: 'hold' }],
      ['tx.ptt', { m: 'toggle' }],
      ['split', { m: 'toggle' }],
    ]);
    expect(s.bindings[0]!.enc).toBe('offset');
    // Saved again in today's form, it reads back the same.
    C.save(s);
    expect(C.load()).toEqual(s);
    localStorage.removeItem('hl2trx.controllers');
  });

  it('keeps second and double presses, decks, layers, touch and LEDs; drops nonsense', () => {
    const b = C.cleanBinding({
      input: 'midi:X:note:1:40', name: 'B', kind: 'button', fn: 'mute', map: { m: 'toggle' },
      second: { fn: 'rx.solo', map: { m: 'toggle' } }, double: { fn: 'nope' }, deck: 2, layer: 9,
      led: { when: 'fn', blink: true, on: 300, off: 5 },
    });
    expect(b).toEqual({ input: 'midi:X:note:1:40', name: 'B', kind: 'button', fn: 'mute', map: { m: 'toggle' }, second: { fn: 'rx.solo', map: { m: 'toggle' } }, deck: 2, led: { when: 'fn', blink: true, on: 127, off: 5 } });
    const j = C.cleanBinding({ input: 'midi:X:cc:1:5', name: 'J', kind: 'knob', fn: 'tune.vfo', map: { m: 'adjust', step: 10 }, touch: 'midi:X:note:1:50', touchMode: 'only', layer: 1 });
    expect(j).toMatchObject({ touch: 'midi:X:note:1:50', touchMode: 'only', layer: 1, map: { m: 'adjust', step: 10 } });
    expect(C.cleanBinding({ input: 'x', kind: 'knob', fn: 'tx.ptt', map: { m: 'hold' } })).toBeNull();
  });

  it("exports a device's profile and imports it on another computer's device of another name, round trip", () => {
    const mk = (input: string, fn: string, kind: Cat.Kind = 'button'): Binding => ({ input, name: input, kind, ...Cat.bound(fn, kind)! });
    const s: C.Saved = {
      midi: true,
      bindings: [mk('midi:DJ 1:note:1:36', 'mute', 'button'), { ...mk('midi:DJ 1:cc:1:7', 'audio.volume', 'fader'), touch: 'midi:DJ 1:note:1:9', touchMode: 'fine', led: { when: 'value', to: 'midi:DJ 1:cc:1:8' } }, mk('midi:Pads:note:1:36', 'split')],
      meters: [{ to: 'midi:DJ 1:cc:1:20', name: 'VU', what: 'smeter', segments: 8 }],
    };
    const text = C.exportProfile(s, 'midi:DJ 1', 'DJ 1');
    expect(JSON.parse(text).format).toBe(C.PROFILE_FORMAT);
    const other: C.Saved = { midi: true, bindings: [mk('midi:DJ 2:note:1:1', 'nr'), mk('midi:Pads:note:1:37', 'mute')], meters: [] };
    const got = C.importProfile(other, 'midi:DJ 2', text);
    expect(got.bindings.map((b) => b.input).sort()).toEqual(['midi:DJ 2:cc:1:7', 'midi:DJ 2:note:1:36', 'midi:Pads:note:1:37']);
    expect(got.bindings.find((b) => b.input === 'midi:DJ 2:cc:1:7')).toMatchObject({ touch: 'midi:DJ 2:note:1:9', led: { to: 'midi:DJ 2:cc:1:8' } });
    expect(got.meters).toEqual([{ to: 'midi:DJ 2:cc:1:20', name: 'VU', what: 'smeter', segments: 8 }]);
    // and back out again: the same profile
    expect(JSON.parse(C.exportProfile(got, 'midi:DJ 2', 'DJ 1'))).toEqual(JSON.parse(text));
    expect(() => C.importProfile(other, 'midi:DJ 2', '{"x":1}')).toThrow();
    expect(C.devicesIn(s).sort()).toEqual(['midi:DJ 1', 'midi:Pads']);
  });
});
