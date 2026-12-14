import { describe, expect, it } from 'vitest';
import { cropOf, rgba } from './sstv';
import { cleanSstv, SSTV_MODES } from './spec';

describe('SSTV', () => {
  it('crops a picture where the server will (sstv::Image::fit: the middle, at the shape)', () => {
    // (wider than 320 × 256: the sides go; taller: the top and bottom; the same shape: all of it)
    expect(cropOf(640, 480, 320, 256)).toEqual({ x: 20, y: 0, cw: 600, ch: 480 });
    expect(cropOf(100, 300, 320, 256)).toEqual({ x: 0, y: 110, cw: 100, ch: 80 });
    expect(cropOf(640, 512, 320, 256)).toEqual({ x: 0, y: 0, cw: 640, ch: 512 });
    expect(cropOf(4032, 3024, 320, 240)).toEqual({ x: 0, y: 0, cw: 4032, ch: 3024 });
    expect(cropOf(1, 1, 320, 256)).toEqual({ x: 0, y: 0, cw: 1, ch: 1 });
  });

  it('makes a picture opaque RGBA from RGB', () => {
    expect([...rgba(new Uint8Array([1, 2, 3, 4, 5, 6]), 2, 1)]).toEqual([1, 2, 3, 255, 4, 5, 6, 255]);
  });

  it('keeps the modes the receiver and encoder have', () => {
    expect(SSTV_MODES).toHaveLength(35);
    expect(new Set(SSTV_MODES).size).toBe(35);
    expect(cleanSstv({ txMode: 'pd290', force: 'fax480' })).toEqual({ force: 'fax480', nr: true, txMode: 'pd290', tpl: '' });
  });
});
