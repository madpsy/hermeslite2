// The receiver built to WebAssembly (web/rade/rade.wasm) against the pinned library as its own build makes it
// (web/rade/testdata/, from `web/rade/build.sh vectors`, reference.cpp): the server's golden over, moved 20 Hz with
// noise 10 dB under it, decoded as FreeDV decodes it (its receive step, then its bandwidth extension). The modem's
// arithmetic (acquisition, sync, offset, the callsign) must come out the same; the speech as near as the networks'
// kernels allow (the wasm's are Opus's portable ones, the reference's NEON's, which approximate tanh and the sigmoid
// differently).
import { describe, expect, it } from 'vitest';
import { RadeRx, type RadeFactory, type RadeModule } from './radewasm';

// (Node's file reading, which the page's types don't know: tests run in node)
const { readFileSync } = (await import(/* @vite-ignore */ `node:${'fs'}`)) as {
  readFileSync(path: string, enc?: string): Uint8Array & string;
};
const dir = (f: string) => decodeURIComponent(new URL(`../../../rade/${f}`, import.meta.url).pathname);
const f32 = (f: string) => {
  const b = readFileSync(dir(f));
  return new Float32Array(b.buffer, b.byteOffset, b.byteLength / 4);
};
type Call = [number, number, number, number, number];
const exp = JSON.parse(readFileSync(dir('testdata/expected.json'), 'utf8')) as {
  callsign: string;
  callsigns: number;
  calls: Call[];
};
const input = f32('testdata/rx_in.f32');
const m: RadeModule = await ((await import(/* @vite-ignore */ dir('rade.mjs'))) as { default: RadeFactory }).default({
  locateFile: (f) => dir(f),
});

/** The input decoded one modem frame a call, as the reference made them: the speech, and each call as the reference
 * recorded it. */
function decode(bwe: boolean): { rx: RadeRx; speech: Float32Array; calls: Call[] } {
  const rx = new RadeRx(m);
  rx.bwe = bwe;
  const parts: Float32Array[] = [];
  const calls: Call[] = [];
  let eoos = 0;
  for (let at = 0; ; ) {
    const n = rx.nin;
    if (at + n > input.length) break;
    const out = rx.process(input.subarray(at, at + n));
    at += n;
    calls.push([n, rx.sync ? 1 : 0, out.length > 0 ? 1 : 0, rx.eoos > eoos ? 1 : 0, rx.freqOffset]);
    eoos = rx.eoos;
    parts.push(out);
  }
  const speech = new Float32Array(parts.reduce((s, p) => s + p.length, 0));
  let o = 0;
  for (const p of parts) {
    speech.set(p, o);
    o += p.length;
  }
  return { rx, speech, calls };
}

/** The worst difference in the speech's envelope, 10 ms at a time (dB), where there's speech. */
function envelope(got: Float32Array, want: Float32Array, rate: number): number {
  const w10 = rate / 100;
  const db = (x: Float32Array, i: number) => {
    let e = 0;
    for (const v of x.subarray(i, i + w10)) e += v * v;
    return 10 * Math.log10(e / w10 + 1e-10);
  };
  let worst = 0;
  for (let i = 0; i + w10 <= want.length; i += w10) {
    const w = db(want, i);
    if (w > -50) worst = Math.max(worst, Math.abs(db(got, i) - w));
  }
  return worst;
}

describe('RADE receiver (wasm)', () => {
  it('decodes as the reference does', () => {
    const { rx, speech, calls } = decode(true);
    expect(calls.map((c) => c.slice(0, 4))).toEqual(exp.calls.map((c) => c.slice(0, 4)));
    calls.forEach((c, i) => {
      if (c[1]) expect(Math.abs(c[4] - (exp.calls[i]?.[4] ?? NaN))).toBeLessThan(0.02);
    });
    expect(exp.callsign).toBe('K6AQ');
    expect(rx.callsign).toBe(exp.callsign);
    expect(rx.calls).toBe(exp.callsigns);
    expect(rx.outRate).toBe(48000);

    const want = f32('testdata/speech48.f32');
    expect(speech.length).toBe(want.length);
    const worst = envelope(speech, want, 48000);
    console.log(`RADE wasm: 48 kHz speech's envelope within ${worst.toFixed(2)} dB of the reference`);
    expect(worst).toBeLessThan(3);
    rx.close();
  });

  it('decodes without the bandwidth extension', () => {
    const { rx, speech } = decode(false);
    expect(rx.outRate).toBe(16000);
    expect(rx.callsign).toBe('K6AQ');
    const want = f32('testdata/speech16.f32');
    expect(speech.length).toBe(want.length);
    const worst = envelope(speech, want, 16000);
    console.log(`RADE wasm: 16 kHz speech's envelope within ${worst.toFixed(2)} dB of the reference`);
    expect(worst).toBeLessThan(3);
    rx.close();
  });

  // With HL2_BENCH=1: the cost of decoding, as a share of one core in real time (the input 20 times).
  it('costs (HL2_BENCH=1)', () => {
    if (!(import.meta.env as Record<string, string | undefined>).HL2_BENCH) return;
    for (const bwe of [true, false]) {
      const rx = new RadeRx(m);
      rx.bwe = bwe;
      const t0 = performance.now();
      for (let i = 0; i < 20; i++) for (let k = 0; k < input.length; k += 960) rx.process(input.subarray(k, k + 960));
      const secs = (performance.now() - t0) / 1000;
      const audio = (20 * input.length) / 8000;
      console.log(
        `RADE wasm${bwe ? '' : ', no bandwidth extension'}: ${audio.toFixed(1)} s in ${secs.toFixed(3)} s, ${((secs / audio) * 100).toFixed(2)} % of a core`,
      );
      rx.close();
    }
  }, 60_000);
});
