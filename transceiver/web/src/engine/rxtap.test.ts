import { describe, expect, it } from 'vitest';
import * as rxtap from './rxtap';
import { AudioOut } from './audio';

describe('receiver audio', () => {
  it('reaches a listener with the speaker off: decoded to 48 kHz, its own receiver only', () => {
    const out = new AudioOut();
    const got: { n: number; ch: number; rate: number; utc: number }[] = [];
    const stop = rxtap.listen(7, (d, ch, rate, _disc, utc) => got.push({ n: d.length, ch, rate, utc }));
    // 12 kHz PCM, mono: 240 samples (20 ms) of a quarter-scale tone
    const pcm = new Uint8Array(480);
    const dv = new DataView(pcm.buffer);
    for (let i = 0; i < 240; i++) dv.setInt16(2 * i, Math.round(8192 * Math.sin(i / 3)), true);
    out.push(7, 0, 12000, 1, false, pcm, 1_765_000_000_123.5);
    out.push(8, 0, 12000, 1, false, pcm); // (nobody listens to 8, and the speaker is off: not even decoded)
    expect(got.length).toBe(1);
    expect(got[0]!.ch).toBe(1);
    expect(got[0]!.rate).toBe(48000);
    expect(got[0]!.utc).toBe(1_765_000_000_123.5); // the header's stamp, passed through
    expect(got[0]!.n).toBeGreaterThan(800); // ~960 at 48 kHz (less the interpolator's delay)
    expect(rxtap.wanted(7)).toBe(true);
    stop();
    expect(rxtap.wanted(7)).toBe(false);
    out.push(7, 0, 12000, 1, false, pcm);
    expect(got.length).toBe(1);
  });
});
