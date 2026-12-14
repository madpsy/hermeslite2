// A saved session's larger things on the server (voice keyer messages, recordings): bytes, with the page's own
// description of each. The browser keeps nothing.

import { kv } from './kv';

export interface BlobInfo<M> {
  key: string;
  meta: M;
  bytes: number;
}

const base = (store: string): string => {
  const s = kv.session;
  if (!s) throw new Error('no session');
  return `/api/sessions/${encodeURIComponent(s.id)}/blobs/${encodeURIComponent(store)}`;
};

async function ok(r: Response): Promise<Response> {
  if (!r.ok) throw new Error(((await r.json().catch(() => null)) as { error?: string } | null)?.error ?? `the server said ${r.status}`);
  return r;
}

export async function list<M>(store: string): Promise<BlobInfo<M>[]> {
  return (await (await ok(await fetch(base(store), { cache: 'no-store' }))).json()) as BlobInfo<M>[];
}

export async function get(store: string, key: string): Promise<ArrayBuffer | null> {
  const r = await fetch(`${base(store)}/${encodeURIComponent(key)}`, { cache: 'no-store' });
  if (r.status === 404) return null;
  return (await ok(r)).arrayBuffer();
}

export async function put(store: string, key: string, meta: unknown, data: BodyInit): Promise<void> {
  await ok(await fetch(`${base(store)}/${encodeURIComponent(key)}?meta=${encodeURIComponent(JSON.stringify(meta))}`, { method: 'PUT', body: data }));
}

export async function remove(store: string, key: string): Promise<void> {
  const r = await fetch(`${base(store)}/${encodeURIComponent(key)}`, { method: 'DELETE' });
  if (r.status !== 404) await ok(r);
}

/** An IndexedDB database this browser kept before the server kept everything, if it's there (never made by asking). */
export async function oldDatabase(name: string): Promise<IDBDatabase | null> {
  if (typeof indexedDB === 'undefined' || !indexedDB.databases) return null;
  try {
    if (!(await indexedDB.databases()).some((d) => d.name === name)) return null;
    return await new Promise((res, rej) => {
      const r = indexedDB.open(name);
      r.onsuccess = () => res(r.result);
      r.onerror = () => rej(r.error);
    });
  } catch {
    return null;
  }
}

export function forgetOldDatabase(d: IDBDatabase): void {
  const name = d.name;
  d.close();
  indexedDB.deleteDatabase(name);
}
