import { describe, expect, it } from 'vitest';
import { narrowOnly } from './narrow';

describe('media queries for narrow pages', () => {
  it('as written, and as the build writes them', () => {
    for (const m of ['(max-width: 720px)', '(width<=720px)', '(width <= 720px)', '(pointer: coarse) and (max-width: 700px)', '(pointer:coarse) and (width<=700px)', '(720px >= width)']) expect(narrowOnly(m), m).toBe(true);
    for (const m of ['(prefers-reduced-motion: reduce)', '(pointer: coarse)', '(min-width: 900px)', '(width>=900px)', 'print']) expect(narrowOnly(m), m).toBe(false);
  });
});
