import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
const h = vi.hoisted(() => {
  const mem = new Map<string, string>();
  const keys: string[] = [];
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.KeyboardEvent = class {
    constructor(public type: string) {}
  };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {}, dispatchEvent: (e: { type: string }) => void keys.push(e.type) });
  g.document = { visibilityState: 'visible', addEventListener: () => {}, removeEventListener: () => {} };
  return { keys };
});

import { useStore } from '../store';
import * as C from '../engine/controllers';
import * as ctl from './ctlctl';
import * as ctltargets from './ctltargets';

const dev = 'Mixer';
const id = (s: string) => `midi:${dev}:${s}`;
const bind = (input: string, kind: C.Kind, fn: string, map: C.Binding['map'], more: Partial<C.Binding> = {}): C.Binding => ({ input, name: input, kind, fn, map, ...more });
const midi = (...m: number[][]) => m.forEach((x) => ctl.midiIn(`t:${dev}`, dev, x));

beforeEach(() => {
  ctl.releaseAll();
  h.keys.length = 0;
  useStore.setState({
    bound: 'r' as never,
    access: 'full',
    ctlOpen: false,
    selectedRx: 1,
    receivers: { 1: { params: {} }, 2: { params: {} } } as never,
    mix: {},
    volume: 0.5,
    ctl: { midi: true, bindings: [], meters: [] },
  });
});

describe('controls as bound', () => {
  it('a relative knob and an absolute fader through their bindings; a deck works its own receiver', () => {
    ctl.setBindings([bind(id('cc:1:1'), 'knob', 'audio.volume', { m: 'adjust' }, { enc: 'offset' }), bind(id('cc:1:2'), 'fader', 'rx.level', { m: 'set', takeover: false }, { deck: 2 })]);
    midi([0xb0, 1, 66]);
    expect(useStore.getState().volume).toBe(0.54);
    midi([0xb0, 2, 0]);
    expect(useStore.getState().mix[2]?.level).toBe(0);
    expect(useStore.getState().mix[1]).toBeUndefined();
  });

  it('a layer: its controls take their place while a control holds it (a shift button), the base back after', () => {
    ctl.setBindings([
      bind(id('cc:1:1'), 'knob', 'audio.volume', { m: 'adjust' }, { enc: 'twos' }),
      bind(id('cc:1:1'), 'knob', 'rx.pan', { m: 'adjust' }, { enc: 'twos', layer: 1 }),
      bind(id('note:1:10'), 'button', 'ctl.layer', { m: 'setTo', v: '1', hold: true }),
    ]);
    midi([0x90, 10, 127], [0xb0, 1, 1]);
    expect(useStore.getState().volume).toBe(0.5);
    expect(useStore.getState().mix[1]?.pan).toBe(0.05);
    midi([0x80, 10, 0], [0xb0, 1, 1]);
    expect(useStore.getState().volume).toBe(0.52);
    expect(ctltargets.layerOf(`midi:${dev}`)).toBe(0);
  });

  it('a jog wheel: fine while its top is touched, or turning only then', () => {
    ctl.setBindings([bind(id('cc:1:3'), 'knob', 'audio.volume', { m: 'adjust' }, { enc: 'twos', touch: id('note:1:50'), touchMode: 'fine' }), bind(id('cc:1:4'), 'knob', 'rx.pan', { m: 'adjust' }, { enc: 'twos', touch: id('note:1:51'), touchMode: 'only' })]);
    midi([0xb0, 3, 1]);
    expect(useStore.getState().volume).toBe(0.52);
    midi([0x90, 50, 127], [0xb0, 3, 1]);
    expect(useStore.getState().volume).toBe(0.525);
    midi([0xb0, 4, 1]);
    expect(useStore.getState().mix[1]?.pan ?? 0).toBe(0);
    midi([0x90, 51, 127], [0xb0, 4, 1]);
    expect(useStore.getState().mix[1]?.pan).toBe(0.05);
  });

  it('a pad’s velocity scales its step', () => {
    ctl.setBindings([bind(id('note:1:36'), 'button', 'audio.volume', { m: 'step', by: 0.2, velocity: true })]);
    midi([0x90, 36, 127], [0x80, 36, 0]);
    expect(useStore.getState().volume).toBeCloseTo(0.7);
  });

  it('a button’s hold (600 ms) does its second action', async () => {
    vi.useFakeTimers();
    ctl.setBindings([bind(id('note:1:40'), 'button', 'mute', { m: 'toggle' }, { second: { fn: 'rx.solo', map: { m: 'toggle' } } })]);
    midi([0x90, 40, 127]);
    vi.advanceTimersByTime(700);
    midi([0x80, 40, 0]);
    expect(useStore.getState().mix[1]?.solo).toBe(true);
    expect(useStore.getState().mix[1]?.mute).toBe(false);
    midi([0x90, 40, 127], [0x80, 40, 0]);
    expect(useStore.getState().mix[1]?.mute).toBe(true);
    vi.useRealTimers();
  });

  it('does nothing while the Controllers window is open but show itself; a release still goes through', () => {
    ctl.setBindings([bind(id('note:1:1'), 'button', 'tx.ptt', { m: 'hold' })]);
    midi([0x90, 1, 127]);
    expect(h.keys).toEqual(['keydown']);
    useStore.setState({ ctlOpen: true });
    midi([0x80, 1, 0]);
    expect(h.keys).toEqual(['keydown', 'keyup']);
    midi([0x90, 1, 127]);
    expect(h.keys).toEqual(['keydown', 'keyup']);
    expect(useStore.getState().ctlLast?.input.id).toBe(id('note:1:1'));
  });

  it('lets PTT go when the device goes, and never keys again by itself', () => {
    ctl.setBindings([bind(id('note:1:1'), 'button', 'tx.ptt', { m: 'hold' })]);
    midi([0x90, 1, 127]);
    ctl.releaseAll();
    midi([0x80, 1, 0]);
    expect(h.keys).toEqual(['keydown', 'keyup']);
  });

  it('offers the server the MIDI controls bound to PTT (of its devices this page applies)', () => {
    useStore.setState({ ctlServer: { devices: [{ id: 'midi:Mixer', kind: 'midi', name: 'Mixer', radio: 'aa', radioName: '', here: true, applying: true }], available: true, error: '' } as never });
    ctl.setBindings([bind(id('note:2:1'), 'button', 'tx.ptt', { m: 'toggle' }), bind(id('cc:1:64'), 'button', 'tx.ptt', { m: 'hold' }), bind(id('note:1:9'), 'button', 'mute', { m: 'toggle' })]);
    expect(ctl.midiPtt()).toEqual([
      { control: 'midi:Mixer/note:2:1', toggle: true },
      { control: 'midi:Mixer/cc:1:64', toggle: false },
    ]);
    useStore.setState({ ctlServer: undefined });
    expect(ctl.midiPtt()).toEqual([]);
  });
});

describe('what goes back to the controller', () => {
  it('LEDs following their binding (blinking if asked), a ring its value, a meter its reading', () => {
    useStore.setState({ mix: { 1: { level: 1, pan: 0, mute: true, solo: false } }, signal: { 1: -73 } as never });
    const s: C.Saved = {
      midi: true,
      bindings: [
        bind(id('note:1:1'), 'button', 'mute', { m: 'toggle' }, { led: { when: 'fn', on: 5, off: 1 } }),
        bind(id('note:1:2'), 'button', 'rx.solo', { m: 'toggle' }, { led: { when: 'fn' } }),
        bind(id('note:1:3'), 'button', 'mute', { m: 'toggle' }, { led: { when: 'fn', blink: true } }),
        bind(id('cc:1:7'), 'knob', 'audio.volume', { m: 'adjust' }, { led: { when: 'value', to: id('cc:1:8') } }),
      ],
      meters: [{ to: id('cc:1:20'), name: 'VU', what: 'smeter', segments: 0 }],
    };
    useStore.setState({ volume: 0.5 });
    const on = ctl.feedback(s, true);
    expect(on).toEqual([
      { to: id('note:1:1'), msgs: [[0x90, 1, 5]] },
      { to: id('note:1:2'), msgs: [[0x90, 2, 0]] },
      { to: id('note:1:3'), msgs: [[0x90, 3, 127]] },
      { to: id('cc:1:8'), msgs: [[0xb0, 8, 64]] },
      { to: id('cc:1:20'), msgs: [[0xb0, 20, Math.round((54 / 114) * 127)]] },
    ]);
    expect(ctl.feedback(s, false)[2]).toEqual({ to: id('note:1:3'), msgs: [[0x90, 3, 0]] });
  });

  it('only the binding in the layer now shows', () => {
    const s: C.Saved = {
      midi: true,
      bindings: [bind(id('note:1:1'), 'button', 'mute', { m: 'toggle' }, { led: { when: 'on' } }), bind(id('note:1:1'), 'button', 'rx.solo', { m: 'toggle' }, { layer: 1, led: { when: 'off' } })],
      meters: [],
    };
    expect(ctl.feedback(s, true, () => 0)).toEqual([{ to: id('note:1:1'), msgs: [[0x90, 1, 127]] }]);
    expect(ctl.feedback(s, true, () => 1)).toEqual([{ to: id('note:1:1'), msgs: [[0x90, 1, 0]] }]);
  });
});
