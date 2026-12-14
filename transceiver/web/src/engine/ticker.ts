// A steady tick for the transmit drivers, from a worker. A page that isn't showing has its timers slowed by the
// browser (to once a minute after a while), which would put a period's decision past its slot, or hold a tune-up
// carrier on; a worker's timers aren't slowed. The main window isn't showing, and still transmits, while one of its
// own windows is (engine/windows.ts). Without workers (tests), the page's own timer.

const SRC = `let t = 0; onmessage = (e) => { const d = e.data; if (typeof d === 'number') { clearInterval(t); t = setInterval(() => postMessage(0), d); } else setTimeout(() => postMessage(d.id), d.ms); };`;
/** The beat, ms: as fast as the fastest asks, no faster than 10. */
const BASE_MS = 50;
const MIN_MS = 10;

let worker: Worker | null = null;
let base = BASE_MS;
const subs = new Map<number, { every: number; last: number; f: () => void }>();
const once = new Map<number, () => void>();
let nextId = 1;

function ensure(): boolean {
  if (worker) return true;
  if (typeof Worker === 'undefined' || typeof URL.createObjectURL !== 'function') return false;
  try {
    worker = new Worker(URL.createObjectURL(new Blob([SRC], { type: 'text/javascript' })), { name: 'tick' });
    worker.onmessage = (e: MessageEvent<number>) => {
      if (e.data) {
        const f = once.get(e.data);
        once.delete(e.data);
        f?.();
        return;
      }
      const now = performance.now();
      for (const s of [...subs.values()]) {
        if (now - s.last >= s.every - base / 2) {
          s.last = now;
          s.f();
        }
      }
    };
    worker.postMessage(base);
    return true;
  } catch {
    worker = null;
    return false;
  }
}

function rebase(): void {
  const b = Math.max(MIN_MS, Math.min(BASE_MS, ...[...subs.values()].map((s) => s.every)));
  if (b === base) return;
  base = b;
  worker?.postMessage(base);
}

/** `f` every `ms` (roughly: on a 50 ms beat, or faster if `ms` is), page showing or not; returns the stop. */
export function every(ms: number, f: () => void): () => void {
  if (!ensure()) {
    const h = setInterval(f, ms);
    return () => clearInterval(h);
  }
  const id = nextId++;
  subs.set(id, { every: ms, last: performance.now(), f });
  rebase();
  return () => {
    subs.delete(id);
    rebase();
  };
}

/** `f` once, in `ms`, page showing or not; returns its cancelling. */
export function after(ms: number, f: () => void): () => void {
  if ((typeof document !== 'undefined' && document.visibilityState === 'visible') || !ensure()) {
    const h = setTimeout(f, ms);
    return () => clearTimeout(h);
  }
  const id = nextId++;
  once.set(id, f);
  worker!.postMessage({ id, ms });
  return () => once.delete(id);
}
