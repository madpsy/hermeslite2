// A steady tick for the transmit drivers, from a worker. A page that isn't showing has its timers slowed by the
// browser (to once a minute after a while), which would put a period's decision past its slot, or hold a tune-up
// carrier on; a worker's timers aren't slowed. Without workers (tests), the page's own timer.

const SRC = `let t = 0; onmessage = (e) => { clearInterval(t); t = setInterval(() => postMessage(0), e.data); };`;
const BASE_MS = 50;

let worker: Worker | null = null;
const subs = new Map<number, { every: number; last: number; f: () => void }>();
let nextId = 1;

function ensure(): boolean {
  if (worker) return true;
  if (typeof Worker === 'undefined' || typeof URL.createObjectURL !== 'function') return false;
  try {
    worker = new Worker(URL.createObjectURL(new Blob([SRC], { type: 'text/javascript' })), { name: 'tick' });
    worker.onmessage = () => {
      const now = performance.now();
      for (const s of subs.values()) {
        if (now - s.last >= s.every - BASE_MS / 2) {
          s.last = now;
          s.f();
        }
      }
    };
    worker.postMessage(BASE_MS);
    return true;
  } catch {
    worker = null;
    return false;
  }
}

/** `f` every `ms` (roughly: on a 50 ms beat), page showing or not; returns the stop. */
export function every(ms: number, f: () => void): () => void {
  if (!ensure()) {
    const h = window.setInterval(f, ms);
    return () => window.clearInterval(h);
  }
  const id = nextId++;
  subs.set(id, { every: ms, last: performance.now(), f });
  return () => subs.delete(id);
}
