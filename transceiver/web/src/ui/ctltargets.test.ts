import { describe, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {}, dispatchEvent: () => true });
  g.document = { addEventListener: () => {}, visibilityState: 'visible' };
});

import { useStore } from '../store';
import * as C from '../engine/controllers';
import * as T from './ctltargets';

describe('the catalogue', () => {
  it('has a handler for every entry, and lists each target once a kind', () => {
    for (const kind of ['knob', 'fader', 'button'] as C.Kind[]) {
      const keys = C.targetsFor(kind).map((e) => C.targetKey(e.target));
      expect(new Set(keys).size).toBe(keys.length);
      for (const k of keys) expect(T.HANDLED[kind].includes(k) || (k.startsWith('action:') && T.HANDLED[kind].includes('action:*')), `${kind} ${k}`).toBe(true);
      for (const e of C.targetsFor(kind)) expect(e.category && e.label).toBeTruthy();
    }
  });

  it('is searched by label and category, every word', () => {
    const all = C.targetsFor('button');
    expect(C.search(all, '')).toBe(all);
    expect(C.search(all, 'split').map((e) => C.targetKey(e.target))).toContain('action:split');
    expect(C.search(all, 'transmit ptt').map((e) => C.targetKey(e.target))).toEqual(['ptt', 'pttToggle']);
    expect(C.search(all, 'no such thing')).toEqual([]);
    expect(C.validTarget({ t: 'knob', id: 'rit' }, 'knob')).toBe(true);
    expect(C.validTarget({ t: 'knob', id: 'rit' }, 'button')).toBe(false);
    expect(C.shortLabel({ t: 'action', id: 'rx.2' })).toBe('RX B');
    expect(C.shortLabel(null)).toBe('');
  });
});

describe('the continuous targets', () => {
  it('turn the volume and the selected receiver’s level within their range', () => {
    useStore.setState({ volume: 0.99, selectedRx: 1, receivers: { 1: { params: {} } } as never, mix: {} });
    T.knob({ t: 'volume' }, 3);
    expect(useStore.getState().volume).toBe(1);
    T.knob({ t: 'knob', id: 'afgain' }, -4);
    expect(useStore.getState().mix[1]!.level).toBe(0.8);
  });

  it('send the receiver’s RIT, squelch and NR as their controls do', () => {
    const sent: { value: { params: Record<string, unknown> } }[] = [];
    useStore.setState({ selectedRx: 1, receivers: { 1: { params: { rit: { on: false, hz: 20 }, squelch: { on: true, snrDb: 59, hangMs: 500 } } } } as never, send: (m: never) => void sent.push(m) } as never);
    T.knob({ t: 'knob', id: 'rit' }, -3);
    T.knob({ t: 'knob', id: 'squelch' }, 5);
    T.knob({ t: 'knob', id: 'nr' }, -1);
    expect(sent.map((m) => m.value.params.rit ?? m.value.params.squelch ?? m.value.params.nr)).toMatchObject([
      { on: true, hz: -10 },
      { on: true, snrDb: 60 },
      { enabled: false, strength: 0.95 },
    ]);
  });

  it('holds PTT while any control holds it, and lets every one go at once', () => {
    const ev: string[] = [];
    (globalThis as unknown as { dispatchEvent: (e: { type: string }) => void }).dispatchEvent = (e) => void ev.push(e.type);
    (globalThis as Record<string, unknown>).KeyboardEvent = class {
      constructor(public type: string) {}
    };
    T.button({ t: 'ptt' }, true, 'a');
    T.button({ t: 'ptt' }, true, 'b');
    T.button({ t: 'ptt' }, false, 'a');
    expect(ev).toEqual(['keydown']);
    T.releaseAll();
    expect(ev).toEqual(['keydown', 'keyup']);
    T.button({ t: 'pttToggle' }, true, 'c');
    T.button({ t: 'pttToggle' }, false, 'c');
    expect(T.pttHeld()).toBe(true);
    T.button({ t: 'pttToggle' }, true, 'c');
    expect(T.pttHeld()).toBe(false);
    expect(ev).toEqual(['keydown', 'keyup', 'keydown', 'keyup']);
  });
});
