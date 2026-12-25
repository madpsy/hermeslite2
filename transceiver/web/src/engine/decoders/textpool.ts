// A keyboard mode's receivers in a worker of their own, one for the page: made with the first decoder of its mode (its
// WebAssembly from public/, carried by the build), then a receiver by each decoder's key: its audio in, what it read
// out. What RTTY's (rttypool.ts), PSK's (pskpool.ts) and packet's (packetpool.ts) share.

export type PoolState = { state: 'idle' } | { state: 'loading' } | { state: 'ready' } | { state: 'error'; error?: string };

export class TextPool<O, M extends { type: string; key: string }> {
  private worker: Worker | null = null;
  private state: PoolState = { state: 'idle' };
  private watchers = new Set<() => void>();
  private readers = new Map<string, (m: M) => void>();
  /** Opened before the module was in: sent once it is. */
  private pending = new Map<string, { rate: number; opts: O }>();
  private reqs = 0;

  constructor(
    /** Its mode, as said ("RTTY"); its folder under public/. */
    private readonly name: string,
    private readonly dir: string,
    private readonly make: () => Worker,
  ) {}

  poolState = (): PoolState => this.state;

  onPoolState = (fn: () => void): (() => void) => {
    this.watchers.add(fn);
    return () => this.watchers.delete(fn);
  };

  private set(s: PoolState): void {
    if (this.state.state === 'error' && s.state !== 'error') return;
    this.state = s;
    for (const f of this.watchers) f();
  }

  private start(): Worker {
    const w = this.make();
    this.set({ state: 'loading' });
    w.addEventListener('message', (e: MessageEvent) => {
      const m = e.data as { type: string; key?: string; message?: string };
      if (m.type === 'ready') {
        for (const [key, p] of this.pending) w.postMessage({ type: 'open', key, rate: p.rate, opts: p.opts });
        this.pending.clear();
        this.set({ state: 'ready' });
      } else if (m.type === 'error') this.set({ state: 'error', error: m.message });
      else if (m.key !== undefined) this.readers.get(m.key)?.(m as M);
    });
    w.addEventListener('error', (e) => this.set({ state: 'error', error: e.message || `the ${this.name} receiver’s worker failed` }));
    w.postMessage({ type: 'init', base: new URL(`${import.meta.env.BASE_URL}${this.dir}/`, location.href).href });
    return w;
  }

  /** A receiver by `key` (mono audio at `rate`): what it reads to `fn`. */
  open = (key: string, rate: number, opts: O, fn: (m: M) => void): void => {
    this.worker ??= this.start();
    this.readers.set(key, fn);
    if (this.state.state === 'ready') this.worker.postMessage({ type: 'open', key, rate, opts });
    else this.pending.set(key, { rate, opts });
  };

  /** New settings (`more`: what else goes with them). */
  setOpts = (key: string, opts: O, more: Record<string, unknown> = {}): void => {
    const p = this.pending.get(key);
    if (p) p.opts = opts;
    else this.worker?.postMessage({ type: 'set', key, opts, ...more });
  };

  /** Samples (`more`: what else goes with them). */
  audio = (key: string, gen: number, x: Float32Array, more: Record<string, unknown> = {}): void => {
    if (!this.worker || this.state.state !== 'ready') return;
    const copy = x.slice();
    this.worker.postMessage({ type: 'audio', key, gen, x: copy, ...more }, [copy.buffer]);
  };

  /** Asked of a receiver (`m`), its answer the message of type 'found' to it: null if none comes in two seconds. */
  ask = (key: string, m: Record<string, unknown>): Promise<M | null> => {
    const w = this.worker;
    if (!w || this.state.state !== 'ready') return Promise.resolve(null);
    const req = ++this.reqs;
    return new Promise((resolve) => {
      const done = (a: M | null) => {
        clearTimeout(late);
        w.removeEventListener('message', on);
        resolve(a);
      };
      const on = (e: MessageEvent) => {
        const a = e.data as M & { req?: number };
        if (a.type === 'found' && a.key === key && a.req === req) done(a);
      };
      const late = setTimeout(() => done(null), 2000);
      w.addEventListener('message', on);
      w.postMessage({ ...m, key, req });
    });
  };

  close = (key: string): void => {
    this.readers.delete(key);
    this.pending.delete(key);
    this.worker?.postMessage({ type: 'drop', key });
  };
}
