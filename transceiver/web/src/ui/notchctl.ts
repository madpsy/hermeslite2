// The notch actions the panadapter, the receiver strip and the Tone panel share: each edits one receiver's notches
// and sends the whole set (the server echoes the receiver's state, which redraws them).

import { create } from '@bufbuild/protobuf';
import { notify, useStore } from '../store';
import * as N from '../engine/notches';
import { ReceiverParamsSchema } from '../wire/gen/control_pb';
import { Pending } from '../engine/vfo';

/** Per receiver, the notches as last sent: quick edits (a fast wheel over a notch) build on each other rather than
 * on an echo still on its way. */
const pending = new Map<number, Pending<N.NotchState>>();

export function stateOf(id: number): N.NotchState {
  const server = N.fromWire(useStore.getState().receivers[id]?.params?.notches);
  return pending.get(id)?.get(server, performance.now()) ?? server;
}

export function sendNotches(id: number, s: N.NotchState): void {
  const st = useStore.getState();
  if (!st.receivers[id]) return;
  let p = pending.get(id);
  if (!p) pending.set(id, (p = new Pending<N.NotchState>()));
  p.set(s, performance.now());
  st.send({ case: 'receiverUpdate', value: { receiverId: id, params: create(ReceiverParamsSchema, { notches: N.toWire(s) }) } } as never);
}

/** A notch at `hz` (switching the notches on if they were off). Says why when it can't. */
export function addAt(id: number, hz: number): boolean {
  const s = stateOf(id);
  const mode = useStore.getState().receivers[id]?.params?.mode;
  const list = N.add(s.list, hz, N.defaultWidth(mode));
  if (!list) {
    notify(s.list.length >= N.NOTCH_MAX ? `At most ${N.NOTCH_MAX} notches: remove one first` : 'A notch is already there');
    return false;
  }
  sendNotches(id, { ...s, on: true, list });
  return true;
}

/** A notch on the receiver's strongest steady carrier, if it has one. */
export function addAtCarrier(id: number): boolean {
  const c = useStore.getState().carrier[id];
  if (!c) {
    notify('No steady carrier in the passband to notch (place one on the spectrum: shift-click, or right-click and Notch here)');
    return false;
  }
  return addAt(id, c.hz);
}

export function removeAt(id: number, i: number): void {
  const s = stateOf(id);
  sendNotches(id, { ...s, list: N.remove(s.list, i) });
}

export function widthStep(id: number, i: number, dir: number): void {
  const s = stateOf(id);
  const n = s.list[i];
  if (n) sendNotches(id, { ...s, list: N.setWidth(s.list, i, N.widthStep(n.width, dir)) });
}

export function moveTo(id: number, i: number, hz: number): void {
  const s = stateOf(id);
  if (s.list[i]) sendNotches(id, { ...s, list: N.move(s.list, i, hz) });
}
