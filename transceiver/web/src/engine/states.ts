// US stations' states, for what's needed of Worked All States: nothing on the air says them, so they come from the
// logbook (an earlier QSO's STATE) and, with a QRZ.com account set, from QRZ's records through the server (kept there a
// week), one call at a time, only while somebody wants them.

import * as LB from './logbook';
import * as Q from './qrz';
import { cleanState } from './needed';
import { GAP_MS, PER_HOUR } from './gridfill';

/** What each call asked about has: '' none (no record, or no state in it). */
const known = new Map<string, string>();
const queue: string[] = [];
let busy = false;
let times: number[] = [];
const subs = new Set<() => void>();

let from: object | null = null;
let logged = new Map<string, string>();

/** A call's state, where known: the latest logged, else QRZ's; '' not known. */
export function stateOf(call: string): string {
  const { idx } = LB.useLog.getState().lookup;
  if (idx !== from) {
    from = idx;
    logged = new Map();
    idx.state?.forEach((s, i) => {
      const st = cleanState(s);
      if (st) logged.set(idx.call[i]!, st);
    });
  }
  return logged.get(call) ?? known.get(call) ?? '';
}

/** Told when one has been found. */
export function onFound(f: () => void): () => void {
  subs.add(f);
  return () => void subs.delete(f);
}

/** These calls' states wanted (the first the soonest), in place of those wanted before. */
export function want(calls: readonly string[]): void {
  queue.length = 0;
  queue.push(...calls.filter((c) => !known.has(c)).slice(0, 50));
  void run();
}

async function run(): Promise<void> {
  if (busy) return;
  busy = true;
  try {
    while (queue.length && Q.ready(Q.useQrz.getState().account)) {
      const now = Date.now();
      times = times.filter((t) => t > now - 3_600_000);
      if (times.length >= PER_HOUR) return;
      times.push(now);
      const call = queue.shift()!;
      const s = cleanState((await Q.record(call))?.record.state ?? '');
      known.set(call, s);
      if (known.size > 5000) known.delete(known.keys().next().value!);
      if (s) for (const f of [...subs]) f();
      await new Promise((r) => setTimeout(r, GAP_MS));
    }
  } finally {
    busy = false;
  }
}

/** Forget (tests). */
export function reset(): void {
  known.clear();
  queue.length = 0;
  times = [];
}
