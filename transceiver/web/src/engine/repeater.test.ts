import { describe, expect, it } from 'vitest';
import * as R from './repeater';

describe('repeater shift', () => {
  it('offsets the transmitter by the band’s offset', () => {
    const s: R.Shift = { dir: -1, khz: {} };
    expect(R.txOffsetHz(s, 29_680_000)).toBe(-100_000);
    expect(R.txOffsetHz({ ...s, dir: 1 }, 51_310_000)).toBe(500_000);
    expect(R.txOffsetHz({ ...s, dir: 0 }, 29_680_000)).toBe(0);
    const t = R.setKhz(s, 51_000_000, 600);
    expect(R.txOffsetHz(t, 51_310_000)).toBe(-600_000);
    expect(R.txOffsetHz(t, 29_680_000)).toBe(-100_000);
    expect(R.offsetKhz(R.setKhz(s, 29e6, -5), 29e6)).toBe(0);
  });
  it('reverse swaps input and output, and back', () => {
    const s: R.Shift = { dir: -1, khz: {} };
    const a = R.reverse(s, 29_680_000);
    expect(a.hz).toBe(29_580_000);
    expect(a.shift.dir).toBe(1);
    // Now listening on 29.58 and transmitting on 29.68.
    expect(a.hz + R.txOffsetHz(a.shift, a.hz)).toBe(29_680_000);
    const b = R.reverse(a.shift, a.hz);
    expect(b.hz).toBe(29_680_000);
    expect(b.shift.dir).toBe(-1);
    expect(R.reverse({ dir: 0, khz: {} }, 29e6).hz).toBe(29e6);
  });
  it('loads only what it saved', () => {
    const store: Record<string, string> = {};
    (globalThis as { localStorage?: unknown }).localStorage = {
      getItem: (k: string) => store[k] ?? null,
      setItem: (k: string, v: string) => (store[k] = v),
    };
    expect(R.load()).toEqual({ dir: 0, khz: {} });
    R.save({ dir: 1, khz: { '6m': 1000 } });
    expect(R.load()).toEqual({ dir: 1, khz: { '6m': 1000 } });
    store['hl2trx.repeater'] = '{"dir":2}';
    expect(R.load()).toEqual({ dir: 0, khz: {} });
  });
});
