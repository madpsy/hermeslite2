// The receive audio's mute: muted is the volume at 0 (however it got there: the mute button, the slider, a control
// surface's fader), and unmuting brings back the volume last heard. That is the last volume above 0 that stayed a
// second, so a slider dragged down to 0 unmutes to where the drag began, not to the 1% it passed on the way.

import * as P from './prefs';

const SETTLE_MS = 1000;
let pending: ReturnType<typeof setTimeout> | null = null;

/** The volume changed (the store's subscription): one above 0 kept, once it has stayed a second. */
export function changed(v: number): void {
  if (pending) clearTimeout(pending);
  pending = null;
  if (v > 0) pending = setTimeout(() => ((pending = null), P.put('volumeLoud', v)), SETTLE_MS);
}

/** The volume after the mute button: 0 if it was up (that volume kept, settled or not), else the one kept. */
export function toggled(v: number): number {
  if (v > 0) {
    if (pending) clearTimeout(pending);
    pending = null;
    P.put('volumeLoud', v);
    return 0;
  }
  return P.get('volumeLoud');
}
