// Locators looked up for stations heard without one (a CQ without a grid, a station only heard in reports): so the
// candidates and the hunt know their square (new on the band or not) and their distance. Through the server's lookup
// (its records kept a week: a call is asked for once), only with an account at a lookup service, one call at a time, each call
// once a page, at most PER_HOUR an hour. What's found goes in grids.ts, as if heard.

import * as grids from './grids';
import * as Q from './qrz';

/** A lookup this often at most. */
export const GAP_MS = 1500;
export const PER_HOUR = 300;

const tried = new Set<string>();
const queue: string[] = [];
let busy = false;
let accountAsked = false;
let times: number[] = [];

/** Whether a call wants its locator looked up: none heard, not tried this page. */
const wants = (call: string) => !!call && !grids.gridOf(call) && !tried.has(call);

/** These calls' locators wanted (those without one, not tried yet). */
export function want(calls: string[]): void {
  for (const c of calls) {
    const call = c.replace(/[<>]/g, '').toUpperCase();
    if (wants(call) && !queue.includes(call)) queue.push(call);
  }
  // (the newest wanted first; an old backlog not kept)
  if (queue.length > 50) queue.splice(0, queue.length - 50);
  void run();
}

async function run(): Promise<void> {
  if (busy) return;
  busy = true;
  try {
    if (!Q.useQrz.getState().account && !accountAsked) {
      accountAsked = true;
      await Q.loadAccount();
    }
    if (!Q.signedIn(Q.useQrz.getState().account)) {
      queue.length = 0;
      return;
    }
    while (queue.length) {
      const now = Date.now();
      times = times.filter((t) => t > now - 3_600_000);
      if (times.length >= PER_HOUR) {
        queue.length = 0;
        return;
      }
      const call = queue.pop()!;
      if (!wants(call)) continue;
      tried.add(call);
      times.push(now);
      const r = await Q.record(call);
      const g = r?.record.grid ?? '';
      if (g) grids.learn(call, g);
      await new Promise((res) => setTimeout(res, GAP_MS));
    }
  } finally {
    busy = false;
  }
}

/** Forget (tests). */
export function reset(): void {
  tried.clear();
  queue.length = 0;
  times = [];
  accountAsked = false;
}
