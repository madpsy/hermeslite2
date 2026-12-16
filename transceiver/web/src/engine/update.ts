// A newer page on the server: a page keeps the code it loaded however often its connection comes back, so after the
// server is updated it would go on as it was. The server says which build of the page it serves (/api/info's "web":
// its index.html's module script, a new name for each build); this page's own is the script it was loaded by. They
// differ: the operator is told, and reloads when it suits (never by itself: a reload stops a transmission).

import { create } from 'zustand';

/** How often the server is asked, ms (and as the page comes back into view). */
export const EVERY_MS = 60_000;

/** This page's build: the module script it was loaded by ("/assets/index-BiAdzixy.js"), or null (the development
 * server's, which reloads by itself). */
export function ownBuild(doc: Pick<Document, 'querySelectorAll'> = document): string | null {
  for (const s of doc.querySelectorAll<HTMLScriptElement>('script[type="module"][src]')) {
    const src = s.getAttribute('src') ?? '';
    if (/\/assets\/index-[^/]+\.js$/.test(src)) return new URL(src, 'http://x').pathname;
  }
  return null;
}

/** The server's newer build, if it serves one this page isn't: its build, and its version ("hl2trx 0.8.3"). */
export function newer(own: string | null, info: unknown): { build: string; server: string } | null {
  if (!own || !info || typeof info !== 'object') return null;
  const { web, server } = info as { web?: unknown; server?: unknown };
  if (typeof web !== 'string' || !web) return null;
  const build = new URL(web, 'http://x').pathname;
  return build === own ? null : { build, server: typeof server === 'string' ? server : '' };
}

interface State {
  /** The newer build the server has, and its version; null: none (or not known). */
  next: { build: string; server: string } | null;
  /** The build the operator put off ("Later"): not said again until there's another. */
  later: string | null;
}

export const useUpdate = create<State>(() => ({ next: null, later: null }));

/** Ask the server now and then while the page runs. Returns the stop. */
export function watch(): () => void {
  const own = ownBuild();
  if (!own) return () => {};
  let stopped = false;
  const ask = () =>
    void fetch('/api/info', { cache: 'no-store' })
      .then((r) => (r.ok ? r.json() : null))
      .then((j: unknown) => {
        if (stopped || j === null) return;
        const n = newer(own, j);
        const cur = useUpdate.getState().next;
        if (n?.build !== cur?.build || n?.server !== cur?.server) useUpdate.setState({ next: n });
      })
      .catch(() => {
        /* (the server away: asked again later) */
      });
  const seen = () => document.visibilityState === 'visible' && ask();
  const iv = window.setInterval(ask, EVERY_MS);
  document.addEventListener('visibilitychange', seen);
  window.addEventListener('online', ask);
  ask();
  return () => {
    stopped = true;
    window.clearInterval(iv);
    document.removeEventListener('visibilitychange', seen);
    window.removeEventListener('online', ask);
  };
}
