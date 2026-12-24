// The page's state: everything it remembers (layout, receivers, profiles, memories, ...), kept on the server in the
// saved session chosen when the page loaded. The browser keeps nothing. Reads come from memory (the session's state,
// fetched before the page starts); writes go to memory at once and to the server shortly after (batched), and when
// the page closes.

const FLUSH_MS = 400;

export interface Saved {
  id: string;
  name: string;
}

class Kv {
  private map = new Map<string, string>();
  private set = new Map<string, string>();
  private del = new Set<string>();
  private timer: ReturnType<typeof setTimeout> | null = null;
  /** The saved session this page runs (null: none, nothing is sent: tests). */
  session: Saved | null = null;
  /** The last save's failure, if it failed (shown by the page). */
  error: string | null = null;
  onError: (e: string | null) => void = () => {};

  /** Start from a session's state. */
  load(session: Saved | null, data: Record<string, string>): void {
    this.session = session;
    this.map = new Map(Object.entries(data));
    this.set.clear();
    this.del.clear();
  }

  getItem(k: string): string | null {
    return this.map.get(k) ?? null;
  }

  setItem(k: string, v: string): void {
    v = String(v);
    if (this.map.get(k) === v) return;
    this.map.set(k, v);
    this.set.set(k, v);
    this.del.delete(k);
    this.later();
  }

  removeItem(k: string): void {
    if (!this.map.has(k)) return;
    this.map.delete(k);
    this.set.delete(k);
    this.del.add(k);
    this.later();
  }

  clear(): void {
    for (const k of [...this.map.keys()]) this.removeItem(k);
  }

  key(i: number): string | null {
    return [...this.map.keys()][i] ?? null;
  }

  get length(): number {
    return this.map.size;
  }

  /** Every key and value (a copy). */
  all(): Record<string, string> {
    return Object.fromEntries(this.map);
  }

  private later(): void {
    if (!this.session || this.timer !== null) return;
    this.timer = setTimeout(() => {
      this.timer = null;
      void this.flush();
    }, FLUSH_MS);
  }

  private take(): { set: Record<string, string>; del: string[] } | null {
    if (this.set.size === 0 && this.del.size === 0) return null;
    const body = { set: Object.fromEntries(this.set), del: [...this.del] };
    this.set.clear();
    this.del.clear();
    return body;
  }

  /** Send what changed. Failed: kept, and sent again with the next change. */
  async flush(keepalive = false): Promise<void> {
    const s = this.session;
    if (!s) return;
    const body = this.take();
    if (!body) return;
    try {
      const r = await fetch(`/api/sessions/${encodeURIComponent(s.id)}`, {
        method: 'PATCH',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify(body),
        keepalive,
      });
      if (!r.ok) throw new Error(((await r.json().catch(() => null)) as { error?: string } | null)?.error ?? `HTTP ${r.status}`);
      if (this.error !== null) this.onError((this.error = null));
    } catch (e) {
      // (put back what didn't go, under anything changed since)
      for (const [k, v] of Object.entries(body.set)) if (!this.set.has(k) && !this.del.has(k)) this.set.set(k, v);
      for (const k of body.del) if (!this.set.has(k)) this.del.add(k);
      this.onError((this.error = `Settings not saved: ${(e as Error).message}`));
      if (!keepalive && this.timer === null) this.timer = setTimeout(() => ((this.timer = null), void this.flush()), 5000);
    }
  }
}

export const kv = new Kv();

if (typeof window !== 'undefined' && typeof document !== 'undefined') {
  // Closing or reloading: what's left goes now.
  window.addEventListener('pagehide', () => void kv.flush(true));
  window.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'hidden') void kv.flush(true);
  });
}
