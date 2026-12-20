// SDRs on the server's USB, the page's controller: the devices listed (and each kind checked) on request, a device's
// name, calibration and settings saved or forgotten, the server's list taken into the store, a receiver started on a
// device, and the receivers on devices kept (every setting) for after a reload or a reconnect.

import { create } from '@bufbuild/protobuf';
import { notify, useStore } from '../store';
import * as P from '../engine/prefs';
import * as U from '../engine/usbsdr';
import * as V from '../engine/vfos';
import { defaultWidth } from '../engine/rxdefaults';
import { Mode, ReceiverParamsSchema, UsbRxState_Phase as Phase, type ReceiverParams, type UsbDevices } from '../wire/gen/control_pb';
import { request, reply, type Msg } from './reqctl';
import { BACK_REF, NEW_REF } from './uberctl';
import { codecSub, passbandFor } from './Receiver';

/** Ask for the devices (the drivers are asked: a moment); `check`: each kind's check too (a few seconds: it streams
 * briefly). The answer goes into the store as well. */
export async function list(check = false): Promise<UsbDevices> {
  const m = await request({ case: 'usbList', value: { check } }, check ? 60_000 : 20_000);
  if (m.case !== 'usbDevices') throw new Error('unexpected answer');
  return m.value;
}

/** Save a device's name, calibration and settings (the whole of them; applied to it at once if it's open). */
export async function save(key: string, label: string, calDb: number, settingsJson: string): Promise<void> {
  await request({ case: 'usbSave', value: { key, label, calDb, settingsJson } });
}

/** Forget a saved device (its name, calibration and settings, for everyone on this server). */
export async function forget(key: string): Promise<void> {
  await request({ case: 'usbForget', value: { key } });
}

/** A message for these (true: taken): the server's list into the store (its checks when it has them), an answer. */
export function take(reqId: number, msg: Msg): boolean {
  if (msg.case !== 'usbDevices') return false;
  const v = msg.value;
  // (a list pushed without checks leaves the last checks shown)
  useStore.getState().set(v.checks.length ? { usbDevices: v.devices, usbChecks: v.checks } : { usbDevices: v.devices });
  if (reqId) reply(reqId, msg);
  return true;
}

/** The selected receiver's dial and mode, if there is one. */
function selected(): { hz: number; mode: Mode; params: ReceiverParams } | null {
  const st = useStore.getState();
  const r = st.selectedRx !== null ? st.receivers[st.selectedRx] : undefined;
  if (!r?.params) return null;
  return { hz: Number(r.params.freqMhz ?? 0n) / 1000, mode: (r.params.mode ?? Mode.USB) as Mode, params: r.params };
}

/** Listen on a device: a new receiver on it, on the selected receiver's frequency when the device reaches it. One
 * open here already: the new receiver shares it. */
export function listen(key: string): void {
  const st = useStore.getState();
  if (Object.keys(st.receivers).length >= V.MAX_RX) return notify(`At most ${V.MAX_RX} receivers: remove one first`);
  const d = st.usbDevices?.find((x) => x.key === key);
  const sel = selected();
  const at = U.startAt(sel, d ? U.optionsOf(d.optionsJson) : null);
  let params: Partial<ReceiverParams>;
  if (at.same && sel) params = { ...V.sameAs(sel.params as V.Tuning) } as Partial<ReceiverParams>;
  else {
    const [lowHz, highHz] = passbandFor(at.mode, defaultWidth(at.mode));
    params = { freqMhz: BigInt(Math.round(at.hz * 1000)), mode: at.mode, lowHz, highHz };
  }
  st.send({
    case: 'receiverCreate',
    value: { clientRef: NEW_REF, params: create(ReceiverParamsSchema, params as never), audio: codecSub(st.codec), usb: { key } },
  } as never);
  st.set({ usbOpen: false, addRxOpen: false });
}

const onDevices = () => Object.values(useStore.getState().receivers).some((r) => r.usbRx);

// Kept: the receivers on devices, as they are, while connected (a page that loses its connection keeps the list:
// they come back with it); not while they're being brought back.
let restoring = 0;

export function keptNow(): U.Kept[] {
  return Object.values(useStore.getState().receivers)
    .filter((r) => r.usbRx && r.params && r.usbRx.phase !== Phase.ENDED)
    .map((r) => U.keptOf(r.usbRx!, r.params!));
}

export function watchKept(): () => void {
  return useStore.subscribe((s, p) => {
    if (s.receivers === p.receivers || !s.connected || !p.connected || restoring > Date.now()) return;
    const k = keptNow();
    if (JSON.stringify(k) !== JSON.stringify(P.get('usbRxs'))) P.put('usbRxs', k);
  });
}

/** After a (re)connection: the receivers on devices there were, back with every setting (signed-in pages only). */
export function restore(): void {
  const st = useStore.getState();
  const kept = P.get('usbRxs');
  if (!kept.length || st.access !== 'full' || onDevices()) return;
  restoring = Date.now() + 5000;
  for (const k of kept) {
    const params = U.paramsOf(k);
    if (!params) continue;
    st.send({ case: 'receiverCreate', value: { clientRef: BACK_REF, params, audio: codecSub(st.codec), usb: { key: k.key } } } as never);
  }
}
