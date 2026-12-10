import { describe, expect, it } from 'vitest';
import { pinchGeometry } from './panadapter';

describe('pinchGeometry', () => {
  const start = { center: 14.2e6, span: 400e3 };
  it('spreading the fingers to twice the distance halves the span, holding the midpoint frequency', () => {
    const g = pinchGeometry(start, 1000, [400, 600], [300, 700]);
    expect(g.span).toBeCloseTo(200e3);
    expect(g.center).toBeCloseTo(14.2e6);
  });
  it('the frequency under an off-centre pinch stays under it', () => {
    const f = start.center + (250 / 1000 - 0.5) * start.span;
    const g = pinchGeometry(start, 1000, [200, 300], [150, 350]);
    expect(g.center + (250 / 1000 - 0.5) * g.span).toBeCloseTo(f);
  });
  it('moving both fingers together pans', () => {
    const g = pinchGeometry(start, 1000, [400, 600], [500, 700]);
    expect(g.span).toBeCloseTo(400e3);
    expect(g.center).toBeCloseTo(14.2e6 - 40e3);
  });
  it('is limited to the 5 kHz to full-band spans', () => {
    expect(pinchGeometry(start, 1000, [490, 510], [0, 1000]).span).toBeCloseTo(8e3); // 400 kHz × 20/1000
    expect(pinchGeometry({ center: 14.2e6, span: 50e3 }, 1000, [490, 510], [0, 1000]).span).toBe(5e3);
    expect(pinchGeometry({ center: 19.2e6, span: 30e6 }, 1000, [0, 1000], [490, 510]).span).toBe(38.4e6);
  });
});

import { grabAt, rxHitAt, tagAt, type RxMark } from './panadapter';

describe('grabAt', () => {
  // 0..1000 px over 14.000–14.100 MHz: 100 Hz a pixel.
  const f0 = 14_000_000;
  const hzpp = 100;
  const rx = (id: number, freq: number, lo: number, hi: number, selected: boolean): RxMark => ({ id, freq, lo: freq + lo, hi: freq + hi, selected });
  const a = rx(1, 14_050_000, 100, 2800, true); // px 501..528
  const b = rx(2, 14_052_000, 100, 2800, false); // px 521..548

  it('grabs the nearest edge, the selected receiver first', () => {
    expect(grabAt(501, f0, hzpp, [a, b], null, 6, false)).toMatchObject({ kind: 'rxLo', id: 1 });
    expect(grabAt(527, f0, hzpp, [b, a], null, 6, false)).toMatchObject({ kind: 'rxHi', id: 1 });
    expect(grabAt(547, f0, hzpp, [a, b], null, 6, false)).toMatchObject({ kind: 'rxHi', id: 2 });
    // (held where it was grabbed: the pointer's distance from the edge, from the pixel's centre)
    const g = grabAt(501, f0, hzpp, [a, b], null, 6, false)!;
    expect('offset' in g ? g.offset : NaN).toBe(f0 + 500.5 * hzpp - a.lo);
  });
  it('grabs the selected passband to tune it, keeping where it was held', () => {
    const g = grabAt(515, f0, hzpp, [a], null, 6, false);
    expect(g?.kind).toBe('rxBody');
    expect(g && 'offset' in g ? g.offset : NaN).toBe(1450); // (from the pixel's centre, as the display reads it)
    // Too narrow to aim at inside: a press there is a click (or a pan).
    const cw = rx(3, 14_050_000, 400, 800, true); // px 504..508
    expect(grabAt(506, f0, hzpp, [cw], null, 2, false)).toBeNull();
  });
  it('grabs the transmitter edges only when they can be set and it is not keyed', () => {
    const tx = { freq: 14_080_000, lo: 14_080_100, hi: 14_083_000, keyed: false, refused: false };
    expect(grabAt(830, f0, hzpp, [a], tx, 6, true)).toEqual({ kind: 'txHi' });
    expect(grabAt(830, f0, hzpp, [a], tx, 6, false)).toBeNull();
    expect(grabAt(830, f0, hzpp, [a], { ...tx, keyed: true }, 6, true)).toBeNull();
    expect(grabAt(200, f0, hzpp, [a], tx, 6, true)).toBeNull();
  });
  it("grabs the selected receiver's notch ahead of its passband, keeping where it was held", () => {
    // 10 Hz a pixel here, so a notch is something to aim at: a at px 5000.. (14.050 MHz) is now px 5010..5280.
    const z = 10;
    const n = { ...a, notches: [{ hz: 14_051_000, width: 60, on: true }], notchesOn: true }; // px 5100
    const g = grabAt(5102, f0, z, [n], null, 6, false);
    expect(g).toEqual({ kind: 'notch', id: 1, index: 0, offset: 15 });
    // Beside it: the passband as before.
    expect(grabAt(5150, f0, z, [n], null, 6, false)?.kind).toBe('rxBody');
    // An edge still wins at the edge, even with a notch near it.
    const e = { ...a, notches: [{ hz: 14_050_120, width: 60, on: true }] }; // px 5012, the low edge at px 5010
    expect(grabAt(5010, f0, z, [e], null, 6, false)?.kind).toBe('rxLo');
    // Another receiver's notches can't be grabbed (select it first).
    const other = { ...b, notches: [{ hz: 14_053_000, width: 60, on: true }] }; // px 5300
    expect(grabAt(5300, f0, z, [a, other], null, 6, false)).toBeNull();
  });
});

describe('rxHitAt', () => {
  // 0..1000 px over 14.000–14.100 MHz: 100 Hz a pixel.
  const f0 = 14_000_000;
  const hzpp = 100;
  const rx = (id: number, freq: number, lo: number, hi: number, selected: boolean): RxMark => ({ id, freq, lo: freq + lo, hi: freq + hi, selected });
  const a = rx(1, 14_050_000, 100, 2800, true); // px 501..528
  const b = rx(2, 14_052_000, 100, 2800, false); // px 521..548
  const cw = rx(3, 14_070_000, 400, 800, false); // px 704..708

  it("a click on another receiver's passband is that receiver", () => {
    expect(rxHitAt(540, f0, hzpp, [a, b, cw], 4)).toBe(2);
  });
  it("the selected receiver's own passband wins where they overlap", () => {
    expect(rxHitAt(525, f0, hzpp, [a, b], 4)).toBeNull();
  });
  it('a narrow one is hit within the slop, and not beyond', () => {
    expect(rxHitAt(711, f0, hzpp, [a, cw], 4)).toBe(3);
    expect(rxHitAt(714, f0, hzpp, [a, cw], 4)).toBeNull();
  });
  it('empty band is nobody: the click tunes', () => {
    expect(rxHitAt(300, f0, hzpp, [a, b, cw], 4)).toBeNull();
  });
});

describe('tagAt', () => {
  const tags = [
    { id: 1, x0: 100, x1: 160, y0: 90, y1: 104 },
    { id: 2, x0: 150, x1: 210, y0: 90, y1: 104 },
  ];
  it('finds the tag under the pointer, the one drawn last on top', () => {
    expect(tagAt(tags, 120, 95)).toBe(1);
    expect(tagAt(tags, 155, 95)).toBe(2);
    expect(tagAt(tags, 200, 100)).toBe(2);
  });
  it('nothing beside or above the tags', () => {
    expect(tagAt(tags, 120, 80)).toBeNull();
    expect(tagAt(tags, 220, 95)).toBeNull();
  });
});
