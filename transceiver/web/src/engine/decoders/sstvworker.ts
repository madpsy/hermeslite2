// The SSTV receiver's worker (sstvpool.ts): the server tree's sstv crate's live receiver, built to WebAssembly
// (public/sstv/sstv.wasm, by scripts/build-sstv.mjs), one module for the page and a receiver per key (a receiver's
// decoder). Mono 12 kHz audio in; what it says, the pictures it keeps and the callsigns it hears out as they happen;
// its state four times a second of audio, with the picture coming in whenever it has grown.
//   in:  {type: 'init', base}                     base: the URL sstv.wasm is at
//        {type: 'open', key, rate}
//        {type: 'set', key, force, nr}             force: a mode's index (-1: by its header); nr: speck removal
//        {type: 'audio', key, gen, x}              samples; a new gen (a retune) starts it afresh
//        {type: 'mute', key, on}                   transmitting: not decoded (a picture coming in is kept)
//        {type: 'stop', key}                       the picture coming in kept now
//        {type: 'drop', key}
//   out: {type: 'ready', modes} | {type: 'error', message}
//        {type: 'msg', key, text}
//        {type: 'pic', key, pic, px}               a picture kept (pic: its JSON; px: RGB)
//        {type: 'call', key, call, seq}            an FSK ID (seq: the picture it belongs to, or null)
//        {type: 'status', key, s, live?}           s: the twelve numbers (sstvwasm's notes); live: RGBA of the picture shown

interface Exports {
  memory: WebAssembly.Memory;
  sstv_new(rate: number): number;
  sstv_free(h: number): void;
  sstv_input(h: number, n: number): number;
  sstv_feed(h: number, n: number): number;
  sstv_event(h: number, i: number): number;
  sstv_event_len(h: number, i: number): number;
  sstv_event_pixels(h: number, i: number): number;
  sstv_status(h: number): number;
  sstv_picture(h: number): number;
  sstv_modes(h: number): number;
  sstv_text_len(h: number): number;
  sstv_set_force(h: number, mode: number): void;
  sstv_set_nr(h: number, on: number): void;
  sstv_stop(h: number): void;
  sstv_reset(h: number): void;
  sstv_mute(h: number, on: number): void;
}

const post = (m: unknown, t: Transferable[] = []) => (self as unknown as Worker).postMessage(m, t);
const utf8 = new TextDecoder();
let ex: Exports | null = null;

interface Rx {
  h: number;
  rate: number;
  gen: number;
  fed: number;
  told: number;
  /** The picture generation last sent. */
  shown: number;
}
const rxs = new Map<string, Rx>();

function status(key: string, r: Rx): void {
  const s = Array.from(new Float64Array(ex!.memory.buffer, ex!.sstv_status(r.h), 12));
  const [g, w, h] = [s[9]!, s[10]!, s[11]!];
  if (g !== r.shown && w > 0) {
    const p = ex!.sstv_picture(r.h);
    if (p) {
      const live = new Uint8ClampedArray(ex!.memory.buffer, p, w * h * 4).slice();
      r.shown = g;
      post({ type: 'status', key, s, live }, [live.buffer]);
      return;
    }
  }
  post({ type: 'status', key, s });
}

function audio(key: string, gen: number, x: Float32Array): void {
  const r = rxs.get(key);
  if (!ex || !r || !x.length) return;
  if (gen !== r.gen) {
    // (a retune: afresh, a picture coming in kept)
    ex.sstv_reset(r.h);
    r.gen = gen;
  }
  for (let at = 0; at < x.length; at += 4096) {
    const part = x.subarray(at, Math.min(x.length, at + 4096));
    new Float32Array(ex.memory.buffer, ex.sstv_input(r.h, part.length), part.length).set(part);
    const n = ex.sstv_feed(r.h, part.length);
    for (let i = 0; i < n; i++) {
      const j = JSON.parse(utf8.decode(new Uint8Array(ex.memory.buffer, ex.sstv_event(r.h, i), ex.sstv_event_len(r.h, i)))) as { t: string; [k: string]: unknown };
      if (j.t === 'msg') post({ type: 'msg', key, text: j.text });
      else if (j.t === 'call') post({ type: 'call', key, call: j.call, seq: j.seq });
      else if (j.t === 'pic') {
        const px = new Uint8Array(ex.memory.buffer, ex.sstv_event_pixels(r.h, i), Number(j.w) * Number(j.h) * 3).slice();
        post({ type: 'pic', key, pic: j, px }, [px.buffer]);
      }
    }
  }
  r.fed += x.length;
  if (r.fed - r.told >= r.rate / 4) {
    r.told = r.fed;
    status(key, r);
  }
}

self.addEventListener('message', (e: MessageEvent) => {
  const m = e.data as { type: string; [k: string]: unknown };
  if (m.type === 'init') {
    const url = `${String(m.base)}sstv.wasm`;
    fetch(url)
      .then((r) => {
        if (!r.ok) throw new Error(`sstv.wasm: HTTP ${r.status}`);
        return r.arrayBuffer();
      })
      .then((b) => WebAssembly.instantiate(b, {}))
      .then(
        (w) => {
          ex = w.instance.exports as unknown as Exports;
          // (the modes, from a receiver made for the asking)
          const h = ex.sstv_new(12000);
          const modes: unknown = JSON.parse(utf8.decode(new Uint8Array(ex.memory.buffer, ex.sstv_modes(h), ex.sstv_text_len(h))));
          ex.sstv_free(h);
          post({ type: 'ready', modes });
        },
        (err: unknown) => post({ type: 'error', message: String((err as Error)?.message ?? err) }),
      );
    return;
  }
  if (!ex) return;
  const key = String(m.key);
  const r = rxs.get(key);
  if (m.type === 'open') {
    if (r) ex.sstv_free(r.h);
    const rate = Number(m.rate);
    rxs.set(key, { h: ex.sstv_new(rate), rate, gen: 0, fed: 0, told: 0, shown: 0 });
  } else if (!r) {
    return;
  } else if (m.type === 'set') {
    ex.sstv_set_force(r.h, Number(m.force));
    ex.sstv_set_nr(r.h, m.nr ? 1 : 0);
  } else if (m.type === 'audio') {
    audio(key, Number(m.gen), m.x as Float32Array);
  } else if (m.type === 'mute') {
    ex.sstv_mute(r.h, m.on ? 1 : 0);
  } else if (m.type === 'stop') {
    ex.sstv_stop(r.h);
  } else if (m.type === 'drop') {
    ex.sstv_free(r.h);
    rxs.delete(key);
  }
});

export {};
