// The packet receivers' worker (packetpool.ts): the server tree's packet crate's receiver, built to WebAssembly
// (public/packet/packet.wasm, by scripts/build-packet.mjs), one module for the page and a receiver per key (a
// receiver's decoder). Mono audio at the modem's rate in; the frames it reads, whether the channel is in use and a PSK
// modem's symbols out. It also puts frames in words and makes the UI frames sent. The messages: packetpool.ts's
// FromPacket out, and in:
//   {type: 'init', base}                      base: the URL packet.wasm is at
//   {type: 'open', key, rate, opts}           (opts: PacketOpts)
//   {type: 'set', key, opts, gen}             settings; one that changes what's received: a receiver afresh
//   {type: 'audio', key, gen, x, utcMs}       samples, the first at utcMs; a new gen: another frequency, afresh
//   {type: 'ui', key, ask, req}               a UI frame from "from\nto\nvia,via\ntext"
//   {type: 'describe', key, hex, req}         a frame in words
//   {type: 'drop', key}

import type { FromPacket, HeardFrame, Parts, Told } from './packetpool';
import { PACKET_EMPHASES, PACKET_FX25, PACKET_IL2P, packetNumber, packetRate, type PacketOpts } from './packetopts';

interface Exports {
  memory: WebAssembly.Memory;
  pkt_new(modem: number, hz: number, pairs: number, pairHz: number, emphasis: number, bitRecovery: number, fx25: number, il2p: number, il2pCrc: number, dcd: number): number;
  pkt_free(h: number): void;
  pkt_input(h: number, n: number): number;
  pkt_feed(h: number): number;
  pkt_describe(h: number, n: number): number;
  pkt_parts(h: number, n: number): number;
  pkt_ui(h: number, n: number): number;
  pkt_out(h: number): number;
  pkt_status(h: number): number;
  pkt_points(h: number): number;
}

const post = (m: FromPacket | { type: 'ready' } | { type: 'error'; message: string }) => (self as unknown as Worker).postMessage(m);
let ex: Exports | null = null;

interface Rx {
  h: number;
  args: Args;
  rate: number;
  gen: number;
  /** Samples given to this receiver, and by its last word. */
  fed: number;
  told: number;
  busy: boolean;
}
const rxs = new Map<string, Rx>();

type Args = Parameters<Exports['pkt_new']>;
/** What a receiver is made with (its modem's number, …): the same, nothing about what's received has changed. */
const argsOf = (o: PacketOpts): Args => [
  packetNumber(o.modem),
  o.hz,
  o.pairs,
  o.pairHz,
  PACKET_EMPHASES.indexOf(o.emphasis),
  o.bitRecovery ? 1 : 0,
  PACKET_FX25.indexOf(o.fx25),
  PACKET_IL2P.indexOf(o.il2p),
  // (0 none, 1 wrong ones dropped, 2 kept)
  o.il2pCrc ? (o.il2pKeep ? 2 : 1) : 0,
  o.dcd,
];

function make(key: string, opts: PacketOpts, gen: number): void {
  const old = rxs.get(key);
  if (old) ex!.pkt_free(old.h);
  const args = argsOf(opts);
  rxs.set(key, { h: ex!.pkt_new(...args), args, rate: packetRate(opts.modem), gen, fed: 0, told: 0, busy: false });
}

const utf8 = new TextDecoder();
// (where things are is asked first: the asking may grow the memory, and leave a view of it behind)
const said = (h: number, n: number): string => {
  const at = n ? ex!.pkt_out(h) : 0;
  return n ? utf8.decode(new Uint8Array(ex!.memory.buffer, at, n)) : '';
};
/** Bytes where the module takes a frame's (or a frame's makings); how many. */
function give(h: number, b: Uint8Array): number {
  const at = ex!.pkt_input(h, Math.ceil(b.length / 4) + 1);
  new Uint8Array(ex!.memory.buffer, at, b.length).set(b);
  return b.length;
}
const bytes = (hex: string): Uint8Array => Uint8Array.from(hex.match(/../g) ?? [], (x) => parseInt(x, 16));

function inWords(h: number, hex: string): Told {
  const b = bytes(hex);
  const text = said(h, ex!.pkt_describe(h, give(h, b)));
  const p = said(h, ex!.pkt_parts(h, give(h, b)));
  return { parts: p ? (JSON.parse(p) as Parts) : null, text };
}

function tell(key: string, r: Rx): void {
  const st = ex!.pkt_status(r.h);
  const s = new Float64Array(ex!.memory.buffer, st, 2);
  const busy = s[0] === 1;
  const n = s[1]!;
  if (busy === r.busy && r.fed - r.told < r.rate / 4) return;
  r.busy = busy;
  r.told = r.fed;
  const at = n ? ex!.pkt_points(r.h) : 0;
  post({ type: 'status', key, gen: r.gen, busy, points: n ? new Float32Array(ex!.memory.buffer, at, n * 2).slice() : new Float32Array(0) });
}

function audio(key: string, gen: number, x: Float32Array, utcMs: number): void {
  let r = rxs.get(key);
  if (!r || !x.length) return;
  if (gen !== r.gen) {
    // (another frequency: a receiver that has heard nothing)
    ex!.pkt_free(r.h);
    r = { ...r, h: ex!.pkt_new(...r.args), gen, fed: 0, told: 0, busy: false };
    rxs.set(key, r);
  }
  for (let at = 0; at < x.length; at += 4096) {
    const part = x.subarray(at, Math.min(x.length, at + 4096));
    const ip = ex!.pkt_input(r.h, part.length);
    new Float32Array(ex!.memory.buffer, ip, part.length).set(part);
    const out = said(r.h, ex!.pkt_feed(r.h));
    // (when each ended, by this block's own time: samples counted from the start would drift from it)
    const t0 = utcMs - (1000 * (r.fed - at)) / r.rate;
    r.fed += part.length;
    if (out) {
      const got = JSON.parse(out) as { hex: string; at: number; how: string }[];
      post({ type: 'frames', key, gen, frames: got.map((f): HeardFrame => ({ hex: f.hex, how: f.how, utcMs: t0 + (1000 * f.at) / r!.rate, ...inWords(r!.h, f.hex) })) });
    }
    tell(key, r);
  }
}

self.addEventListener('message', (e: MessageEvent) => {
  const m = e.data as { type: string; [k: string]: unknown };
  const key = String(m.key);
  if (m.type === 'init') {
    fetch(`${String(m.base)}packet.wasm`)
      .then((r) => {
        if (!r.ok) throw new Error(`packet.wasm: HTTP ${r.status}`);
        return r.arrayBuffer();
      })
      .then((b) => WebAssembly.instantiate(b, {}))
      .then(
        (w) => {
          ex = w.instance.exports as unknown as Exports;
          post({ type: 'ready' });
        },
        (err: unknown) => post({ type: 'error', message: String((err as Error)?.message ?? err) }),
      );
  } else if (!ex) {
    return;
  } else if (m.type === 'open') {
    make(key, m.opts as PacketOpts, 0);
  } else if (m.type === 'set') {
    const r = rxs.get(key);
    if (r && argsOf(m.opts as PacketOpts).some((v, i) => v !== r.args[i])) make(key, m.opts as PacketOpts, Number(m.gen));
  } else if (m.type === 'audio') {
    audio(key, Number(m.gen), m.x as Float32Array, Number(m.utcMs));
  } else if (m.type === 'ui' || m.type === 'describe') {
    const r = rxs.get(key);
    const req = Number(m.req);
    if (!r) return post({ type: 'found', key, req, error: 'this decoder has gone' });
    if (m.type === 'describe') return post({ type: 'found', key, req, ...inWords(r.h, String(m.hex)) });
    const a = JSON.parse(said(r.h, ex.pkt_ui(r.h, give(r.h, new TextEncoder().encode(String(m.ask))))) || '{}') as { hex?: string; error?: string };
    post({ type: 'found', key, req, ...a, ...(a.hex ? inWords(r.h, a.hex) : {}) });
  } else if (m.type === 'drop') {
    const r = rxs.get(key);
    if (r) ex.pkt_free(r.h);
    rxs.delete(key);
  }
});

export {};
