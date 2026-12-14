// Gateware updates: the newest release's images (the server downloads one and checks it against the release's
// SHA256SUMS) or a file of the user's, flashed by the server while it leaves that radio alone.

export type FwImage = { name: string; size: number; about: string; recommended: boolean; version: string | null };
export type FwRelease = { tag: string; published: string; url: string; images: FwImage[]; app: string };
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
export type FwList = { repo: string; app: string; release: FwRelease | null; error: string | null; job: FwJob | null };

async function api<T>(path: string, init?: RequestInit): Promise<T> {
  const r = await fetch(path, { cache: 'no-store', ...init });
  const j = (await r.json().catch(() => ({}))) as T & { error?: string };
  if (!r.ok) throw new Error(j.error ?? `the server said ${r.status}`);
  return j;
}

let shared: Promise<FwList> | null = null;
/** The newest release's list: fetched once per page (the server keeps it 10 minutes too); `refresh` asks GitHub again. */
export const list = (refresh = false): Promise<FwList> => {
  if (refresh || !shared) {
    shared = api<FwList>(`/api/firmware${refresh ? '?refresh=true' : ''}`);
    shared.catch(() => (shared = null));
  }
  return shared;
};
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

/** Dotted numbers compared part by part ("74.202" > "74.201", "0.10.0" > "0.9.3"); null when either isn't one. */
export function compareVersions(a: string, b: string): number | null {
  const pa = a.trim().replace(/^v/, '').split('.');
  const pb = b.trim().replace(/^v/, '').split('.');
  if (![...pa, ...pb].every((x) => /^\d+$/.test(x))) return null;
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const d = Number(pa[i] ?? 0) - Number(pb[i] ?? 0);
    if (d !== 0) return Math.sign(d);
  }
  return 0;
}

export type Standing = 'behind' | 'current' | 'ahead';
export const standing = (have: string, newest: string): Standing | null => {
  const c = compareVersions(have, newest);
  return c === null ? null : c < 0 ? 'behind' : c > 0 ? 'ahead' : 'current';
};

/** The gateware version of the newest release's transmit image (the one hl2trx needs), when the release says it. */
export const newestGateware = (rel: FwRelease | null | undefined): string | null => rel?.images.find((i) => i.recommended)?.version ?? null;

/** A radio's gateware against the newest release's transmit image. Only a radio whose gateware transmits (capability
 *  bit 1, set even when it's marked receive only) is compared: one on another image needs that image, whatever its
 *  number. */
export function gatewareStanding(r: { gateware: string; capabilities: number }, rel: FwRelease | null | undefined): { newest: string; standing: Standing } | null {
  const newest = newestGateware(rel);
  if (!newest || !r.gateware || !(r.capabilities & 2)) return null;
  const st = standing(r.gateware, newest);
  return st ? { newest, standing: st } : null;
}
