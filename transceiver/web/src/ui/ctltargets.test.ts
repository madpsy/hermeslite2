import { describe, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {}, dispatchEvent: () => true });
  g.document = { addEventListener: () => {}, visibilityState: 'visible' };
});

import transmitSrc from './Transmit.tsx?raw';
import voiceSrc from './VoiceKeyer.tsx?raw';
import { useStore } from '../store';
import * as Cat from '../engine/catalogue';
import { ACTIONS } from '../engine/keys';
import * as fnreg from './fnreg';
import * as readout from './readoutctl';
import * as T from './ctltargets';

const SRC: Record<string, string> = { 'Transmit.tsx': transmitSrc, 'VoiceKeyer.tsx': voiceSrc };
const offered = new Set(Object.values(T.OFFERED_BY).flat());

describe('the catalogue', () => {
  it('has a handler for every entry, with what its mappings need', () => {
    for (const f of Cat.FUNCTIONS) {
      const h = T.HANDLERS[f.id];
      expect(h, f.id).toBeTruthy();
      if (offered.has(f.id)) continue;
      if (f.param) expect(!!(h!.get && (h!.set || h!.turn)), `${f.id}: a value`).toBe(true);
      if (f.toggle) expect(!!(h!.on && h!.setOn), `${f.id}: a switch`).toBe(true);
      if (f.press) expect(!!(h!.run || h!.setOn), `${f.id}: a press`).toBe(true);
      if (f.choices) expect(!!(h!.choice && h!.choose), `${f.id}: its choices`).toBe(true);
      if (f.choices === 'dynamic') expect(!!h!.list, `${f.id}: a list`).toBe(true);
    }
    expect(Object.keys(T.HANDLERS).filter((id) => !Cat.fnOf(id))).toEqual([]);
  });

  it('has each panel-offered entry offered in that panel', () => {
    for (const [file, ids] of Object.entries(T.OFFERED_BY)) for (const id of ids) expect(SRC[file]!.includes(`'${id}'`), `${id} in ${file}`).toBe(true);
  });

  it('has every entry in a category, labelled, once, and every entry bindable to some control', () => {
    const ids = Cat.FUNCTIONS.map((f) => f.id);
    expect(new Set(ids).size).toBe(ids.length);
    for (const f of Cat.FUNCTIONS) {
      expect(Cat.CATEGORIES.includes(f.cat), f.id).toBe(true);
      expect(f.label).toBeTruthy();
      expect((['knob', 'fader', 'button'] as Cat.Kind[]).some((k) => Cat.mappingsFor(f, k).length), f.id).toBe(true);
    }
    expect(Cat.FUNCTIONS.length).toBeGreaterThan(130);
  });

  it("has the keyboard's actions as entries", () => {
    for (const a of ACTIONS) expect(Cat.fnOf(a.id), a.id).toBeTruthy();
  });

  it('offers each continuous value as a knob, a fader, a button step and a button set-to', () => {
    for (const f of Cat.FUNCTIONS.filter((x) => x.param)) {
      expect(Cat.mappingsFor(f, 'knob'), f.id).toEqual(['adjust']);
      expect(Cat.mappingsFor(f, 'fader'), f.id).toEqual(['set']);
      expect(Cat.mappingsFor(f, 'button'), f.id).toEqual(['step', 'setTo']);
    }
    expect(Cat.mappingsFor(Cat.fnOf('tx.ptt')!, 'button')).toEqual(['hold', 'toggle']);
    expect(Cat.mappingsFor(Cat.fnOf('mute')!, 'button')).toEqual(['toggle', 'hold', 'setTo']);
    expect(Cat.mappingsFor(Cat.fnOf('rx.mode')!, 'button')).toEqual(['cycle', 'setTo', 'step']);
    expect(Cat.mappingsFor(Cat.fnOf('tx.ptt')!, 'knob')).toEqual([]);
  });

  it('is searched by label, category, id and other words, every word', () => {
    const all = Cat.fnsFor('button');
    expect(Cat.search(all, '')).toBe(all);
    expect(Cat.search(all, 'split').map((f) => f.id)).toContain('split');
    expect(Cat.search(all, 'transmit ptt').map((f) => f.id)[0]).toBe('tx.ptt');
    expect(Cat.search(all, 'clarifier').map((f) => f.id)).toEqual(['rx.rit']);
    expect(Cat.search(all, 'no such thing')).toEqual([]);
    expect(Cat.shortLabel({ fn: 'rx.2', map: { m: 'press' } })).toBe('RX B');
    expect(Cat.shortLabel(null)).toBe('');
  });

  it('makes saved mappings sound for the entry and the kind', () => {
    const vol = Cat.fnOf('audio.volume')!;
    expect(Cat.cleanMapping(vol, 'knob', { m: 'adjust', step: 0.1, accel: 'high', junk: 1 })).toEqual({ m: 'adjust', step: 0.1, accel: 'high' });
    expect(Cat.cleanMapping(vol, 'button', { m: 'toggle' })).toEqual({ m: 'step', by: 0.02 });
    expect(Cat.cleanMapping(vol, 'fader', { m: 'set', min: 0.2, curve: 'log' })).toEqual({ m: 'set', min: 0.2, curve: 'log', takeover: true });
    expect(Cat.cleanMapping(Cat.fnOf('tx.ptt')!, 'knob', { m: 'adjust' })).toBeNull();
  });
});

const rx1 = (params: Record<string, unknown> = {}) => ({ selectedRx: 1, receivers: { 1: { params } } as never });
const sends = () => {
  const sent: { case: string; value: { params: Record<string, unknown> } & Record<string, unknown> }[] = [];
  useStore.setState({ send: (m: never) => void sent.push(m) } as never);
  return sent;
};

describe('the mappings', () => {
  it('adjust: the volume and the receiver’s level by their step within range; fine; legacy targets read as entries', () => {
    useStore.setState({ volume: 0.99, ...rx1(), mix: {}, access: 'full' });
    T.knob({ t: 'volume' }, 3);
    expect(useStore.getState().volume).toBe(1);
    T.knob({ t: 'knob', id: 'afgain' }, -4);
    expect(useStore.getState().mix[1]!.level).toBe(0.8);
    T.knob({ fn: 'audio.volume', map: { m: 'adjust' } }, -1, { fine: true, key: 'v' });
    expect(useStore.getState().volume).toBe(0.995);
    useStore.setState({ volume: 0.9 });
    T.knob({ fn: 'audio.volume', map: { m: 'adjust', step: 0.1 } }, -2, { key: 'v2' });
    expect(useStore.getState().volume).toBe(0.7);
  });

  it('adjust: the receiver’s RIT, squelch and NR sent as their controls send them', () => {
    useStore.setState(rx1({ rit: { on: false, hz: 20 }, squelch: { on: true, snrDb: 59, hangMs: 500 } }));
    const sent = sends();
    T.knob({ t: 'knob', id: 'rit' }, -3);
    T.knob({ t: 'knob', id: 'squelch' }, 5);
    T.knob({ t: 'knob', id: 'nr' }, -1);
    expect(sent.map((m) => m.value.params.rit ?? m.value.params.squelch ?? m.value.params.nr)).toMatchObject([
      { on: true, hz: -10 },
      { on: true, snrDb: 60 },
      { enabled: false, strength: 0.95 },
    ]);
  });

  it('adjust: a list entry by its entries; choices stop at the ends', () => {
    useStore.setState({ ...rx1({ mode: 1 }), steps: {} as never });
    T.knob({ fn: 'tune.step', map: { m: 'adjust' } }, 1);
    const st = useStore.getState().steps as Record<string, number>;
    expect(Object.values(st)).toHaveLength(1);
    const sent = sends();
    useStore.setState(rx1({ agc: { speed: 4 } }));
    T.knob({ fn: 'rx.agc', map: { m: 'adjust' } }, 3);
    expect(sent).toHaveLength(0);
    T.knob({ fn: 'rx.agc', map: { m: 'adjust' } }, -1);
    expect(sent[0]!.value.params.agc).toMatchObject({ speed: 3 });
  });

  it('set: a fader across the range; with takeover, nothing until it reaches the value', () => {
    useStore.setState({ volume: 0.5 });
    T.fader({ fn: 'audio.volume', map: { m: 'set', takeover: false } }, 0.2, { key: 'f1' });
    expect(useStore.getState().volume).toBe(0.2);
    const tk: Cat.Bound = { fn: 'audio.volume', map: { m: 'set', takeover: true } };
    T.fader(tk, 0.9, { key: 'f2' });
    expect(useStore.getState().volume).toBe(0.2);
    T.fader(tk, 0.3, { key: 'f2' });
    T.fader(tk, 0.1, { key: 'f2' });
    expect(useStore.getState().volume).toBe(0.1);
    T.fader({ fn: 'audio.volume', map: { m: 'set', min: 0.5, max: 1, takeover: true } }, 0.5, { key: 'f3' });
    expect(useStore.getState().volume).toBe(0.1);
    T.fader({ fn: 'audio.volume', map: { m: 'set', min: 0.5, max: 1, takeover: false } }, 0.5, { key: 'f4' });
    expect(useStore.getState().volume).toBe(0.75);
  });

  it('press, toggle, hold (back when let go), step, set to (and set to while held), cycle (through a chosen list)', () => {
    useStore.setState({ ...rx1(), mix: {}, volume: 0.5 });
    T.button({ fn: 'mute', map: { m: 'toggle' } }, true, 'k1');
    T.button({ fn: 'mute', map: { m: 'toggle' } }, false, 'k1');
    expect(useStore.getState().mix[1]!.mute).toBe(true);
    T.button({ fn: 'mute', map: { m: 'toggle' } }, true, 'k1');
    expect(useStore.getState().mix[1]!.mute).toBe(false);
    T.button({ fn: 'mute', map: { m: 'hold' } }, true, 'k2');
    expect(useStore.getState().mix[1]!.mute).toBe(true);
    T.button({ fn: 'mute', map: { m: 'hold' } }, false, 'k2');
    expect(useStore.getState().mix[1]!.mute).toBe(false);
    T.button({ fn: 'audio.volume', map: { m: 'step', by: -0.1 } }, true, 'k3');
    expect(useStore.getState().volume).toBe(0.4);
    T.button({ fn: 'audio.volume', map: { m: 'step', by: 0.2, velocity: true } }, true, 'k3', { velocity: 64 });
    expect(useStore.getState().volume).toBeCloseTo(0.4 + 0.2 * (64 / 127), 3);
    const before = useStore.getState().volume;
    T.button({ fn: 'audio.volume', map: { m: 'setTo', v: 0.1, hold: true } }, true, 'k4');
    expect(useStore.getState().volume).toBe(0.1);
    T.button({ fn: 'audio.volume', map: { m: 'setTo', v: 0.1, hold: true } }, false, 'k4');
    expect(useStore.getState().volume).toBe(before);
    T.button({ fn: 'mute', map: { m: 'setTo', v: 'on' } }, true, 'k5');
    T.button({ fn: 'mute', map: { m: 'setTo', v: 'on' } }, true, 'k5');
    expect(useStore.getState().mix[1]!.mute).toBe(true);
    useStore.setState({ hear: 'sel' });
    T.button({ fn: 'audio.hear', map: { m: 'cycle' } }, true, 'k6');
    expect(useStore.getState().hear).toBe('all');
    T.button({ fn: 'audio.hear', map: { m: 'cycle' } }, true, 'k6');
    expect(useStore.getState().hear).toBe('sel');
    const sent = sends();
    useStore.setState(rx1({ mode: 1, lowHz: 100, highHz: 2800 }));
    T.button({ fn: 'rx.mode', map: { m: 'cycle', list: ['LSB', 'USB'] } }, true, 'k7');
    expect(sent[0]!.value.params.mode).toBe(2);
  });

  it('ctl.layer and ctl.fine are per device', () => {
    T.button({ fn: 'ctl.layer', map: { m: 'setTo', v: '1', hold: true } }, true, 'L', { device: 'midi:X' });
    expect([T.layerOf('midi:X'), T.layerOf('midi:Y')]).toEqual([1, 0]);
    T.button({ fn: 'ctl.layer', map: { m: 'setTo', v: '1', hold: true } }, false, 'L', { device: 'midi:X' });
    expect(T.layerOf('midi:X')).toBe(0);
    T.button({ fn: 'ctl.fine', map: { m: 'toggle' } }, true, 'F', { device: 'midi:X' });
    expect(T.fineOf('midi:X')).toBe(true);
  });

  it('reaches a panel’s entry through what the panel offers, and says so when it isn’t there', () => {
    let on = false;
    const gone = fnreg.provide({ 'tx.comp': { on: () => on, setOn: (v) => void (on = v) } });
    T.button({ fn: 'tx.comp', map: { m: 'toggle' } }, true, 'c');
    expect(on).toBe(true);
    expect(readout.current()?.text).toBe('Compressor: on');
    gone();
    T.button({ fn: 'tx.comp', map: { m: 'toggle' } }, true, 'c');
    expect(on).toBe(true);
  });

  it('says what a binding is now, for LEDs, rings and displays', () => {
    useStore.setState({ ...rx1(), mix: { 1: { level: 1, pan: 0, mute: true, solo: false } }, volume: 0.25 });
    expect(T.litFor({ fn: 'mute', map: { m: 'toggle' } })).toBe(true);
    expect(T.litFor({ fn: 'rx.solo', map: { m: 'toggle' } })).toBe(false);
    expect(T.litFor({ fn: 'audio.volume', map: { m: 'setTo', v: 0.25 } })).toBe(true);
    expect(T.placeFor({ fn: 'audio.volume', map: { m: 'adjust' } })).toBe(0.25);
    expect(T.valueText({ fn: 'audio.volume', map: { m: 'adjust' } })).toBe('25%');
    expect(T.valueText({ fn: 'mute', map: { m: 'toggle' } })).toBe('ON');
  });
});

describe('transmitting', () => {
  const keys = () => {
    const ev: string[] = [];
    (globalThis as unknown as { dispatchEvent: (e: { type: string }) => void }).dispatchEvent = (e) => void ev.push(e.type);
    (globalThis as Record<string, unknown>).KeyboardEvent = class {
      constructor(public type: string) {}
    };
    return ev;
  };

  it('holds PTT while any control holds it, and lets every one go at once (legacy and today’s bindings)', () => {
    useStore.setState({ access: 'full' });
    const ev = keys();
    T.button({ t: 'ptt' }, true, 'a');
    T.button({ fn: 'tx.ptt', map: { m: 'hold' } }, true, 'b');
    T.button({ t: 'ptt' }, false, 'a');
    expect(ev).toEqual(['keydown']);
    T.releaseAll();
    expect(ev).toEqual(['keydown', 'keyup']);
    T.button({ t: 'pttToggle' }, true, 'c');
    T.button({ t: 'pttToggle' }, false, 'c');
    expect(T.pttHeld()).toBe(true);
    T.button({ fn: 'tx.ptt', map: { m: 'toggle' } }, true, 'c');
    expect(T.pttHeld()).toBe(false);
    expect(ev).toEqual(['keydown', 'keyup', 'keydown', 'keyup']);
  });

  it('keys nothing from a page not signed in; a release still goes through', () => {
    const ev = keys();
    useStore.setState({ access: 'full' });
    T.button({ fn: 'tx.ptt', map: { m: 'hold' } }, true, 'p');
    useStore.setState({ access: 'listen' });
    T.button({ fn: 'tx.ptt', map: { m: 'hold' } }, true, 'q');
    T.button({ fn: 'tx.ptt', map: { m: 'hold' } }, false, 'p');
    expect(ev).toEqual(['keydown', 'keyup']);
    let tuned = false;
    const gone = fnreg.provide({ 'tx.tone': { on: () => tuned, setOn: (v) => void (tuned = v) } });
    T.button({ fn: 'tx.tone', map: { m: 'toggle' } }, true, 't');
    expect(tuned).toBe(false);
    gone();
    useStore.setState({ access: 'full' });
  });

  it('lets go of what controls hold when their device goes (a held tone off again; nothing keys again by itself)', () => {
    useStore.setState({ access: 'full' });
    const ev = keys();
    let tone = false;
    const gone = fnreg.provide({ 'tx.tone': { on: () => tone, setOn: (v) => void (tone = v) } });
    T.button({ fn: 'tx.tone', map: { m: 'hold' } }, true, 'h');
    T.button({ fn: 'tx.ptt', map: { m: 'toggle' } }, true, 't');
    expect([tone, T.pttHeld()]).toEqual([true, true]);
    T.releaseAll();
    expect([tone, T.pttHeld()]).toEqual([false, false]);
    expect(ev).toEqual(['keydown', 'keyup']);
    // A release after the fact restores nothing and keys nothing.
    T.button({ fn: 'tx.tone', map: { m: 'hold' } }, false, 'h');
    T.button({ fn: 'tx.ptt', map: { m: 'toggle' } }, false, 't');
    expect([tone, T.pttHeld(), ev.length]).toEqual([false, false, 2]);
    gone();
  });
});
