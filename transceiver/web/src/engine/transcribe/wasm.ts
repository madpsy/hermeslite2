// The speech recogniser: Whisper in the browser, as WebAssembly, ported from the receiver project's speech-to-text (its
// engines/wasm.js): the same session its desktop client runs, in a worker (worker.ts), so never on the page's own thread.
// Unlike there it has several threads of its own (web/whisper/): one is barely enough for Base with someone talking
// without a pause, and not with the page behind other windows, when a system may put it on its slow cores. That needs
// the page cross-origin isolated, which our server asks for (web.rs) and a browser grants on https or localhost; where
// it isn't, the receiver project's one-threaded build runs. Unlike there too, the models come from our own server (models.ts), and each receiver being transcribed has a
// recogniser of its own, so two can be at once.

import type { Model } from './models';

/** What goes on the module's URLs: the start of whisper-stt.wasm's SHA-256 (scripts/fetch-ft.mjs). */
export const MODULE_VERSION = '99a4bd8ae34e948b';
/** The threaded one's, the same way (web/whisper/). */
export const MT_VERSION = '7f5a82368ceb8a53';

/** The threads each recogniser has: the slow half of the cores left out, and no more than speed it up. */
export function threadsFor(win: { crossOriginIsolated?: boolean; navigator?: { hardwareConcurrency?: number } } = globalThis as never): number {
  if (!win.crossOriginIsolated) return 1;
  return Math.max(1, Math.min(4, Math.floor((win.navigator?.hardwareConcurrency ?? 2) / 2)));
}

// The smallest module with a SIMD instruction in it (one function whose body is v128.const 0, drop): an engine without
// SIMD rejects it, and without SIMD Whisper is too slow to bother with.
const SIMD_PROBE = new Uint8Array([
  0, 97, 115, 109, 1, 0, 0, 0, 1, 4, 1, 96, 0, 0, 3, 2, 1, 0, 10, 23, 1, 21, 0, 253, 12, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 26, 11,
]);

export function wasmSupported(win: { Worker?: unknown; WebAssembly?: { validate?: (b: Uint8Array<ArrayBuffer>) => boolean } } = globalThis as never): boolean {
  try {
    return typeof win.Worker === 'function' && typeof win.WebAssembly?.validate === 'function' && win.WebAssembly.validate(SIMD_PROBE);
  } catch {
    return false;
  }
}

/** The recogniser's languages, by their English names. */
export function sortLanguages(tags: unknown): string[] {
  const names = new Intl.DisplayNames(['en'], { type: 'language' });
  const name = (t: string) => {
    try {
      return names.of(t) || t;
    } catch {
      return t;
    }
  };
  const list = (Array.isArray(tags) ? tags : []).map(String).filter((t) => /^[a-z]{2,3}$/.test(t));
  return [...new Set(list)]
    .map((t) => ({ t, n: name(t) }))
    .sort((a, b) => a.n.localeCompare(b.n, 'en'))
    .map((x) => x.t);
}

export interface SttError {
  code?: string;
  message?: string;
  fatal?: boolean;
  retryable?: boolean;
}
export interface SttStart {
  lang: string;
  onResult?: (r: { text: string; final: boolean }) => void;
  onError?: (e: SttError) => void;
  onEnd?: () => void;
}
/** What the engine (host.ts) drives. */
export interface Stt {
  start(o: SttStart): Promise<void>;
  push(pcm: Int16Array): void;
  reset(): void;
  stop(): void;
}

export interface WorkerLike {
  postMessage(m: unknown, transfer: Transferable[]): void;
  terminate(): void;
  onmessage: ((e: MessageEvent) => void) | null;
  onerror: ((e: ErrorEvent) => void) | null;
}

export interface WasmDeps {
  /** A new worker (worker.ts). */
  worker: () => WorkerLike;
  /** Where the module is served (…/whisper/). */
  base: string;
  /** The model to start with, by id. */
  model: () => string;
  models: {
    ensure(id: string): Promise<{ model: Model; vad: Model }>;
    read(m: Model, onBytes?: (received: number) => void): Promise<ArrayBuffer>;
  };
  /** A model on its way from the server (null: none). */
  onLoading?: (p: { received: number; total: number } | null) => void;
  verbose?: boolean;
  /** How many threads it may have (threadsFor). */
  threads?: number;
}

export class WasmStt implements Stt {
  private worker: WorkerLike | null = null;
  private calls = new Map<number, { resolve: (v: unknown) => void; reject: (e: Error) => void }>();
  private nextCall = 1;
  /** The speech model the worker has. */
  private loaded: string | null = null;
  private vadLoaded = false;
  private epoch = 0;
  private session = 0;
  private cbs: Required<Omit<SttStart, 'lang'>> | null = null;
  /** Raised at each start and stop: a start overtaken while its model was on its way is dropped. */
  private want = 0;
  private preparing: Promise<void> | null = null;
  private closed = false;

  constructor(private readonly d: WasmDeps) {}

  private dropWorker(message: string): void {
    const w = this.worker;
    this.worker = null;
    this.loaded = null;
    this.vadLoaded = false;
    const pending = this.calls;
    this.calls = new Map();
    for (const c of pending.values()) c.reject(new Error(message));
    w?.terminate();
    const o = this.cbs;
    this.cbs = null;
    if (o) {
      o.onError({ code: 'start-failed', message, fatal: true });
      o.onEnd();
    }
  }

  private line(m: { epoch: number; line: string }): void {
    let msg: { type?: string; session?: number; text?: string; final?: boolean; code?: string; message?: string; fatal?: boolean } | null;
    try {
      msg = JSON.parse(m.line);
    } catch {
      return;
    }
    // (from before the latest start, reset or stop: worker.ts)
    if (m.epoch !== this.epoch || !this.cbs || !msg) return;
    if (msg.session !== undefined && msg.session !== this.session) return;
    if (msg.type === 'result') this.cbs.onResult({ text: String(msg.text || ''), final: !!msg.final });
    else if (msg.type === 'error') {
      const o = this.cbs;
      o.onError({ code: msg.code, message: msg.message, fatal: !!msg.fatal });
      if (msg.fatal) {
        this.cbs = null;
        o.onEnd();
      }
    }
  }

  private ensureWorker(): WorkerLike {
    if (this.worker) return this.worker;
    if (this.closed) throw new Error('closed');
    const w = this.d.worker();
    this.worker = w;
    w.onmessage = (e) => {
      if (this.worker !== w) return;
      const m = (e.data || {}) as { type?: string; id: number; ok: boolean; value: unknown; error: string; epoch: number; line: string; text: string; message: string };
      if (m.type === 'reply') {
        const c = this.calls.get(m.id);
        if (!c) return;
        this.calls.delete(m.id);
        if (m.ok) c.resolve(m.value);
        else c.reject(new Error(m.error));
      } else if (m.type === 'line') this.line(m);
      else if (m.type === 'note') console.debug('[whisper]', m.text);
      else if (m.type === 'failed') this.dropWorker(`the recogniser’s code could not be loaded: ${m.message}`);
    };
    w.onerror = (e) => {
      if (this.worker !== w) return;
      e?.preventDefault?.();
      this.dropWorker(`the recogniser stopped: ${e?.message || 'it crashed'}`);
    };
    const build = (name: string, v: string, threads: number) => ({ moduleUrl: `${this.d.base}${name}.js?v=${v}`, wasmUrl: `${this.d.base}${name}.wasm?v=${v}`, threads });
    const threads = this.d.threads ?? threadsFor();
    // (the first that loads)
    const builds = [...(threads > 1 ? [build('whisper-stt-mt', MT_VERSION, threads)] : []), build('whisper-stt', MODULE_VERSION, 1)];
    w.postMessage({ type: 'init', builds, verbose: !!this.d.verbose }, []);
    return w;
  }

  private call(op: string, extra: object = {}, transfer: Transferable[] = []): Promise<unknown> {
    return new Promise((resolve, reject) => {
      const w = this.ensureWorker();
      const id = this.nextCall++;
      this.calls.set(id, { resolve, reject });
      w.postMessage({ type: 'call', id, op, ...extra }, transfer);
    });
  }

  async languages(): Promise<string[]> {
    return sortLanguages(await this.call('languages'));
  }

  /** The models in the worker. One look at a time: a start while another's model is on its way waits for that. */
  private async prepare(): Promise<void> {
    while (this.preparing) await this.preparing.catch(() => {});
    const id = this.d.model();
    if (this.loaded === id && this.vadLoaded && this.worker) return;
    this.preparing = this.load(id).finally(() => (this.preparing = null));
    await this.preparing;
  }

  /** From the server, which downloads them if it hasn't. */
  private async load(id: string): Promise<void> {
    const { model, vad } = await this.d.models.ensure(id);
    const told = this.d.onLoading ?? (() => {});
    try {
      const needVad = !this.vadLoaded || !this.worker;
      const total = model.size + (needVad ? vad.size : 0);
      const extra: { vad?: ArrayBuffer; model?: ArrayBuffer } = {};
      told({ received: 0, total });
      if (needVad) extra.vad = await this.d.models.read(vad);
      const before = needVad ? vad.size : 0;
      extra.model = await this.d.models.read(model, (n) => told({ received: before + n, total }));
      await this.call('load', extra, [...(extra.vad ? [extra.vad] : []), extra.model]);
    } finally {
      told(null);
    }
    this.vadLoaded = true;
    this.loaded = id;
  }

  async start({ lang, onResult, onError, onEnd }: SttStart): Promise<void> {
    // (a session running is replaced)
    this.cbs = null;
    const n = ++this.want;
    await this.prepare();
    if (n !== this.want) throw new Error('stopped');
    this.epoch += 1;
    this.session += 1;
    const quiet = () => {};
    this.cbs = { onResult: onResult ?? quiet, onError: onError ?? quiet, onEnd: onEnd ?? quiet };
    this.ensureWorker().postMessage({ type: 'start', epoch: this.epoch, json: JSON.stringify({ lang: String(lang || ''), session: this.session }) }, []);
  }

  push(pcm: Int16Array): void {
    if (!this.cbs || !this.worker || !pcm.length) return;
    this.worker.postMessage({ type: 'audio', epoch: this.epoch, pcm }, [pcm.buffer as ArrayBuffer]);
  }

  reset(): void {
    if (!this.worker) return;
    this.epoch += 1;
    this.worker.postMessage({ type: 'reset', epoch: this.epoch }, []);
  }

  stop(): void {
    this.cbs = null;
    this.want += 1;
    if (!this.worker) return;
    this.epoch += 1;
    this.worker.postMessage({ type: 'stop', epoch: this.epoch }, []);
  }

  /** Done with: the worker, and the model's memory, gone. */
  close(): void {
    this.cbs = null;
    this.want += 1;
    this.closed = true;
    this.dropWorker('closed');
  }
}
