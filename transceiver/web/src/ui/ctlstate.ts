// What controllers show of the page's state: the states an LED can follow (the E-Coder's list, engine/ecoder.ts
// LED_WHATS: connected, transmitting, split, VOX, ...), the meters a MIDI controller's level LEDs can show, and what
// the TM-2's display needs. Read from the store and the transmitter's panel as the page's own indicators read them.

import { useStore } from '../store';
import * as E from '../engine/ecoder';
import * as ftqso from '../engine/ftqso';
import type { MeterWhat } from '../engine/controllers';
import { useTxNow } from '../engine/smeter';
import * as txctl from './txctl';
import * as vfoctl from './vfoctl';

/** The states an LED can follow, but a device's own (Shift, a knob's second function). */
export function lit(): E.Lit {
  const st = useStore.getState();
  const t = txctl.get();
  const l = t?.lights();
  const sel = st.selectedRx;
  const p = sel !== null ? st.receivers[sel]?.params : undefined;
  return {
    connected: st.connected && st.bound !== null,
    visible: typeof document !== 'undefined' && document.visibilityState === 'visible',
    tx: !!st.tx?.keyed,
    split: vfoctl.splitOn(),
    rit: !!p?.rit?.on,
    xit: (t?.xitHz() ?? 0) !== 0,
    vox: !!l?.vox,
    tuning: !!l?.tuning,
    amp: !!l?.amp,
    fault: !!l?.fault,
    cat: (st.cat?.programs ?? 0) > 0 || (st.tci?.programs ?? 0) > 0,
    mute: sel !== null && !!st.mix[sel]?.mute,
    lock: sel !== null && !!st.locked[sel],
    recording: !!st.recording,
    ftrun: ftqso.all().some(([, q]) => q.seq.auto),
    cw: !!l?.cw,
    shift: false,
    second: [false, false, false],
  };
}

/** A meter's reading now (NaN: none): the selected receiver's level (dBm) or SNR, the forward power, the SWR. */
export function meter(what: MeterWhat): number {
  const st = useStore.getState();
  const sel = st.selectedRx;
  const tx = useTxNow.getState().st;
  switch (what) {
    case 'smeter':
      return sel !== null ? (st.signal[sel] ?? NaN) : NaN;
    case 'snr':
      return sel !== null ? (st.snr[sel]?.db ?? NaN) : NaN;
    case 'power':
      return tx?.keyed ? tx.fwdW : 0;
    case 'swr':
      return tx?.keyed && tx.swr !== undefined ? tx.swr : 1;
  }
}

/** The controls of the server's devices bound to PTT, which the server keys from (its RC-28s', TM-2s' and MIDI
 * controllers'): each device's page side offers its own. */
const pttSources = new Set<() => { control: string; toggle: boolean }[]>();
export function offerPtt(f: () => { control: string; toggle: boolean }[]): () => void {
  pttSources.add(f);
  return () => void pttSources.delete(f);
}
export function pttInputs(): { control: string; toggle: boolean }[] {
  return [...pttSources].flatMap((f) => f());
}
