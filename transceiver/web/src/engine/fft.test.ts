import { describe, expect, it } from 'vitest';
import { AudioSpectrum } from './fft';

describe('AudioSpectrum', () => {
  it('reads a full-scale sine at 0 dBFS in its bin, and the floor far below', () => {
    const s = new AudioSpectrum(4096, 48000);
    const f = (100 * 48000) / 4096; // on bin 100
    const x = Float32Array.from({ length: 8192 }, (_, i) => Math.sin((2 * Math.PI * f * i) / 48000));
    s.push(x);
    const out = new Float32Array(2048);
    s.db(out);
    expect(out[100]!).toBeCloseTo(0, 1);
    expect(out[400]!).toBeLessThan(-90);
  });
  it('takes one channel of interleaved audio', () => {
    const s = new AudioSpectrum(1024, 48000);
    const x = new Float32Array(4096);
    for (let i = 0; i < 2048; i++) {
      x[2 * i] = 0;
      x[2 * i + 1] = Math.sin((2 * Math.PI * 4687.5 * i) / 48000) * 0.5; // bin 100, right channel
    }
    s.push(x, 2, 1);
    const out = new Float32Array(512);
    s.db(out);
    expect(out[100]!).toBeCloseTo(-6, 0);
  });
});
