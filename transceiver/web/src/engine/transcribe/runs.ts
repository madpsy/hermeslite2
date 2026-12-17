// The transcriptions in this page: one per receiver that has one (the store's `transcribe`), in the main window
// whether or not their windows are open.

import type { SttSpec } from './spec';
import * as settings from './settings';
import { Transcriber, type TranscriberEnv } from './transcriber';

const live = new Map<number, Transcriber>();
const watchers = new Set<() => void>();
const ducks = new Set<number>();
const duckers = new Set<() => void>();

export const of = (rx: number): Transcriber | undefined => live.get(rx);
/** Every one, by receiver. */
export const all = (): [number, Transcriber][] => [...live];

export function onChange(fn: () => void): () => void {
  watchers.add(fn);
  return () => void watchers.delete(fn);
}

/** The receivers silenced while their lines are read out. */
export const ducked = (): ReadonlySet<number> => ducks;
export function onDuck(fn: () => void): () => void {
  duckers.add(fn);
  return () => void duckers.delete(fn);
}

settings.subscribe(() => {
  transmits();
  if (!settings.get().speak) for (const t of live.values()) t.hush();
});

/** In line with the store's. */
export function sync(specs: Record<number, SttSpec>, env: (rx: number) => Omit<TranscriberEnv, 'duck'>): void {
  let changed = false;
  for (const [rx, t] of live) {
    if (specs[rx]) continue;
    live.delete(rx);
    t.close();
    changed = true;
  }
  for (const [k, spec] of Object.entries(specs)) {
    const rx = Number(k);
    let t = live.get(rx);
    if (!t) {
      t = new Transcriber(rx, {
        ...env(rx),
        duck: (on) => {
          if (on === ducks.has(rx)) return;
          if (on) ducks.add(rx);
          else ducks.delete(rx);
          for (const f of duckers) f();
        },
      });
      live.set(rx, t);
      changed = true;
    }
    t.setLang(spec.lang);
    if (spec.on) t.start();
    else t.stop();
  }
  transmits();
  if (changed) for (const f of watchers) f();
}

let mine: (rx: number) => boolean = () => false;
/** Which receiver the operator's transmissions are made on: with them asked for, they're written down with what it
 * hears. */
export function transmits(is = mine): void {
  mine = is;
  const want = settings.get().tx;
  for (const [rx, t] of live) t.setTx(want && mine(rx));
}

/** The receivers' dials, as they are now. */
export function tuned(dial: (rx: number) => number): void {
  for (const [rx, t] of live) t.tuned(dial(rx));
}
