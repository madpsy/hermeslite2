// The playback mixer (the AudioWorklet's code), run here in a stand-in for the worklet's scope.
import { describe, expect, it } from 'vitest';
import { WORKLET } from './audio';

interface Port {
  onmessage: ((e: { data: unknown }) => void) | null;
  postMessage: (m: unknown) => void;
}
interface Proc {
  port: Port;
  process: (inputs: unknown, outputs: Float32Array[][]) => boolean;
}

/** A mixer as the worklet makes it. */
function mixer(): Proc {
  let Cls: (new () => Proc) | null = null;
  class AudioWorkletProcessor {
    port: Port = { onmessage: null, postMessage: () => {} };
  }
  new Function('AudioWorkletProcessor', 'registerProcessor', 'sampleRate', WORKLET)(
    AudioWorkletProcessor,
    (_: string, c: new () => Proc) => (Cls = c),
    48000,
  );
  return new Cls!();
}

const push = (m: Proc, data: Float32Array, channels: number, discontinuity = false) =>
  m.port.onmessage!({ data: { type: 'push', id: 1, data, channels, target: 960, discontinuity } });

/** One 128-sample render quantum: left and right. */
function render(m: Proc): [Float32Array, Float32Array] {
  const out = [new Float32Array(128), new Float32Array(128)];
  m.process([], [out]);
  return [out[0]!, out[1]!];
}

describe('the playback mixer', () => {
  it('plays on through a change from mono to stereo and back (binaural on and off), whatever is queued', () => {
    const m = mixer();
    // Mono 20 ms frames (960 samples) of 0.25, a few queued; then stereo frames (L 0.5, R -0.5) while the mono
    // ones are still queued; the queue then runs dry and fills again, as the network does.
    for (let k = 0; k < 4; k++) push(m, new Float32Array(960).fill(0.25), 1);
    for (let i = 0; i < 10; i++) render(m);
    const st = new Float32Array(1920);
    for (let i = 0; i < 960; i++) [st[2 * i], st[2 * i + 1]] = [0.5, -0.5];
    for (let k = 0; k < 3; k++) push(m, st.slice(), 2);
    let heardStereo = false;
    for (let round = 0; round < 20; round++) {
      for (let i = 0; i < 60; i++) {
        const [l, r] = render(m);
        if (l[0] === 0.5 && r[0] === -0.5) heardStereo = true;
      }
      // (a gap, then more: stereo, then mono again half way)
      for (let k = 0; k < 2; k++) push(m, round < 10 ? st.slice() : new Float32Array(960).fill(0.25), round < 10 ? 2 : 1);
    }
    expect(heardStereo).toBe(true);
    // Mono at the end, and still playing.
    for (let k = 0; k < 3; k++) push(m, new Float32Array(960).fill(0.25), 1);
    let heardMono = false;
    for (let i = 0; i < 40; i++) {
      const [l, r] = render(m);
      if (l[0] === 0.25 && r[0] === 0.25) heardMono = true;
    }
    expect(heardMono).toBe(true);
  });

  it('a block straddling frames of different channel counts plays each as its own', () => {
    const m = mixer();
    // 100 mono samples then stereo: one 128-sample block takes all the mono and the first 28 stereo pairs.
    push(m, new Float32Array(100).fill(0.25), 1);
    const st = new Float32Array(2000);
    for (let i = 0; i < 1000; i++) [st[2 * i], st[2 * i + 1]] = [0.5, -0.5];
    push(m, st, 2);
    const [l, r] = render(m);
    expect([l[99], r[99]]).toEqual([0.25, 0.25]);
    expect([l[100], r[100]]).toEqual([0.5, -0.5]);
  });
});
