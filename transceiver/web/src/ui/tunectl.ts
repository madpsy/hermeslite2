// Tuning a receiver from the keyboard, the wheel or a band button: the dial as last sent, so quick steps build on
// each other rather than on an echo still on its way.

import { notify, useStore } from '../store';
import { Pending } from '../engine/vfo';
import { F_MAX, stepFor, stepTo } from '../engine/tuning';

const pending = new Map<number, Pending<number>>();

/** The receiver's dial, Hz (not RIT): the latest sent for a moment, else the server's. */
export function dialOf(id: number): number {
  const server = Number(useStore.getState().receivers[id]?.params?.freqMhz ?? 0n) / 1000;
  return pending.get(id)?.get(server, performance.now()) ?? server;
}

/** Whether the receiver's dial may move; if not, says so. */
export function free(id: number): boolean {
  const st = useStore.getState();
  if (!st.locked[id]) return true;
  const ids = Object.keys(st.receivers).map(Number).sort((a, b) => a - b);
  notify(`${String.fromCharCode(65 + Math.max(0, ids.indexOf(id)))} is locked: unlock it to tune`);
  return false;
}

/** Set by the app: the panes that were showing a receiver keep it in view as it is tuned (from, to: its dial, Hz). */
export const follow: { fn: ((id: number, from: number, to: number, band: boolean) => void) | null } = { fn: null };

/** Tune the receiver's dial to `hz`. `keep`: the panes showing it follow (not for a drag or a click in a pane: it is
 * where the pointer is already); 'band': a band button's, the other panes staying on the bands they show. */
export function tuneTo(id: number, hz: number, extra: object = {}, keep: boolean | 'band' = true): void {
  const st = useStore.getState();
  if (!st.receivers[id] || !free(id)) return;
  const f = Math.max(0, Math.min(F_MAX, Math.round(hz)));
  const from = dialOf(id);
  let p = pending.get(id);
  if (!p) pending.set(id, (p = new Pending<number>()));
  p.set(f, performance.now());
  st.send({ case: 'receiverUpdate', value: { receiverId: id, params: { freqMhz: BigInt(f * 1000), ...extra } } } as never);
  if (keep && from !== f) follow.fn?.(id, from, f, keep === 'band');
}

/** To a frequency someone chose (typed, a spot, a memory): out of the radio's range it is refused and said, not
 * moved to the edge as a drag or a step is. */
export function jump(id: number, hz: number, extra: object = {}): boolean {
  if (!(hz >= 0 && hz <= F_MAX)) {
    notify(`${(hz / 1e6).toFixed(3)} MHz is out of the radio’s range (to ${F_MAX / 1e6} MHz), and no transverter covers it`);
    return false;
  }
  tuneTo(id, hz, extra);
  return true;
}

/** The step the receiver tunes by (its mode's). */
export function stepOf(id: number): number {
  const st = useStore.getState();
  return stepFor(st.steps, st.receivers[id]?.params?.mode);
}

/** `n` steps up (or down, negative) on the step's grid. */
export function tuneSteps(id: number, n: number): void {
  if (!n) return;
  tuneTo(id, stepTo(dialOf(id), Math.sign(n), stepOf(id), Math.abs(n)));
}
