import { describe, expect, it } from 'vitest';

const src = import.meta.glob('../**/*.{ts,tsx}', { query: '?raw', import: 'default', eager: true }) as Record<string, string>;

describe('the shaders', () => {
  // (GLSL ES 3.00, 4.5.4: sampler2D is lowp unless it's said; a phone's GPU then reads a float texture as lowp does,
  // and a frequency in Hz overflows: an empty waterfall there, and a full one on a desktop, which reads it in full)
  it('read their textures in full precision, on a phone too', () => {
    const shaders = Object.entries(src)
      .filter(([f]) => !f.includes('.test.'))
      .flatMap(([f, s]) => s.split('#version 300 es').slice(1).map((x) => [f, x.slice(0, x.indexOf('`'))] as const))
      .filter(([, x]) => x.includes('uniform sampler2D'));
    expect(shaders.length).toBeGreaterThanOrEqual(3);
    for (const [f, x] of shaders) {
      const at = x.indexOf('precision highp sampler2D;');
      expect(at, f).toBeGreaterThanOrEqual(0);
      expect(at, f).toBeLessThan(x.indexOf('uniform sampler2D'));
    }
  });
});
