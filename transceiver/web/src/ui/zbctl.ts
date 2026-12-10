// Zero-beat per receiver: the held reading (fed from the carrier meter) and the action that tunes onto it.

import { notify, useStore } from '../store';
import * as vfo from '../engine/vfo';
import { Hold, zeroDial } from '../engine/zerobeat';
import * as tune from './tunectl';

const holds = new Map<number, Hold>();

export function holdFor(id: number): Hold {
  let h = holds.get(id);
  if (!h) holds.set(id, (h = new Hold()));
  return h;
}

/** Feeds the receiver's carrier reading (absolute Hz, or none). */
export function feed(id: number, carrierHz: number | null, db: number, now = performance.now()): void {
  const r = useStore.getState().receivers[id];
  const rx = vfo.rxHz(r?.params);
  holdFor(id).update(carrierHz !== null && rx > 0 ? carrierHz - rx : null, db, now);
}

/** Tunes the receiver onto the signal; false if there's none to zero on. */
export function zero(id: number): boolean {
  const v = holdFor(id).get(performance.now());
  if (!v) {
    notify('Zero beat: no steady signal in the passband');
    return false;
  }
  tune.tuneTo(id, zeroDial(tune.dialOf(id), v.off));
  holdFor(id).clear();
  return true;
}
