// RADE V2's receiver built to WebAssembly (web/rade/rade2.wasm) against the pinned library as its own build makes it
// (web/rade/testdata/*_v2*, from `web/rade/build.sh vectors`, reference_v2.cpp): a V2 over the reference made from the
// server's golden speech, three times over, streaming K6AQ, moved 20 Hz with noise 10 dB under it, decoded as FreeDV
// decodes it (its V2 receive step). The modem's arithmetic (acquisition, sync, offset, mistune, the callsign read in
// the same frames) must come out the same; the speech as near as the networks' kernels allow, as V1's.
import { describe, expect, it } from 'vitest';
import { RadeRx, moduleFile, type RadeFactory, type RadeModule } from './radewasm';

const { readFileSync } = (await import(/* @vite-ignore */ `node:${'fs'}`)) as {
  readFileSync(path: string, enc?: string): Uint8Array & string;
};
const dir = (f: string) => decodeURIComponent(new URL(`../../../rade/${f}`, import.meta.url).pathname);
const f32 = (f: string) => {
  const b = readFileSync(dir(f));
  return new Float32Array(b.buffer, b.byteOffset, b.byteLength / 4);
};
type Call = [number, number, number, number, number, number];
const exp = JSON.parse(readFileSync(dir('testdata/expected_v2.json'), 'utf8')) as {
  callsign: string;
  callsigns: number;
  callsignAt: number[];
  speech48: number;
  calls: Call[];
};
const input = f32('testdata/rx_in_v2.f32');
const m: RadeModule = await ((await import(/* @vite-ignore */ dir(moduleFile(2)))) as { default: RadeFactory }).default({
  locateFile: (f) => dir(f),
});

/** The input decoded one call at a time, as the reference made them: the speech, each call as the reference recorded
 * it, and the frame each callsign was read in. */
function decode(bwe: boolean): { rx: RadeRx; speech: Float32Array; calls: Call[]; at: number[] } {
  const rx = new RadeRx(m);
  rx.bwe = bwe;
  const parts: Float32Array[] = [];
  const calls: Call[] = [];
  const at: number[] = [];
  let eoos = 0;
  let frames = 0;
  let read = 0;
  for (let k = 0; ; ) {
    const n = rx.nin;
    if (k + n > input.length) break;
    const out = rx.process(input.subarray(k, k + n));
    k += n;
    calls.push([n, rx.sync ? 1 : 0, out.length > 0 ? 1 : 0, rx.eoos > eoos ? 1 : 0, rx.freqOffset, rx.mistune]);
    eoos = rx.eoos;
    parts.push(out);
    if (out.length > 0) frames++;
    if (rx.calls > read) {
      read = rx.calls;
      at.push(frames);
    }
  }
  const speech = new Float32Array(parts.reduce((s, p) => s + p.length, 0));
  let o = 0;
  for (const p of parts) {
    speech.set(p, o);
    o += p.length;
  }
  return { rx, speech, calls, at };
}

/** The difference in the speech's envelope, 10 ms at a time (dB), where there's speech: the worst, and the mean. */
function envelope(got: Float32Array, want: Float32Array, rate: number): { worst: number; mean: number } {
  const w10 = rate / 100;
  const db = (x: Float32Array, i: number) => {
    let e = 0;
    for (const v of x.subarray(i, i + w10)) e += v * v;
    return 10 * Math.log10(e / w10 + 1e-10);
  };
  let worst = 0;
  let sum = 0;
  let n = 0;
  for (let i = 0; i + w10 <= want.length; i += w10) {
    const w = db(want, i);
    if (w > -50) {
      const d = Math.abs(db(got, i) - w);
      worst = Math.max(worst, d);
      sum += d;
      n++;
    }
  }
  return { worst, mean: sum / n };
}

describe('RADE V2 receiver (wasm)', () => {
  it('decodes as the reference does, the callsign from the stream', () => {
    const { rx, speech, calls, at } = decode(false);
    expect(calls.map((c) => [...c.slice(0, 4), c[5]])).toEqual(exp.calls.map((c) => [...c.slice(0, 4), c[5]]));
    calls.forEach((c, i) => {
      if (c[1]) expect(Math.abs(c[4] - (exp.calls[i]?.[4] ?? NaN))).toBeLessThan(0.02);
    });
    expect(exp.callsign).toBe('K6AQ');
    expect(exp.callsigns).toBe(2);
    expect(rx.callsign).toBe(exp.callsign);
    expect(rx.calls).toBe(exp.callsigns);
    expect(at).toEqual(exp.callsignAt);
    expect(rx.outRate).toBe(16000);
    expect(Math.abs(rx.clockPpm)).toBeLessThan(100);

    const want = f32('testdata/speech16_v2.f32');
    expect(speech.length).toBe(want.length);
    // (three times V1's speech: a worst 10 ms nearer 3 dB than V1's, the mean a small fraction of a dB)
    const { worst, mean } = envelope(speech, want, 16000);
    console.log(`RADE V2 wasm: 16 kHz speech's envelope within ${worst.toFixed(2)} dB of the reference, mean ${mean.toFixed(3)} dB`);
    expect(worst).toBeLessThan(4);
    expect(mean).toBeLessThan(0.5);
    rx.close();
  }, 30_000);

  it('decodes with the bandwidth extension, and starts again on reset', () => {
    const { rx, speech } = decode(true);
    expect(rx.outRate).toBe(48000);
    expect(speech.length).toBe(exp.speech48);
    expect(rx.callsign).toBe('K6AQ');
    rx.reset();
    expect(rx.sync).toBe(false);
    rx.close();
  }, 30_000);

  it('costs (HL2_BENCH=1)', () => {
    if (!(import.meta.env as Record<string, string | undefined>).HL2_BENCH) return;
    for (const bwe of [true, false]) {
      const rx = new RadeRx(m);
      rx.bwe = bwe;
      const t0 = performance.now();
      for (let i = 0; i < 5; i++) for (let k = 0; k < input.length; k += 960) rx.process(input.subarray(k, k + 960));
      const secs = (performance.now() - t0) / 1000;
      const audio = (5 * input.length) / 8000;
      console.log(
        `RADE V2 wasm${bwe ? '' : ', no bandwidth extension'}: ${audio.toFixed(1)} s in ${secs.toFixed(3)} s, ${((secs / audio) * 100).toFixed(2)} % of a core`,
      );
      rx.close();
    }
  }, 60_000);
});
