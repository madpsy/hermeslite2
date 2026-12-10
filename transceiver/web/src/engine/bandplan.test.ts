import { beforeEach, describe, expect, it } from 'vitest';
import * as bp from './bandplan';

const store = new Map<string, string>();
beforeEach(() => {
  store.clear();
  (globalThis as { localStorage?: unknown }).localStorage = {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => void store.set(k, v),
    removeItem: (k: string) => void store.delete(k),
  };
});

describe('band plan', () => {
  it('has each region its own edges, segments inside their bands and in order', () => {
    for (const r of [1, 2, 3]) {
      const p = bp.defaultPlan(r);
      expect(p.bands.length).toBe(10);
      expect(typeof bp.parsePlan(JSON.parse(JSON.stringify(p)))).toBe('object');
      for (const b of p.bands) {
        let last = b.lo;
        for (const s of b.segments) {
          expect(s.lo).toBeGreaterThanOrEqual(last);
          expect(s.hi).toBeLessThanOrEqual(b.hi);
          last = s.hi;
        }
      }
    }
    expect(bp.defaultPlan(1).bands[1]!.hi).toBe(3.8e6);
    expect(bp.defaultPlan(2).bands[1]!.hi).toBe(4.0e6);
    expect(bp.defaultPlan(3).bands[1]!.hi).toBe(3.9e6);
  });
  it('finds the band and segment at a frequency', () => {
    const p = bp.defaultPlan(1);
    expect(bp.at(p, 14.074e6).segment?.kind).toBe('digi');
    expect(bp.at(p, 14.225e6).segment?.kind).toBe('phone');
    expect(bp.at(p, 14.1e6).segment?.kind).toBe('beacon');
    expect(bp.at(p, 15e6).band).toBeUndefined();
  });
  it('refuses a broken plan, saying why', () => {
    expect(bp.parsePlan({ bands: [{ name: '20', lo: 14.35e6, hi: 14e6 }] })).toMatch(/low below high/);
    expect(bp.parsePlan({ bands: [{ name: '20', lo: 14e6, hi: 14.35e6, segments: [{ kind: 'ssb', lo: 14e6, hi: 14.1e6 }] }] })).toMatch(/kind/);
    expect(bp.parsePlan({ bands: [{ name: '20', lo: 14e6, hi: 14.35e6, segments: [{ kind: 'cw', lo: 13.9e6, hi: 14.1e6 }] }] })).toMatch(/outside/);
    expect(bp.parsePlan({ bands: [{ name: 'a', lo: 14e6, hi: 14.35e6 }, { name: 'b', lo: 14.3e6, hi: 14.4e6 }] })).toMatch(/overlap/);
    expect(bp.parsePlan('x')).toMatch(/not a band plan/);
  });
  it('reads and writes segments as text', () => {
    const b = bp.defaultPlan(1).bands[5]!;
    const t = bp.segmentsText(b);
    expect(t.startsWith('cw 14000-14070, digi 14070-14099')).toBe(true);
    expect(bp.parseSegments(t)).toEqual(b.segments);
    expect(bp.parseSegments('cw 14000 to 14070')).toMatch(/kind low-high/);
    expect(bp.parseSegments('')).toEqual([]);
  });
  it('keeps an edited plan, and resets to the region', () => {
    expect(bp.custom()).toBe(false);
    const p = bp.defaultPlan(1);
    p.bands = p.bands.filter((b) => b.name !== '60');
    bp.save(p);
    expect(bp.custom()).toBe(true);
    expect(bp.load(2).bands.map((b) => b.name)).not.toContain('60');
    bp.reset();
    expect(bp.load(2).bands[1]!.hi).toBe(4.0e6);
    store.set('hl2trx.bandplan', '{broken');
    expect(bp.load(1).bands.length).toBe(10);
  });
});
