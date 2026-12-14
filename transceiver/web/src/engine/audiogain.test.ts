// The receivers' gains reach the mixer whenever audio starts: on a reload they're set before the browser lets it.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AudioOut, WORKLET } from './audio';

interface Mixer {
  port: { onmessage: ((e: { data: unknown }) => void) | null; postMessage: () => void };
  process(i: unknown, o: Float32Array[][]): boolean;
}

/** The real mixer (the worklet's own code), its messages delivered at once. */
let mixer: Mixer | null = null;

function makeMixer(): Mixer {
  let C: (new () => Mixer) | null = null;
  class Base {
    port = { onmessage: null, postMessage: () => {} };
  }
  new Function('AudioWorkletProcessor', 'registerProcessor', WORKLET)(Base, (_n: string, c: new () => Mixer) => (C = c));
  return new (C as unknown as new () => Mixer)();
}

beforeEach(() => {
  mixer = null;
  vi.stubGlobal(
    'AudioContext',
    class {
      state = 'suspended';
      destination = {};
      audioWorklet = { addModule: async () => {} };
      async resume() {
        this.state = 'running';
      }
    },
  );
  vi.stubGlobal(
    'AudioWorkletNode',
    class {
      port = { onmessage: null, postMessage: (data: unknown) => mixer!.port.onmessage!({ data }) };
      constructor() {
        mixer = makeMixer();
      }
      connect() {}
    },
  );
  vi.stubGlobal('AnalyserNode', class {});
});
afterEach(() => vi.unstubAllGlobals());

/** A 48 kHz mono block of full-scale audio for a receiver. */
const loud = (a: AudioOut, id: number) => {
  const n = 4800;
  const b = new Uint8Array(new Int16Array(n).fill(16384).buffer);
  a.push(id, 0, 48000, 1, false, b);
};
/** What the speaker gets, left and right, once the gains have settled. */
const heard = () => {
  let out: Float32Array[][] = [];
  for (let i = 0; i < 4; i++) {
    out = [[new Float32Array(128), new Float32Array(128)], [new Float32Array(128), new Float32Array(128)]];
    mixer!.process([], out);
  }
  return [out[0]![0]![127], out[0]![1]![127]];
};

describe('gains set before audio starts', () => {
  it('are kept: the receiver not selected is silent, the other at its volume and pan', async () => {
    const a = new AudioOut();
    a.setGain(1, 0);
    a.setGain(2, 0.5, -1);
    await a.start();
    loud(a, 1);
    loud(a, 2);
    expect(heard()).toEqual([0.25, 0]);
  });

  it('a receiver played on the server computer’s device is not played here too', async () => {
    const a = new AudioOut();
    a.setGain(1, 1, 0, true);
    await a.start();
    loud(a, 1);
    expect(heard()).toEqual([0, 0]);
  });

  it('the last set counts, and a receiver that went is forgotten', async () => {
    const a = new AudioOut();
    a.setGain(1, 1);
    a.setGain(1, 0);
    a.setGain(2, 0);
    a.remove(2);
    await a.start();
    loud(a, 1);
    expect(heard()).toEqual([0, 0]);
    loud(a, 2); // (a new receiver by that number: as any other, till its gain is set)
    expect(heard()).toEqual([0.5, 0.5]);
    a.setGain(2, 0);
    expect(heard()).toEqual([0, 0]);
  });
});
