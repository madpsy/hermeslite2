import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

// A stand-in Leaflet (its overlays and controls counted), canvas and storage: the night's layer on two maps.
const fake = vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k) };
  g.window = Object.assign(globalThis, { addEventListener: () => {}, removeEventListener: () => {} });
  const el = (): Record<string, unknown> => {
    const classes = new Set<string>();
    const attrs: Record<string, string> = {};
    const on: Record<string, () => void> = {};
    return {
      style: {},
      classList: { toggle: (c: string, v: boolean) => (v ? classes.add(c) : classes.delete(c)), has: (c: string) => classes.has(c) },
      setAttribute: (k: string, v: string) => void (attrs[k] = v),
      attrs,
      addEventListener: (k: string, f: () => void) => void (on[k] = f),
      click: () => on.click?.(),
    };
  };
  const els: Record<string, unknown>[] = [];
  const overlays: { url: string; bounds: number[][]; removed: boolean; setUrl(u: string): void; addTo(): unknown; remove(): void }[] = [];
  let urls = 0;
  g.URL = Object.assign(URL, { createObjectURL: () => `blob:${++urls}`, revokeObjectURL: () => {} });
  g.ImageData = class {};
  g.document = { createElement: () => ({ getContext: () => ({ putImageData: () => {} }), toBlob: (cb: (b: object) => void) => cb({}) }) };
  const L = {
    imageOverlay: (url: string, bounds: number[][]) => {
      const o = { url, bounds, removed: false, setUrl: (u: string) => void (o.url = u), addTo: () => o, remove: () => void (o.removed = true) };
      overlays.push(o);
      return o;
    },
    DomUtil: { create: () => (els.push(el()), els[els.length - 1]) },
    DomEvent: { disableClickPropagation: () => {} },
    Control: { extend: (o: { onAdd: () => unknown }) => class { addTo() { o.onAdd(); return this; } remove() {} } },
  };
  return { L, overlays, mem, els };
});
vi.mock('leaflet', () => ({ default: fake.L }));

import { addNight } from './leafmap';
import * as P from '../engine/prefs';

const map = () => {
  const panes: Record<string, { style: Record<string, string> }> = {};
  return { createPane: (n: string) => (panes[n] = { style: {} }), panes } as never as import('leaflet').Map & { panes: typeof panes };
};

describe('the night on the maps', () => {
  beforeEach(() => {
    fake.overlays.length = 0;
    fake.mem.clear();
    vi.useFakeTimers();
  });
  afterEach(() => vi.useRealTimers());

  it('is shaded by default, each world copy, under the markers, again each minute', () => {
    const m = map();
    const off = addNight(m);
    expect(m.panes.night!.style).toMatchObject({ zIndex: '250', pointerEvents: 'none' });
    const live = fake.overlays.filter((o) => !o.removed);
    expect(live).toHaveLength(5);
    expect(live.map((o) => o.bounds[0]![1])).toEqual([-900, -540, -180, 180, 540]);
    expect(live[2]!.bounds).toEqual([[-85.0511287798, -180], [85.0511287798, 180]]);
    const url = live[0]!.url;
    vi.advanceTimersByTime(60_000);
    expect(live[0]!.url).not.toBe(url);
    expect(fake.overlays).toHaveLength(5);
    off();
  });

  it('is switched for every map by one, and kept', () => {
    fake.els.length = 0;
    const a = addNight(map());
    const b = addNight(map());
    const live = () => fake.overlays.filter((o) => !o.removed).length;
    expect(live()).toBe(10);
    // (the first map's button, its box's child: both maps' night goes, the choice kept)
    const [btnA, , btnB] = [fake.els[1]!, fake.els[2], fake.els[3]!] as { click: () => void; attrs: Record<string, string> }[];
    btnA!.click();
    expect(live()).toBe(0);
    expect(btnB!.attrs['aria-pressed']).toBe('false');
    expect(P.get('mapNight')).toBe(false);
    const c = addNight(map());
    expect(live()).toBe(0);
    btnB!.click();
    expect(live()).toBe(15);
    expect(P.get('mapNight')).toBe(true);
    a();
    b();
    c();
  });
});
