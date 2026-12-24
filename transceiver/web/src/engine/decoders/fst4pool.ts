// An FST4 or FST4W decoder's worker (fst4worker.ts), its own: made when the decoder is, as what it has heard is kept in
// it. One period decoded at a time; one still waiting when a newer comes is dropped (decoding it late would only make
// it later). The long periods' take some 600 MB for a moment, so their worker ends with each, what it has heard passed
// on to the next one's.

import type { Fst4Ask, Fst4Raw } from './fst4wasm';

export class Behind extends Error {}

/** From this period on (s), a worker a decode. */
export const ONCE_S = 900;

export interface Fst4Result {
  decodes: Fst4Raw[];
  ms: number;
}
interface Job {
  ask: Fst4Ask;
  samples: Float32Array;
  resolve: (r: Fst4Result) => void;
  reject: (e: Error) => void;
}

/** Where fst4.mjs and fst4.wasm are served. */
const base = (): string => new URL(`${import.meta.env.BASE_URL}fst4/`, location.href).href;
const spawn = (): Worker => new Worker(new URL('./fst4worker.ts', import.meta.url), { type: 'module', name: 'fst4-decoder' });

export class Fst4Runner {
  private w: Worker | null = null;
  private busy: Job | null = null;
  private waiting: Job | null = null;
  private saved = '';
  private stopped = false;

  /** `told`: how its loading went: null, ready; else what failed. */
  constructor(
    private readonly told: (error: string | null) => void,
    private readonly make: () => Worker = spawn,
    private readonly at: () => string = base,
  ) {
    this.w = this.start();
  }

  private start(): Worker {
    const w = this.make();
    w.addEventListener('message', (e: MessageEvent) => {
      if (w !== this.w) return;
      const m = e.data as { type: string; message?: string; decodes?: Fst4Raw[]; ms?: number; saved?: string };
      if (m.type === 'ready') this.told(null);
      else if (m.type === 'error') this.failed(m.message ?? '');
      else if (m.type === 'result') {
        const j = this.busy;
        this.busy = null;
        this.saved = m.saved ?? '';
        if (j && j.ask.period >= ONCE_S) this.end();
        j?.resolve({ decodes: m.decodes ?? [], ms: m.ms ?? 0 });
        this.next();
      } else if (m.type === 'failed') {
        // (whatever went wrong in it, the next period has a new one)
        const j = this.busy;
        this.busy = null;
        this.end();
        j?.reject(new Error(m.message));
        this.next();
      }
    });
    w.addEventListener('error', (e) => {
      if (w === this.w) this.failed(e.message || 'the decoder worker failed');
    });
    w.postMessage({ type: 'init', base: this.at(), saved: this.saved });
    return w;
  }

  /** It didn't load, or died: what was asked of it fails; the next period tries again. */
  private failed(error: string): void {
    const js = [this.busy, this.waiting];
    this.busy = this.waiting = null;
    this.end();
    this.told(error);
    for (const j of js) j?.reject(new Error(error));
  }

  private end(): void {
    this.w?.terminate();
    this.w = null;
  }

  private next(): void {
    if (this.busy || !this.waiting || this.stopped) return;
    const j = (this.busy = this.waiting);
    this.waiting = null;
    this.w ??= this.start();
    this.w.postMessage({ type: 'decode', ask: j.ask, samples: j.samples }, [j.samples.buffer]);
  }

  /** One period decoded. Rejects with Behind when a newer one overtook it. */
  decode(ask: Fst4Ask, samples: Float32Array): Promise<Fst4Result> {
    return new Promise((resolve, reject) => {
      this.waiting?.reject(new Behind('behind'));
      this.waiting = { ask, samples, resolve, reject };
      this.next();
    });
  }

  stop(): void {
    this.stopped = true;
    this.busy = this.waiting = null;
    this.end();
  }
}
