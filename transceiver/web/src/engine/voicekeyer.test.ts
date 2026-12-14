import { describe, expect, it } from 'vitest';
import * as K from './voicekeyer';

describe('voice keyer', () => {
  it('trims silence, keeping 100 ms either side', () => {
    const x = new Float32Array(K.RATE * 2);
    for (let i = K.RATE / 2; i < K.RATE; i++) x[i] = 0.3 * Math.sin(i / 7);
    const t = K.trim(x);
    expect(Math.abs(t.length - (K.RATE / 2 + K.RATE / 5))).toBeLessThan(10);
    expect(K.trim(new Float32Array(1000)).length).toBe(0);
  });
  it('normalises the peak', () => {
    const y = K.normalise(Float32Array.from([0.1, -0.2, 0.05]), -6);
    expect(Math.max(...y.map(Math.abs))).toBeCloseTo(10 ** (-6 / 20), 5);
    expect(K.normalise(new Float32Array(3))).toEqual(new Float32Array(3));
  });
  it('frames and paces with the lead', () => {
    const f = K.frames(new Float32Array(K.FRAME * 2 + 10));
    expect(f.length).toBe(3);
    expect(f[2]![9]).toBe(0);
    // At the start, the lead's worth (60 ms: three frames, and the one now) goes at once; then one each 20 ms.
    expect(K.due(0, 100)).toBe(4);
    expect(K.due(20, 100)).toBe(5);
    expect(K.due(1e6, 100)).toBe(100);
    expect(K.endMs(50)).toBe(1120);
  });
  it('writes a WAV header for its length', async () => {
    const w = K.wav(new Float32Array(480));
    expect(w.size).toBe(44 + 960);
    const b = new DataView(await w.arrayBuffer());
    expect(b.getUint32(24, true)).toBe(48_000);
  });
});
