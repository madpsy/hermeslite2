// How transcriptions are done and shown, for every receiver's: kept by prefs.ts ('stt'), and followed by every window.

import { useSyncExternalStore } from 'react';
import * as P from '../prefs';

export type SttPrefs = ReturnType<typeof P.get<'stt'>>;

let now: SttPrefs | null = null;
const subs = new Set<() => void>();

export const get = (): SttPrefs => (now ??= P.get('stt'));
export function set(p: Partial<SttPrefs>): void {
  now = { ...get(), ...p };
  P.put('stt', now);
  for (const f of subs) f();
}
export function subscribe(fn: () => void): () => void {
  subs.add(fn);
  return () => void subs.delete(fn);
}
export const useStt = (): SttPrefs => useSyncExternalStore(subscribe, get);
