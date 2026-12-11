// Gateware updates: the newest release's images (the server downloads one and checks it against the release's
// SHA256SUMS) or a file of the user's, flashed by the server while it leaves that radio alone.

export type FwImage = { name: string; size: number; about: string; recommended: boolean };
export type FwRelease = { tag: string; published: string; url: string; images: FwImage[] };
export type FwJob = {
  radio: number;
  radio_name: string;
  image: string;
  source: string;
  stage: 'download' | 'check' | 'erase' | 'program' | 'restart' | 'done' | 'failed';
  done: number;
  total: number;
  warnings: string[];
  error: string | null;
  touched: boolean;
  before: string | null;
  after: string | null;
  moved_to: string | null;
  sha256: string | null;
  started_ms: number;
  ended_ms: number | null;
};
export type FwList = { repo: string; release: FwRelease | null; error: string | null; job: FwJob | null };

async function api<T>(path: string, init?: RequestInit): Promise<T> {
  const r = await fetch(path, { cache: 'no-store', ...init });
  const j = (await r.json().catch(() => ({}))) as T & { error?: string };
  if (!r.ok) throw new Error(j.error ?? `the server said ${r.status}`);
  return j;
}

export const list = (refresh = false) => api<FwList>(`/api/firmware${refresh ? '?refresh=true' : ''}`);
export const job = () => api<{ job: FwJob | null }>('/api/firmware/job').then((j) => j.job);
export const flashRelease = (radio: number, tag: string, image: string) =>
  api<{ job: FwJob }>('/api/firmware/flash', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ radio, tag, image }) }).then((j) => j.job);
export const flashFile = async (radio: number, file: File) =>
  api<{ job: FwJob }>(`/api/firmware/flash-file?radio=${radio}&name=${encodeURIComponent(file.name)}`, { method: 'POST', body: await file.arrayBuffer() }).then((j) => j.job);

export const running = (j: FwJob | null | undefined): boolean => !!j && j.ended_ms === null;

/** Where an update has got to, in words. */
export function stageText(j: FwJob): string {
  switch (j.stage) {
    case 'download':
      return `Downloading ${j.image} and checking it against the release’s SHA256SUMS…`;
    case 'check':
      return 'Checking the radio and the image…';
    case 'erase':
      return 'Erasing the radio’s update area (several seconds)…';
    case 'program':
      return `Writing the gateware: ${percent(j)} %`;
    case 'restart':
      return 'Waiting for the radio to restart with its new gateware…';
    case 'done':
      return `Done: ${j.radio_name} has gateware ${j.after ?? '?'}${j.before ? ` (was ${j.before})` : ''}${j.moved_to ? `, now at ${j.moved_to}` : ''}.`;
    case 'failed':
      return j.error ?? 'It failed.';
  }
}

/** How far through the whole update, 0–100 (the writing is most of it). */
export function percent(j: FwJob): number {
  if (j.stage === 'done') return 100;
  if (j.stage === 'program') return j.total ? Math.floor((100 * j.done) / j.total) : 0;
  return 0;
}

export function overall(j: FwJob): number {
  const at = { download: 2, check: 5, erase: 10, program: 15, restart: 90, done: 100, failed: 0 }[j.stage];
  return j.stage === 'program' ? 15 + Math.round(0.75 * percent(j)) : at;
}

/** A radio hl2trx can't use until it has the transmit gateware (stock or receive-only gateware: the server says so
 *  in its reason; a radio only marked receive only is fine as it is). */
export function needsGateware(r: { engineReason: string }): boolean {
  return /flash the transmit gateware/.test(r.engineReason);
}
