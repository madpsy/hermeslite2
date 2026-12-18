// The JTTY receiver's worker (jttypool.ts): WSJT-X's JTTY receiver (rjtty's receive context) built to WebAssembly
// (public/jtty/, fetched with the other decoders by scripts/fetch-ft.mjs), one module for the page and a decoder per
// key (a receiver's). Mono 12 kHz audio in; each message's updates out as they come (WSJT-X's: its id, tone 0, start,
// SNR, state, text). A new `gen` ends the reception (each unfinished message's last update, under the old gen) and
// starts another with its Rx frequency and tolerance: the decoder takes them when it's made.
//   in:  {type: 'init', base}                       base: the URL jtty.mjs is at
//        {type: 'open', key}
//        {type: 'audio', key, gen, f0, ftol, x}       x: Float32Array, 12 kHz
//        {type: 'drop', key}
//   out: {type: 'ready'} | {type: 'error', message}
//        {type: 'updates', key, gen, list}            list: JttyUpdate[] (jtty.d.ts)

interface JttyUpdate {
  id: number;
  freq: number;
  start: number;
  latest: number;
  snr: number;
  state: 'growing' | 'complete' | 'expired' | 'ended';
  text: string;
}
interface Decoder {
  push(x: Float32Array): JttyUpdate[];
  end(): JttyUpdate[];
  delete(): void;
}
interface JttyModule {
  JttyDecoder: new (o: { nsps: number; nfa: number; nfb: number; f0: number; ftol: number }) => Decoder;
}

/** The audio searched, Hz: tone 0 within the encoder's range, the signal's 127 Hz above it inside the passband. */
const NFA = 200;
const NFB = 3000;

const post = (m: unknown) => (self as unknown as Worker).postMessage(m);
let mod: JttyModule | null = null;

interface Rx {
  dec: Decoder | null;
  gen: number;
}
const rxs = new Map<string, Rx>();

function updates(key: string, gen: number, list: JttyUpdate[]): void {
  if (list.length) post({ type: 'updates', key, gen, list: list.map((u) => ({ id: u.id, freq: u.freq, start: u.start, latest: u.latest, snr: u.snr, state: u.state, text: u.text })) });
}

function audio(key: string, gen: number, f0: number, ftol: number, x: Float32Array): void {
  const r = rxs.get(key);
  if (!mod || !r || !x.length) return;
  if (!r.dec || gen !== r.gen) {
    if (r.dec) {
      // (the reception ends: what was unfinished, under its own gen)
      updates(key, r.gen, r.dec.end());
      r.dec.delete();
    }
    r.dec = new mod.JttyDecoder({ nsps: 384, nfa: NFA, nfb: NFB, f0, ftol });
    r.gen = gen;
  }
  updates(key, gen, r.dec.push(x));
}

self.addEventListener('message', (e: MessageEvent) => {
  const m = e.data as { type: string; [k: string]: unknown };
  if (m.type === 'init') {
    const url = `${String(m.base)}jtty.mjs`;
    import(/* @vite-ignore */ url)
      .then((x: { default: () => Promise<JttyModule> }) => x.default())
      .then(
        (j) => {
          mod = j;
          post({ type: 'ready' });
        },
        (err: unknown) => post({ type: 'error', message: String((err as Error)?.message ?? err) }),
      );
  } else if (!mod) {
    return;
  } else if (m.type === 'open') {
    const key = String(m.key);
    const old = rxs.get(key);
    old?.dec?.delete();
    rxs.set(key, { dec: null, gen: -1 });
  } else if (m.type === 'audio') {
    audio(String(m.key), Number(m.gen), Number(m.f0), Number(m.ftol), m.x as Float32Array);
  } else if (m.type === 'drop') {
    const r = rxs.get(String(m.key));
    r?.dec?.delete();
    rxs.delete(String(m.key));
  }
});

export {};
