// The packet worker: with a stand-in for its module (what it's given, and what it does with what comes back), and with
// the real one (public/packet/packet.wasm, made by `npm run build-packet`; without it, skipped) for the words and the
// frames made.

// @ts-expect-error (node's own: the page's tsconfig has no types for it)
import { existsSync, readFileSync } from 'node:fs';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { FromPacket } from './packetpool';
import { PACKET_DEFAULT, type PacketOpts } from './packetopts';

const WASM = new URL('../../../public/packet/packet.wasm', import.meta.url);
type Out = FromPacket | { type: 'ready' } | { type: 'error'; message: string };

/** The worker afresh, its module fetched as `bytes`. */
async function start(bytes: () => Response) {
  vi.resetModules();
  const said: Out[] = [];
  let to!: (data: unknown) => void;
  let up!: () => void;
  const ready = new Promise<void>((r) => (up = r));
  vi.stubGlobal('self', {
    addEventListener: (_: string, f: (e: { data: unknown }) => void) => (to = (data) => f({ data })),
    postMessage: (m: Out) => {
      said.push(m);
      if (m.type === 'ready' || m.type === 'error') up();
    },
  });
  vi.stubGlobal('fetch', async () => bytes());
  await import('./packetworker');
  // (before it's up: nothing, no harm)
  to({ type: 'audio', key: 'a', gen: 0, x: new Float32Array(10), utcMs: 0 });
  to({ type: 'init', base: '/packet/' });
  await ready;
  return { said, to };
}
afterEach(() => vi.unstubAllGlobals());
const opts = (o: Partial<PacketOpts> = {}): PacketOpts => ({ ...PACKET_DEFAULT, ...o });

/** A module that says what it's told to. */
function fake() {
  const memory = new WebAssembly.Memory({ initial: 2 });
  const f64 = () => new Float64Array(memory.buffer, 8, 2);
  const m = { calls: [] as unknown[][], next: '', busy: 0, points: 0, fed: [] as number[], handles: 0, freed: [] as number[] };
  const OUT = 1024;
  const IN = 65536;
  const put = (s: string) => new TextEncoder().encodeInto(s, new Uint8Array(memory.buffer, OUT, 8192)).written;
  let n = 0;
  const exports = {
    memory,
    pkt_new: (...a: number[]) => (m.calls.push(['new', ...a]), ++m.handles),
    pkt_free: (h: number) => void m.freed.push(h),
    pkt_input: (_: number, k: number) => ((n = k), IN),
    pkt_feed: () => {
      m.fed.push(n);
      const s = m.next;
      m.next = '';
      return put(s);
    },
    pkt_out: () => OUT,
    pkt_describe: () => put('the monitor says'),
    pkt_parts: () => put('{"from":"M0ABC","to":"CQ","via":[],"type":"UI","pid":240,"info":"hi"}'),
    pkt_ui: () => put('{"hex":"0011"}'),
    pkt_status: () => {
      f64().set([m.busy, m.points]);
      return 8;
    },
    pkt_points: () => (new Float32Array(memory.buffer, 256, 2).set([1.5, 0.25]), 256),
  };
  vi.stubGlobal('WebAssembly', { ...WebAssembly, instantiate: async () => ({ instance: { exports } }) });
  return m;
}

/** A frame (hex, no FCS) as AFSK 300 at 12 kHz, 200 Hz shift about `hz`, in a little noise: a second of nothing, flags,
 * the frame, a second of nothing. */
function afsk300(hex: string, hz: number): Float32Array {
  const b = hex.match(/../g)!.map((x) => parseInt(x, 16));
  let crc = 0xffff;
  for (const v of b) {
    crc ^= v;
    for (let k = 0; k < 8; k++) crc = crc & 1 ? (crc >> 1) ^ 0x8408 : crc >> 1;
  }
  crc ^= 0xffff;
  const flag = [0, 1, 1, 1, 1, 1, 1, 0];
  const bits = Array.from({ length: 20 }, () => flag).flat();
  let ones = 0;
  for (const v of [...b, crc & 255, crc >> 8])
    for (let k = 0; k < 8; k++) {
      const bit = (v >> k) & 1;
      bits.push(bit);
      ones = bit ? ones + 1 : 0;
      if (ones === 5) bits.push((ones = 0));
    }
  bits.push(...flag, ...flag);
  const x = new Float32Array(24000 + bits.length * 40);
  let seed = 1;
  for (let i = 0; i < x.length; i++) x[i] = 0.01 * ((seed = (seed * 16807) % 2147483647) / 1073741824 - 1);
  let tone = 1;
  let ph = 0;
  bits.forEach((bit, i) => {
    if (!bit) tone = -tone;
    for (let n = 0; n < 40; n++) x[12000 + i * 40 + n]! += 0.2 * Math.sin((ph += (2 * Math.PI * (hz + 100 * tone)) / 12000));
  });
  return x;
}

describe('the packet worker', () => {
  it('makes a receiver as it’s set, and afresh only for what changes what’s received', async () => {
    const m = fake();
    const { to } = await start(() => new Response(new ArrayBuffer(8)));
    to({ type: 'open', key: 'a', rate: 12000, opts: opts({ modem: 'qpsk600', hz: 1500, pairs: 2, pairHz: 40, emphasis: 'all', bitRecovery: true, fx25: 'off', il2p: 'only', il2pCrc: true, dcd: 55 }) });
    expect(m.calls).toEqual([['new', 16, 1500, 2, 40, 3, 1, 0, 3, 1, 55]]);
    const o = opts({ modem: 'qpsk600', hz: 1500, pairs: 2, pairHz: 40, emphasis: 'all', bitRecovery: true, fx25: 'off', il2p: 'only', il2pCrc: true, dcd: 55 });
    // (the TNC's own settings: not the receiver's)
    to({ type: 'set', key: 'a', gen: 1, opts: { ...o, txdelay: 500, persist: 63, level: -6, port: 2 } });
    expect(m.calls.length).toBe(1);
    to({ type: 'set', key: 'a', gen: 1, opts: { ...o, hz: 1510 } });
    expect(m.calls.at(-1)).toEqual(['new', 16, 1510, 2, 40, 3, 1, 0, 3, 1, 55]);
    expect(m.freed).toEqual([1]);
    to({ type: 'drop', key: 'a' });
    expect(m.freed).toEqual([1, 2]);
    to({ type: 'audio', key: 'a', gen: 1, x: new Float32Array(100), utcMs: 0 });
    expect(m.fed).toEqual([]);
  });

  it('a frame: its words, and when it ended by the clock its audio came with', async () => {
    const m = fake();
    const { said, to } = await start(() => new Response(new ArrayBuffer(8)));
    to({ type: 'open', key: 'a', rate: 12000, opts: opts() });
    to({ type: 'audio', key: 'a', gen: 0, x: new Float32Array(12000), utcMs: 1_000_000 });
    // (in the second block, 500 ms into it: the clock of that block, not a second after the first's)
    m.next = '[{"hex":"00ff","at":18000,"how":"+][AX25 1700","text":"x"}]';
    to({ type: 'audio', key: 'a', gen: 0, x: new Float32Array(12000), utcMs: 1_001_300 });
    expect(said.filter((x) => x.type === 'frames')).toEqual([
      { type: 'frames', key: 'a', gen: 0, frames: [{ hex: '00ff', how: '+][AX25 1700', utcMs: 1_001_800, text: 'the monitor says', parts: { from: 'M0ABC', to: 'CQ', via: [], type: 'UI', pid: 240, info: 'hi' } }] },
    ]);
    // (a long block goes in pieces the module can take)
    expect(Math.max(...m.fed)).toBe(4096);
    expect(m.fed.reduce((a, b) => a + b, 0)).toBe(24000);
  });

  it('the channel is told at once when it changes, and four times a second; a retune begins afresh', async () => {
    const m = fake();
    const { said, to } = await start(() => new Response(new ArrayBuffer(8)));
    const status = () => said.flatMap((x) => (x.type === 'status' ? [[x.gen, x.busy, [...x.points]]] : []));
    to({ type: 'open', key: 'a', rate: 12000, opts: opts({ modem: 'bpsk300' }) });
    const ms20 = (gen: number, k: number) => {
      for (let i = 0; i < k; i++) to({ type: 'audio', key: 'a', gen, x: new Float32Array(240), utcMs: 0 });
    };
    ms20(0, 50);
    expect(status().length).toBe(3); // (every 260 ms)
    m.busy = 1;
    m.points = 1;
    ms20(0, 1);
    expect(status().at(-1)).toEqual([0, true, [1.5, 0.25]]);
    const n = status().length;
    m.busy = 0;
    ms20(0, 1);
    expect(status().length).toBe(n + 1);
    expect(m.handles).toBe(1);
    ms20(1, 1);
    expect([m.handles, m.freed]).toEqual([2, [1]]);
    ms20(1, 13);
    expect(status().at(-1)![0]).toBe(1);
  });

  it('a build without the module says so', async () => {
    const { said } = await start(() => new Response('', { status: 404 }));
    expect(said).toEqual([{ type: 'error', message: 'packet.wasm: HTTP 404' }]);
  });
});

describe.skipIf(!existsSync(WASM))('its real module', () => {
  it('makes a frame, says what’s wrong with one, and puts one in words', async () => {
    const { said, to } = await start(() => new Response(readFileSync(WASM)));
    to({ type: 'open', key: 'a', rate: 12000, opts: opts() });
    const ask = (m: object) => {
      to({ key: 'a', ...m });
      return said.at(-1) as Extract<FromPacket, { type: 'found' }>;
    };
    const made = ask({ type: 'ui', req: 1, ask: 'm0abc-7\nAPRS\nWIDE1-1,WIDE2-1\n>Hello\nthere — 73' });
    expect(made).toMatchObject({ type: 'found', key: 'a', req: 1, parts: { from: 'M0ABC-7', to: 'APRS', via: ['WIDE1-1', 'WIDE2-1'], type: 'UI', pid: 0xf0, info: '>Hello\nthere — 73' } });
    // (the addresses, shifted: 28 bytes of them; a UI frame, no layer 3; the text)
    expect(made.hex!.slice(0, 12)).toBe('82a0a4a64040');
    expect(made.hex!.slice(56, 62)).toBe('03f03e');
    // (and read back, the same)
    const back = ask({ type: 'describe', req: 2, hex: made.hex });
    expect(back.parts).toEqual(made.parts);
    expect(back.text).toBe(made.text);
    for (const bad of ['\nCQ\n\nhi', 'M0ABC\nTOOLONGCALL\n\nhi', `M0ABC\nCQ\n\n${'x'.repeat(300)}`]) {
      const no = ask({ type: 'ui', req: 3, ask: bad });
      expect(no.hex, bad.slice(0, 20)).toBeUndefined();
      expect(no.error, bad.slice(0, 20)).toBeTruthy();
    }
    expect(ask({ type: 'describe', req: 4, hex: '0102' }).parts).toBeNull();
    expect(ask({ type: 'ui', key: 'gone', req: 5, ask: 'A\nB\n\nx' }).error).toBeTruthy();
  });
  // (once there's a receiver in it: a build with only its shell hears nothing)
  it('reads a frame off the air: what it says, when it ended, the channel in use the while', async (t) => {
    const { said, to } = await start(() => new Response(readFileSync(WASM)));
    to({ type: 'open', key: 'a', rate: 12000, opts: opts() });
    to({ type: 'ui', key: 'a', req: 1, ask: 'M0ABC-7\nCQ\nWIDE1-1\nHello from London' });
    const made = said.at(-1) as Extract<FromPacket, { type: 'found' }>;
    const x = afsk300(made.hex!, 1700);
    const T0 = 1_800_000_000_000;
    for (let i = 0; i < x.length; i += 240) to({ type: 'audio', key: 'a', gen: 0, x: x.slice(i, i + 240), utcMs: T0 + i / 12 });
    const got = said.flatMap((m) => (m.type === 'frames' ? m.frames : []));
    if (!got.length && !made.text) return t.skip();
    expect(got.length).toBe(1);
    expect(got[0]).toMatchObject({ hex: made.hex, parts: made.parts, text: made.text });
    // (the frame ends a second before the audio does)
    expect(Math.abs(got[0]!.utcMs - (T0 + x.length / 12 - 1000))).toBeLessThan(150);
    const busy = said.flatMap((m) => (m.type === 'status' ? [m.busy] : []));
    expect(busy[0]).toBe(false);
    expect(busy).toContain(true);
    expect(busy.at(-1)).toBe(false);
  });
  it('takes audio of every modem, and tells of the channel', async () => {
    const { said, to } = await start(() => new Response(readFileSync(WASM)));
    const { PACKET_MODEMS, packetRate } = await import('./packetopts');
    for (const m of PACKET_MODEMS) {
      to({ type: 'open', key: m.id, rate: packetRate(m.id), opts: opts({ modem: m.id }) });
      to({ type: 'audio', key: m.id, gen: 0, x: new Float32Array(packetRate(m.id)), utcMs: 0 });
      expect(said.some((x) => x.type === 'status' && x.key === m.id), m.id).toBe(true);
      to({ type: 'drop', key: m.id });
    }
  });
});
