// The speech models, which the server keeps (server whisper.rs): Base (60 MB, the more accurate) and Tiny (32 MB, for
// a slower computer). The server downloads one the first time it's asked for, and has it from then on, so no page
// fetches anything from the internet, and after that first time neither does the server.

export interface Model {
  id: string;
  label: string;
  size: number;
  installed: boolean;
  url: string;
}
export interface Job {
  id: string;
  received: number;
  total: number;
}
export interface Status {
  models: Model[];
  vad: Model | null;
  job: Job | null;
  error: string | null;
  dir: string;
}

const EMPTY: Status = { models: [], vad: null, job: null, error: null, dir: '' };
/** How often a download is looked at, ms. */
const POLL_MS = 400;

type Fetch = (url: string, init?: RequestInit) => Promise<Response>;

function said(message: string, code?: string): Error & { code?: string } {
  return Object.assign(new Error(message), code ? { code } : {});
}

export class Models {
  private st: Status = EMPTY;
  private readonly subs = new Set<() => void>();

  constructor(
    private readonly fetch: Fetch = (u, i) => globalThis.fetch(u, i),
    private readonly wait: (ms: number) => Promise<void> = (ms) => new Promise((r) => setTimeout(r, ms)),
  ) {}

  readonly get = (): Status => this.st;
  readonly subscribe = (fn: () => void): (() => void) => {
    this.subs.add(fn);
    return () => this.subs.delete(fn);
  };

  private put(s: Status): Status {
    this.st = s;
    for (const f of this.subs) f();
    return s;
  }

  private async ask(path: string, body?: object): Promise<Status> {
    let r: Response;
    try {
      r = await this.fetch(path, body ? { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) } : { cache: 'no-store' });
    } catch {
      throw said('The server can’t be reached.');
    }
    const v = (await r.json().catch(() => null)) as (Status & { error?: string }) | null;
    if (!r.ok || !v) throw said(v?.error || `The server answered HTTP ${r.status}.`);
    return this.put(v);
  }

  refresh(): Promise<Status> {
    return this.ask('/api/whisper');
  }

  /** The model and the voice-activity one, on the server: downloaded to it now if they aren't (this waits). */
  async ensure(id: string): Promise<{ model: Model; vad: Model }> {
    let s = await this.refresh();
    const have = () => {
      const model = s.models.find((m) => m.id === id);
      if (!model) throw said(`There is no speech model called ${id}.`);
      return model.installed && s.vad?.installed ? { model, vad: s.vad } : null;
    };
    let got = have();
    if (got) return got;
    s = await this.ask('/api/whisper/download', { id });
    for (;;) {
      got = have();
      if (got) return got;
      if (s.error) throw said(s.error);
      if (s.job?.id !== id) throw said('The speech model’s download was cancelled.', 'cancelled');
      await this.wait(POLL_MS);
      s = await this.refresh();
    }
  }

  /** The server's download stopped, for every page waiting on it. */
  async cancel(): Promise<void> {
    await this.ask('/api/whisper/cancel', {}).catch(() => {});
  }

  /** A model's bytes, from the server (the browser keeps them too), `onBytes` told as they come. */
  async read(m: Model, onBytes: (received: number) => void = () => {}): Promise<ArrayBuffer> {
    let r: Response;
    try {
      r = await this.fetch(m.url);
    } catch {
      throw said('The speech model couldn’t be read from the server.');
    }
    if (!r.ok) throw said(`The speech model couldn’t be read from the server (HTTP ${r.status}).`);
    const out = new Uint8Array(m.size);
    let got = 0;
    const take = (v: Uint8Array) => {
      if (got + v.length <= m.size) out.set(v, got);
      got += v.length;
      onBytes(got);
    };
    const reader = r.body?.getReader();
    if (reader) {
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        take(value);
      }
    } else take(new Uint8Array(await r.arrayBuffer()));
    if (got !== m.size) throw said(`The speech model came from the server ${got < m.size ? 'cut short' : 'too long'} (${got} of ${m.size} bytes).`);
    return out.buffer;
  }
}

/** The page's. */
export const models = new Models();
