// The VFO pair's operations, for the strip's buttons and the keyboard alike.

import * as P from '../engine/prefs';
import { create } from '@bufbuild/protobuf';
import { useStore } from '../store';
import * as V from '../engine/vfos';
import { notify } from '../store';
import { ReceiverParamsSchema } from '../wire/gen/control_pb';
import { codecSub } from './Receiver';
import * as tune from './tunectl';

const ids = () => Object.keys(useStore.getState().receivers).map(Number);
const tuning = (id: number) => V.tuningOf(useStore.getState().receivers[id]?.params as V.Tuning | undefined);
const put = (id: number, t: V.Tuning) =>
  useStore.getState().send({ case: 'receiverUpdate', value: { receiverId: id, params: create(ReceiverParamsSchema, t as never) } } as never);

/** A second receiver (B), tuned as the selected one: clientRef 4. */
export function makeB(): void {
  const st = useStore.getState();
  if (st.selectedRx === null || !st.receivers[st.selectedRx]) return;
  const t = V.sameAs(tuning(st.selectedRx));
  st.send({ case: 'receiverCreate', value: { clientRef: 4n, params: t, audio: codecSub(st.codec) } } as never);
}

export function swap(): boolean {
  const sel = useStore.getState().selectedRx;
  const o = V.other(ids(), sel);
  if (sel === null || o === null) return false;
  if (!tune.free(sel) || !tune.free(o)) return false;
  const [x, y] = V.swap(tuning(sel), tuning(o));
  put(sel, x);
  put(o, y);
  return true;
}

/** The selected VFO's tuning to the other. */
export function copy(): boolean {
  const sel = useStore.getState().selectedRx;
  const o = V.other(ids(), sel);
  if (sel === null || o === null || !tune.free(o)) return false;
  put(o, tuning(sel));
  return true;
}

export function stereo(on?: boolean): boolean {
  const st = useStore.getState();
  const o = V.order(ids());
  if (o.length < 2) return false;
  const now = V.isStereo(st.mix, o[0]!, o[1]!);
  st.set({ mix: V.stereo(st.mix, o[0]!, o[1]!, on ?? !now) });
  return true;
}

/** Dual watch on (B follows A at the offset between them now) or off. */
export function track(on?: boolean): boolean {
  const st = useStore.getState();
  const o = V.order(ids());
  if (o.length < 2) return false;
  const now = st.track !== null;
  if (on ?? !now) {
    const [a, b] = [o[0]!, o[1]!];
    st.set({ track: { a, b, offset: tune.dialOf(b) - tune.dialOf(a) } });
  } else st.set({ track: null });
  return true;
}

export function splitUpKhz(): number {
  return P.get('splitUpKhz');
}

/** Split on: the transmitter on the other VFO (B, while A is selected); with only one receiver, B is made
 * `splitUpKhz` up from it (App gives it the transmitter when it arrives: clientRef 3). Off: back on the selected. */
export function split(on: boolean): void {
  const st = useStore.getState();
  if (st.tx?.keyed) return notify('Not while transmitting');
  if (!on) return st.set({ txRx: null });
  const other = V.other(ids(), st.selectedRx);
  if (other !== null) return st.set({ txRx: other });
  const a = st.selectedRx !== null ? st.receivers[st.selectedRx]?.params : undefined;
  if (!a) return;
  st.send({ case: 'receiverCreate', value: { clientRef: 3n, params: V.splitFrom(V.tuningOf(a as V.Tuning), splitUpKhz()), audio: codecSub(st.codec) } } as never);
}

/** Split: the transmitter on a receiver other than the one heard (the lock on another, split's B included). */
export function splitOn(): boolean {
  const st = useStore.getState();
  return st.txRx !== null && st.txRx in st.receivers && st.txRx !== st.selectedRx;
}

/** The receiver the transmitter is locked to (whichever is selected), or null: it follows the selected one. */
export function txLocked(): number | null {
  const st = useStore.getState();
  return st.txRx !== null && st.txRx in st.receivers ? st.txRx : null;
}

/** TX lock: the transmitter kept on `rx` whichever receiver is selected; null lets it follow the selected one again.
 * Split is the same lock on the other VFO. Not while transmitting. */
export function lockTx(rx: number | null): void {
  const st = useStore.getState();
  if (st.tx?.keyed) return notify('Not while transmitting');
  st.set({ txRx: rx !== null && rx in st.receivers ? rx : null });
}

/** A decoder window's "Transmit on X": the lock moved to X while TX is locked, else X selected (TX follows it). */
export function transmitOn(rx: number): void {
  const st = useStore.getState();
  if (st.tx?.keyed) return notify('Not while transmitting');
  if (txLocked() !== null) st.set({ txRx: rx in st.receivers ? rx : null });
  else st.set({ selectedRx: rx });
}
