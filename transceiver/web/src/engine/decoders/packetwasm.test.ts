// The packet receiver as built for the page (public/packet/packet.wasm, made by `npm run build-packet`; without it,
// skipped): a frame of each modem from the original's transmitter comes out at the block the original has it at. The
// port itself is tested in server/crates/packet; this is that WebAssembly gives the same.

// @ts-expect-error (node's own: the page's tsconfig has no types for it)
import { existsSync, readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';

const WASM = new URL('../../../public/packet/packet.wasm', import.meta.url);
const DATA = new URL('../../../../server/crates/packet/tests/data/', import.meta.url);

interface Case { modem: number; pairs?: number; emphasis?: number; fx25?: number; il2p?: number; crc?: number; samples: number; at: number; hex: string }
interface Exports {
  memory: WebAssembly.Memory;
  pkt_new(modem: number, hz: number, pairs: number, pairHz: number, emphasis: number, recovery: number, fx25: number, il2p: number, crc: number, dcd: number): number;
  pkt_free(h: number): void;
  pkt_input(h: number, n: number): number;
  pkt_feed(h: number): number;
  pkt_out(h: number): number;
  pkt_status(h: number): number;
  pkt_points(h: number): number;
}
type Got = { at: number; hex: string; how: string };

const cases = JSON.parse(readFileSync(new URL('audio.json', DATA), 'utf8')) as Case[];
const audio = new Int8Array(readFileSync(new URL('audio.bin', DATA)));

describe.skipIf(!existsSync(WASM))('the packet module', () => {
  const load = async () => (await WebAssembly.instantiate(readFileSync(WASM), {})).instance.exports as unknown as Exports;

  /** All of it in, `size` samples at a time. */
  function run(m: Exports, c: Case, x: Int8Array, size: number) {
    const h = m.pkt_new(c.modem, 1700, c.pairs ?? 0, 30, c.emphasis ?? 0, 0, c.fx25 ?? 1, c.il2p ?? 0, c.crc ?? 0, 40);
    const got: Got[] = [];
    let busy = 0;
    let points = 0;
    for (let i = 0; i < x.length; i += size) {
      const part = x.subarray(i, i + size);
      new Float32Array(m.memory.buffer, m.pkt_input(h, part.length), part.length).set(Float32Array.from(part, (v) => v / 128));
      const n = m.pkt_feed(h);
      if (n) got.push(...(JSON.parse(new TextDecoder().decode(new Uint8Array(m.memory.buffer, m.pkt_out(h), n))) as Got[]));
      const [b, k] = new Float64Array(m.memory.buffer, m.pkt_status(h), 2);
      busy += b!;
      points += k!;
      expect(new Float32Array(m.memory.buffer, m.pkt_points(h), k! * 2).every(Number.isFinite)).toBe(true);
    }
    m.pkt_free(h);
    return { got, busy, points };
  }

  it('every modem as the original', async () => {
    const m = await load();
    let from = 0;
    for (const c of cases) {
      const x = audio.subarray(from, (from += c.samples));
      const { got, busy, points } = run(m, c, x, 512);
      expect(got.map((g) => [c.modem, g.at, g.hex])).toEqual([[c.modem, c.at, c.hex]]);
      expect(busy).toBeGreaterThan(0);
      // (the symbols are for the PSK modems)
      expect(points > 0).toBe(c.modem > 3);
      expect(run(m, c, x, 1000).got).toEqual(got);
    }
    expect(from).toBe(audio.length);
  });

  it('its memory stays as it is', async () => {
    const m = await load();
    const x = audio.subarray(0, cases[0]!.samples);
    run(m, cases[0]!, x, 512);
    const before = m.memory.buffer.byteLength;
    for (let i = 0; i < 30; i++) run(m, cases[0]!, x, 512);
    expect(m.memory.buffer.byteLength).toBe(before);
  });
});
