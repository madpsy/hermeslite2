// Recordings: what the speaker plays (and, if asked, what the operator transmitted), compressed by the browser
// (Opus where it can), kept in the saved session on the server with when, where and how long.

import * as B from './blobs';

export interface Rec {
  id: number;
  startedMs: number;
  durationMs: number;
  mime: string;
  /** Where it was: "14.074 MHz USB" (the selected receiver at the start). */
  label: string;
  size: number;
}

/** The first container the browser records in: Opus in WebM or Ogg, else AAC in MP4 (Safari). */
export function pickMime(supported: (m: string) => boolean): string | null {
  for (const m of ['audio/webm;codecs=opus', 'audio/ogg;codecs=opus', 'audio/mp4;codecs=mp4a.40.2', 'audio/mp4', 'audio/webm']) if (supported(m)) return m;
  return null;
}

export function extension(mime: string): string {
  return mime.startsWith('audio/ogg') ? 'ogg' : mime.startsWith('audio/mp4') ? 'm4a' : 'webm';
}

/** A file name: hl2trx-20261210-0215Z-14.074MHz-USB.webm */
export function fileName(r: Pick<Rec, 'startedMs' | 'label' | 'mime'>): string {
  const d = new Date(r.startedMs);
  const p = (n: number) => String(n).padStart(2, '0');
  const when = `${d.getUTCFullYear()}${p(d.getUTCMonth() + 1)}${p(d.getUTCDate())}-${p(d.getUTCHours())}${p(d.getUTCMinutes())}Z`;
  const where = r.label.replace(/\s+MHz/, 'MHz').replace(/[^A-Za-z0-9.]+/g, '-').replace(/^-|-$/g, '');
  return `hl2trx-${when}${where ? `-${where}` : ''}.${extension(r.mime)}`;
}

/** 0:42, 12:03, 1:02:03 */
export function duration(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const ss = String(s % 60).padStart(2, '0');
  return h ? `${h}:${String(m).padStart(2, '0')}:${ss}` : `${m}:${ss}`;
}

export function size(bytes: number): string {
  return bytes >= 1e6 ? `${(bytes / 1e6).toFixed(1)} MB` : `${Math.max(1, Math.round(bytes / 1e3))} kB`;
}

/** The longest recording (it stops itself). */
export const MAX_MS = 4 * 3600_000;

// Storage: the saved session's "recordings" on the server, keyed by id, the facts as each one's description (a list
// reads no audio). Recordings this browser kept before (IndexedDB) move there the first time.

async function bringOld(): Promise<void> {
  const d = await B.oldDatabase('hl2trx-rec');
  if (!d) return;
  try {
    if (!d.objectStoreNames.contains('recs')) return B.forgetOldDatabase(d);
    const get = <T,>(store: string, key?: IDBValidKey) =>
      new Promise<T>((res, rej) => {
        const os = d.transaction(store).objectStore(store);
        const q = key === undefined ? os.getAll() : os.get(key);
        q.onsuccess = () => res(q.result as T);
        q.onerror = () => rej(q.error);
      });
    for (const r of await get<Rec[]>('recs')) {
      const blob = await get<Blob | undefined>('audio', r.id);
      if (blob) await B.put('recordings', String(r.id), r, blob);
    }
    B.forgetOldDatabase(d);
  } catch {
    d.close();
  }
}

let brought: Promise<void> | null = null;

export async function save(r: Omit<Rec, 'id'>, blob: Blob): Promise<number> {
  const id = Date.now();
  await B.put('recordings', String(id), { ...r, id } satisfies Rec, blob);
  return id;
}

export async function list(): Promise<Rec[]> {
  await (brought ??= bringOld());
  return (await B.list<Rec>('recordings'))
    .filter((b) => b.meta && typeof b.meta.startedMs === 'number')
    .map((b) => ({ ...b.meta, id: Number(b.key), size: b.bytes }))
    .sort((a, b) => b.startedMs - a.startedMs);
}

export async function audio(id: number): Promise<Blob | null> {
  const r = (await list()).find((x) => x.id === id);
  const data = await B.get('recordings', String(id));
  return data ? new Blob([data], { type: r?.mime ?? 'application/octet-stream' }) : null;
}

export async function remove(id: number): Promise<void> {
  await B.remove('recordings', String(id));
}
