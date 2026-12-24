// LoTW's users, as the server keeps LoTW's list: whether a call uploads to Logbook of the World, and how long since
// it last did (so how likely a confirmation is). Asked of the server in batches as calls are shown, each kept for
// the page's life (the list changes weekly), forgotten after a few hours.

import { useEffect } from 'react';
import { create } from 'zustand';

/** Each call asked about: its last upload (UTC ms), null (not a user), absent (not known yet). */
export const useLotwUsers = create<{ users: Record<string, number | null> }>(() => ({ users: {} }));

const norm = (c: string) => c.trim().toUpperCase();
const pending = new Set<string>();
/** When each call found not to be a user was asked: asked again after a while (the list may have been fetched). */
const noneAt = new Map<string, number>();
const NONE_MS = 10 * 60_000;
/** When the server was found to have no list at all: nobody is said not to be a user by it. */
let noListAt = 0;
let timer: ReturnType<typeof setTimeout> | null = null;
let since = Date.now();
const FORGET_MS = 6 * 3_600_000;

/** The calls asked about since the last batch: sent together, a moment after the first. */
export function want(call: string): void {
  const c = norm(call);
  if (c.length < 3 || c.length > 20 || !/^[A-Z0-9/]+$/.test(c)) return;
  if (Date.now() - since > FORGET_MS) {
    since = Date.now();
    useLotwUsers.setState({ users: {} });
  }
  if (Date.now() - noListAt < NONE_MS) return;
  const had = useLotwUsers.getState().users[c];
  if (pending.has(c) || typeof had === 'number' || (had === null && Date.now() - (noneAt.get(c) ?? 0) < NONE_MS)) return;
  pending.add(c);
  timer ??= setTimeout(() => void flush(), 150);
}

async function flush(): Promise<void> {
  timer = null;
  const calls = [...pending];
  pending.clear();
  if (!calls.length) return;
  try {
    const r = await fetch('/api/lotw-users', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ calls }) });
    if (!r.ok) return;
    const j = (await r.json()) as { users: Record<string, number>; info?: { count: number } };
    if (j.info?.count === 0) {
      noListAt = Date.now();
      return;
    }
    const users = { ...useLotwUsers.getState().users };
    for (const c of calls) {
      users[c] = j.users[c] ?? null;
      if (users[c] === null) noneAt.set(c, Date.now());
    }
    useLotwUsers.setState({ users });
  } catch {
    // (not known: asked again when shown again)
  }
}

/** A call's last LoTW upload (UTC ms), null if it isn't a user, undefined until known. */
export function useLotwUser(call: string): number | null | undefined {
  const c = norm(call);
  // (on every showing: one not a user asked again once a while has passed)
  useEffect(() => want(c));
  return useLotwUsers((s) => s.users[c]);
}

/** Whole days between the last upload's UTC day and today's. */
export function daysSince(lastMs: number, now: number): number {
  const day = (ms: number) => Math.floor(ms / 86_400_000);
  return Math.max(0, day(now) - day(lastMs));
}

/** How stale a user's uploads are: within a week, over a week, over a month, over a year. */
export type Staleness = 'fresh' | 'week' | 'month' | 'year';

export function staleness(lastMs: number, now: number): Staleness {
  const d = (now - lastMs) / 86_400_000;
  return d > 365 ? 'year' : d > 30 ? 'month' : d > 7 ? 'week' : 'fresh';
}

/** The mark's words: "LoTW user. Last upload was 3 days ago (2026-12-13)". */
export function title(call: string, lastMs: number, now: number): string {
  const n = daysSince(lastMs, now);
  const when = n === 0 ? 'today' : n === 1 ? 'yesterday' : `${n} days ago`;
  return `${norm(call)}: LoTW user. Last upload was ${when} (${new Date(lastMs).toISOString().slice(0, 10)})`;
}
