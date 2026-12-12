// The transcripts kept on the server (its transcripts.rs): shared by the station's sessions, as the logbooks are.

import type { Said } from './frames';

export interface Info {
  id: number;
  call: string;
  radio: string;
  freq_hz: number;
  mode: string;
  lang: string;
  from_ms: number;
  to_ms: number;
  saved_ms: number;
  count: number;
  tx_count: number;
}
export interface Page {
  rows: Info[];
  total: number;
  all: number;
}
export type Saved = Info & { lines: Said[] };
export type ToSave = Pick<Info, 'call' | 'radio' | 'freq_hz' | 'mode' | 'lang'> & { lines: Said[] };

/** A list's page. */
export const PAGE = 50;

class Gone extends Error {}

async function ask<T>(path: string, init?: RequestInit): Promise<T> {
  let r: Response;
  try {
    r = await fetch(`/api/transcripts${path}`, init);
  } catch {
    throw new Error('the server didn’t answer');
  }
  const v = (await r.json().catch(() => null)) as (T & { error?: string }) | null;
  if (r.ok && v) return v;
  const why = v?.error || (r.status === 403 ? 'sign in to use the saved transcripts' : `the server said ${r.status}`);
  throw r.status === 404 ? new Gone(why) : new Error(why);
}

const body = (t: ToSave): RequestInit => ({
  headers: { 'content-type': 'application/json' },
  body: JSON.stringify({ ...t, freq_hz: Math.round(t.freq_hz), lines: t.lines.map((l) => ({ at: Math.round(l.at), text: l.text, ...(l.tx ? { tx: true } : {}) })) }),
});

/** Keep one: in place of the one it was saved as before (`id`), unless that has been deleted since. Its id. */
export async function save(t: ToSave, id: number | null): Promise<number> {
  if (id !== null) {
    try {
      return (await ask<{ id: number }>(`/${id}`, { method: 'PUT', ...body(t) })).id;
    } catch (e) {
      if (!(e instanceof Gone)) throw e;
    }
  }
  return (await ask<{ id: number }>('', { method: 'POST', ...body(t) })).id;
}

export const list = (search = '', offset = 0): Promise<Page> => ask(`?${new URLSearchParams({ search, offset: String(offset), limit: String(PAGE) })}`);
export const get = (id: number): Promise<Saved> => ask(`/${id}`);
export const remove = (id: number): Promise<unknown> => ask(`/${id}`, { method: 'DELETE' });
