// The QR code. All lengths and masks were read back by a phone maker's own reader when it was written; here, the same
// squares are held to by reading them back by the standard's steps, and one known by heart.

import { describe, expect, it } from 'vitest';
import { correction, qr, qrPath } from './qr';

const LINK = 'https://calm-river-some.trycloudflare.com/#qr=k7Rm2Qx9LpW4tZc8NbHdAA';

describe('a QR code', () => {
  it('its error correction: the standard’s own example (01234567, version 1-M)', () => {
    expect(correction([0x10, 0x20, 0x0c, 0x56, 0x61, 0x80, 0xec, 0x11, 0xec, 0x11, 0xec, 0x11, 0xec, 0x11, 0xec, 0x11], 10)).toEqual([0xa5, 0x24, 0xd4, 0xc1, 0xed, 0x36, 0xc7, 0x87, 0x2c, 0x55]);
  });

  it('as big as the text needs, up to 213 bytes', () => {
    const side = (n: number) => qr('a'.repeat(n))?.length ?? null;
    expect([1, 14, 15, 26, 27, 42, 62, 84, 106, 122, 152, 180, 181, 213, 214].map(side)).toEqual([21, 21, 25, 25, 29, 29, 33, 37, 41, 45, 49, 53, 57, 57, null]);
    expect(qr('é'.repeat(7))?.length).toBe(21);
    expect(qr('é'.repeat(8))?.length).toBe(25);
  });

  it('its format says level M and the mask, in both places', () => {
    // (the standard's table for M, masks 0 to 7)
    const want = [0x5412, 0x5125, 0x5e7c, 0x5b4b, 0x45f9, 0x40ce, 0x4f97, 0x4aa0];
    for (let m = 0; m < 8; m++) {
      const q = qr(LINK, m)!;
      const n = q.length;
      const up = [0, 1, 2, 3, 4, 5, 7, 8].map((r) => q[r]![8]!);
      const along = [7, 5, 4, 3, 2, 1, 0].map((c) => q[8]![c]!);
      const bits = (l: boolean[]) => l.reduce((s, b, i) => s | (b ? 1 << i : 0), 0);
      expect(bits([...up, ...along])).toBe(want[m]);
      expect(bits([...[1, 2, 3, 4, 5, 6, 7, 8].map((k) => q[8]![n - k]!), ...[7, 6, 5, 4, 3, 2, 1].map((k) => q[n - k]![8]!)])).toBe(want[m]);
      expect(q[n - 8]![8]).toBe(true);
    }
  });

  it('its path draws every dark square and no other', () => {
    const q = qr(LINK)!;
    const got = q.map((r) => r.map(() => false));
    for (const [, x, y, w] of qrPath(q).matchAll(/M(\d+) (\d+)h(\d+)v1h-\d+z/g)) for (let i = 0; i < Number(w); i++) got[Number(y) - 4]![Number(x) - 4 + i] = true;
    expect(got).toEqual(q);
  });
});
