// The PSK receivers' worker (pskpool.ts): the server tree's psk crate's receivers, built to WebAssembly
// (public/psk/psk.wasm, by scripts/build-psk.mjs), one module for the page and, per key (a receiver's decoder), the
// receiver for the signal being worked and the watch over the whole passband. Mono 12 kHz audio in; the characters
// read, locks and losses out as they happen; the state, and the passband's signals with what each has said, four times
// a second of audio. The messages: pskpool.ts's FromPsk out, and in:
//   {type: 'init', base}                             base: the URL psk.wasm is at
//   {type: 'open', key, rate, opts}                  (opts: PskOpts)
//   {type: 'set', key, opts, gen, seconds, pick?}    settings; another frequency or mode reads the last `seconds` there;
//                                                    pick: goes on from that signal of the passband's
//   {type: 'audio', key, gen, x}                     samples; gen: the reading the dial's setting began (a new one:
//                                                    everything forgotten)
//   {type: 'find', key, near, range, req}            the PSK signal nearest `near` (Hz)
//   {type: 'drop', key}

import type { FromPsk, Heard, Imd } from './pskpool';
import { PSK_MODES, type PskOpts } from './spec';

interface Exports {
  memory: WebAssembly.Memory;
  psk_new(rate: number, mode: number, hz: number, sense: number, afc: number, squelch: number): number;
  psk_free(h: number): void;
  psk_set(h: number, mode: number, hz: number, sense: number, afc: number, squelch: number, seconds: number): number;
  psk_pick(h: number, id: number, hz: number, sense: number, afc: number, squelch: number): number;
  psk_input(h: number, n: number): number;
  psk_feed(h: number, n: number): number;
  psk_events(h: number): number;
  psk_status(h: number): number;
  psk_count(h: number): number;
  psk_signals(h: number): number;
  psk_find(h: number, near: number, range: number): number;
  psk_reset(h: number): void;
}

const post = (m: FromPsk | { type: 'ready' } | { type: 'error'; message: string }) => (self as unknown as Worker).postMessage(m);
let ex: Exports | null = null;

interface Said {
  id: number;
  fresh: boolean;
  text: string;
  sure: string;
}
interface Rx {
  h: number;
  rate: number;
  opts: PskOpts;
  /** The reading, and the dial. */
  gen: number;
  dial: number;
  fed: number;
  told: number;
  said: Map<number, Said>;
}
const rxs = new Map<string, Rx>();

const args = (o: PskOpts): [number, number, number] => [o.sense === 'normal' ? 1 : o.sense === 'reverse' ? 2 : 0, o.afc ? 1 : 0, o.squelch === 'open' ? 0 : o.squelch === 'tight' ? 2 : 1];
const mode = (o: PskOpts) => Math.max(0, PSK_MODES.indexOf(o.mode));
const imd = (db: number, best: number): Imd | null => (Number.isNaN(db) ? null : { db, best: best === 1 });

/** The `n` events the module has: the receiver's sent on, the passband's kept till they're told. */
function events(key: string, r: Rx, n: number): void {
  if (n === 0) return;
  const ev = new Uint32Array(ex!.memory.buffer, ex!.psk_events(r.h), n * 4);
  let text = '';
  let sure = '';
  const flush = () => {
    if (text) post({ type: 'text', key, gen: r.gen, text, sure });
    text = sure = '';
  };
  for (let i = 0; i < n; i++) {
    const [who, k, a, b] = [ev[4 * i]!, ev[4 * i + 1]!, ev[4 * i + 2]!, ev[4 * i + 3]!];
    const c = k === 1 ? String.fromCodePoint(a) : '';
    const s = String(Math.min(9, Math.floor(b / 100)));
    if (who === 0) {
      if (k === 1) {
        text += c;
        sure += s;
      } else {
        flush();
        post({ type: 'lock', key, gen: r.gen, locked: k === 2, reverse: k === 2 && a === 1 });
      }
    } else if (k === 5) r.said.delete(who);
    else if (k === 4) r.said.set(who, { id: who, fresh: true, text: '', sure: '' });
    else if (k === 1) {
      let w = r.said.get(who);
      if (!w) r.said.set(who, (w = { id: who, fresh: false, text: '', sure: '' }));
      w.text += c;
      w.sure += s;
    }
  }
  flush();
}

function tell(key: string, r: Rx): void {
  const s = new Float64Array(ex!.memory.buffer, ex!.psk_status(r.h), 9);
  post({ type: 'status', key, gen: r.gen, state: s[0]!, hz: s[1]!, snrDb: s[2]!, reverse: s[3] === 1, quality: s[4]!, imd: imd(s[5]!, s[6]!), really: PSK_MODES[s[7]!] ?? null });
  const n = ex!.psk_count(r.h);
  const b = new Float64Array(ex!.memory.buffer, ex!.psk_signals(r.h), n * 8);
  const heard: Heard[] = [];
  for (let i = 0; i < n; i++) {
    const v = b.subarray(8 * i, 8 * i + 8);
    heard.push({ id: v[0]!, hz: v[1]!, snrDb: v[2]!, state: v[3]!, mode: PSK_MODES[v[4]!] ?? 'psk31', reverse: v[5] === 1, imd: imd(v[6]!, v[7]!) });
  }
  post({ type: 'band', key, dial: r.dial, heard, said: [...r.said.values()] });
  r.said.clear();
}

function audio(key: string, dial: number, x: Float32Array): void {
  const r = rxs.get(key);
  if (!ex || !r || !x.length) return;
  if (dial !== r.dial) {
    ex.psk_reset(r.h);
    r.dial = dial;
    // (a frequency set since is a later reading)
    r.gen = Math.max(r.gen, dial);
    r.said.clear();
  }
  for (let at = 0; at < x.length; at += 4096) {
    const part = x.subarray(at, Math.min(x.length, at + 4096));
    const ip = ex.psk_input(r.h, part.length);
    new Float32Array(ex.memory.buffer, ip, part.length).set(part);
    events(key, r, ex.psk_feed(r.h, part.length));
  }
  r.fed += x.length;
  if (r.fed - r.told >= r.rate / 4) {
    r.told = r.fed;
    tell(key, r);
  }
}

self.addEventListener('message', (e: MessageEvent) => {
  const m = e.data as { type: string; [k: string]: unknown };
  const key = String(m.key);
  if (m.type === 'init') {
    const url = `${String(m.base)}psk.wasm`;
    fetch(url)
      .then((r) => {
        if (!r.ok) throw new Error(`psk.wasm: HTTP ${r.status}`);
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
    const old = rxs.get(key);
    if (old) ex.psk_free(old.h);
    const opts = m.opts as PskOpts;
    const rate = Number(m.rate);
    rxs.set(key, { h: ex.psk_new(rate, mode(opts), opts.hz, ...args(opts)), rate, opts, gen: 0, dial: 0, fed: 0, told: 0, said: new Map() });
  } else if (m.type === 'set') {
    const r = rxs.get(key);
    if (!r) return;
    // (what the signal picked has said since it was last told, first: the conversation goes on from there)
    if (typeof m.pick === 'number') tell(key, r);
    r.opts = m.opts as PskOpts;
    r.gen = Number(m.gen);
    // (a signal gone meanwhile can't be gone on from: read there afresh)
    if (typeof m.pick === 'number' && ex.psk_pick(r.h, m.pick, r.opts.hz, ...args(r.opts))) return tell(key, r);
    events(key, r, ex.psk_set(r.h, mode(r.opts), r.opts.hz, ...args(r.opts), Number(m.seconds)));
    tell(key, r);
  } else if (m.type === 'audio') {
    audio(key, Number(m.gen), m.x as Float32Array);
  } else if (m.type === 'find') {
    const r = rxs.get(key);
    const hz = r ? ex.psk_find(r.h, Number(m.near), Number(m.range)) : NaN;
    const as = r ? new Float64Array(ex.memory.buffer, ex.psk_status(r.h), 9)[8]! : -1;
    post({ type: 'found', key, req: Number(m.req), hz, mode: PSK_MODES[as] ?? null });
  } else if (m.type === 'drop') {
    const r = rxs.get(key);
    if (r) ex.psk_free(r.h);
    rxs.delete(key);
  }
});

export {};
