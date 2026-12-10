// The transverter in use (chosen on the band row, kept in this browser) and the conversions the page needs.

import { useStore } from '../store';
import * as X from '../engine/xvtr';

export function list(): X.Xvtr[] {
  const st = useStore.getState();
  const r = st.radios.find((x) => x.radioId === st.bound);
  return (r?.transverters ?? []).map((t) => ({ ...t }));
}

/** What to show for an HL2 frequency. */
export function shown(hz: number): number {
  return X.shown(list(), useStore.getState().xvtr, hz);
}

/** The offset that applies at an HL2 frequency (0: none). */
export function offsetAt(hz: number): number {
  return shown(hz) - hz;
}

/** An RF frequency (typed, CAT, a spot) as the HL2 frequency; the transverter it needs is put in use. */
export function toIf(rfHz: number): number {
  const st = useStore.getState();
  const xs = list();
  const r = X.toIf(xs, st.xvtr, rfHz);
  // (to a transverter's RF: it's put in use; to anywhere else: none is)
  if (r.xvtr !== st.xvtr && (r.xvtr || r.hz <= 38.4e6)) use(r.xvtr);
  return r.hz;
}

export function use(name: string): void {
  if (useStore.getState().xvtr === name) return;
  useStore.setState({ xvtr: name });
}

/** Where a spot (RF) belongs on the HL2's frequencies: a transverter's in use, its RF to the IF; HF spots that would
 * fall in its IF window aren't there (that window shows the transverter's band). Null: not shown. */
export function spotAt(rfHz: number): number | null {
  const st = useStore.getState();
  const x = list().find((t) => t.name === st.xvtr);
  if (!x) return rfHz;
  if (rfHz >= x.rfHz && rfHz <= x.rfHz + x.widthHz) return rfHz - (x.rfHz - x.ifHz);
  if (rfHz >= x.ifHz && rfHz <= x.ifHz + x.widthHz) return null;
  return rfHz;
}
