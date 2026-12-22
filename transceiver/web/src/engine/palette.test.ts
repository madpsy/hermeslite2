import { describe, expect, it } from 'vitest';
import { gradient, palette, PALETTE_IDS, PALETTES } from './palette';

/** Entries 0, 64, 128, 192 and 255 before there were others. */
const INFERNO_WAS = [[0, 0, 0], [87, 17, 104], [186, 54, 81], [249, 139, 14], [250, 255, 168]];

const luma = (p: Uint8Array, i: number) => 0.2126 * p[i * 4]! + 0.7152 * p[i * 4 + 1]! + 0.0722 * p[i * 4 + 2]!;

describe('waterfall palettes', () => {
  it.each(PALETTE_IDS)('%s: 256 opaque colours, the same table each time, no jumps', (id) => {
    const p = palette(id);
    expect(p.length).toBe(1024);
    expect(palette(id)).toBe(p);
    for (let i = 0; i < 256; i++) expect(p[i * 4 + 3]).toBe(255);
    for (let i = 1; i < 256; i++) for (let c = 0; c < 3; c++) expect(Math.abs(p[i * 4 + c]! - p[(i - 1) * 4 + c]!), `${id} ${i}`).toBeLessThanOrEqual(9);
  });

  it('every one but the rainbows gets lighter all the way up', () => {
    for (const { id } of PALETTES) {
      if (id === 'turbo' || id === 'classic') continue;
      const p = palette(id);
      for (let i = 1; i < 256; i++) expect(luma(p, i), `${id} ${i}`).toBeGreaterThanOrEqual(luma(p, i - 1) - 1);
    }
  });

  it('ends on its control points', () => {
    expect([...palette('turbo').slice(0, 3)]).toEqual([48, 18, 59]);
    expect([...palette('turbo').slice(1020, 1023)]).toEqual([122, 4, 3]);
    expect([...palette('classic').slice(1020, 1023)]).toEqual([255, 255, 255]);
    expect([...palette('mono').slice(0, 3)]).toEqual([4, 5, 8]);
  });

  it('inferno is as it has always been', () => {
    const p = palette('inferno');
    expect([0, 64, 128, 192, 255].map((i) => [...p.slice(i * 4, i * 4 + 3)])).toEqual(INFERNO_WAS);
  });

  it('a gradient of each, weakest first', () => {
    expect(new Set(PALETTE_IDS.map(gradient)).size).toBe(PALETTE_IDS.length);
    expect(gradient('mono')).toMatch(/^linear-gradient\(90deg, rgb\(4,5,8\), .*rgb\(245,248,255\)\)$/);
  });
});
