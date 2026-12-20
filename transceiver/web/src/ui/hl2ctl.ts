// Receivers on another of the station's HL2s, the page's controller: a receiver started on another radio beside the
// session's, and those receivers kept (every setting) for when the session's radio is taken again.

import { create } from '@bufbuild/protobuf';
import { notify, useStore } from '../store';
import * as P from '../engine/prefs';
import * as H from '../engine/hl2rx';
import * as V from '../engine/vfos';
import { macKey } from '../engine/kept';
import { defaultWidth } from '../engine/rxdefaults';
import { Mode, ReceiverParamsSchema, type ReceiverParams } from '../wire/gen/control_pb';
import { BACK_REF, NEW_REF } from './uberctl';
import { codecSub, passbandFor } from './Receiver';

/** The selected receiver's dial and mode, if there is one. */
function selected(): { hz: number; mode: Mode; params: ReceiverParams } | null {
  const st = useStore.getState();
  const r = st.selectedRx !== null ? st.receivers[st.selectedRx] : undefined;
  if (!r?.params) return null;
  return { hz: Number(r.params.freqMhz ?? 0n) / 1000, mode: (r.params.mode ?? Mode.USB) as Mode, params: r.params };
}

/** Listen on another HL2: a new receiver there, beside the session's radio, on the selected receiver's tuning. */
export function listen(radioId: number): void {
  const st = useStore.getState();
  if (st.bound === null) return notify('Take a radio first: a receiver on another HL2 runs beside your radio');
  if (radioId === st.bound) return;
  if (Object.keys(st.receivers).length >= V.MAX_RX) return notify(`At most ${V.MAX_RX} receivers: remove one first`);
  const sel = selected();
  const at = H.startAt(sel);
  let params: Partial<ReceiverParams>;
  if (at.same && sel) params = { ...V.sameAs(sel.params as V.Tuning) } as Partial<ReceiverParams>;
  else {
    const [lowHz, highHz] = passbandFor(at.mode, defaultWidth(at.mode));
    params = { freqMhz: BigInt(Math.round(at.hz * 1000)), mode: at.mode, lowHz, highHz };
  }
  st.send({
    case: 'receiverCreate',
    value: { clientRef: NEW_REF, params: create(ReceiverParamsSchema, params as never), audio: codecSub(st.codec), radio: { radioId } },
  } as never);
  st.set({ pickerOpen: false, addRxOpen: false });
}

/** The session radio's MAC (null: none taken, or not in the list yet). */
function boundMac(): string | null {
  const st = useStore.getState();
  const r = st.bound !== null ? st.radios.find((x) => x.radioId === st.bound) : undefined;
  return r ? macKey(r.mac) : null;
}

const onOthers = () => Object.values(useStore.getState().receivers).some((r) => r.radioRx);

// Kept: the receivers on other HL2s beside the session's radio, as they are, while it's held (not while they're
// being brought back). Ended ones too: the server tries a radio again (offline, busy) by itself.
let restoring = 0;

export function keptNow(): H.Kept[] {
  const besideMac = boundMac();
  if (!besideMac) return [];
  const st = useStore.getState();
  const out: H.Kept[] = [];
  for (const r of Object.values(st.receivers)) {
    if (!r.radioRx || !r.params) continue;
    const b = st.radios.find((x) => x.radioId === r.radioRx!.radioId);
    if (b) out.push(H.keptOf(besideMac, macKey(b.mac), r.radioRx.name || H.nameOf(b), r.params));
  }
  return out;
}

export function watchKept(): () => void {
  return useStore.subscribe((s, p) => {
    // (the radio let go, or the connection: its receivers go from the page, and come back with it)
    if (s.receivers === p.receivers || !s.connected || !p.connected || s.bound === null || s.bound !== p.bound || restoring > Date.now()) return;
    if (!Object.keys(s.receivers).length) return;
    const besideMac = boundMac();
    if (!besideMac) return;
    const was = P.get('hl2Rxs');
    const next = H.replaceFor(was, besideMac, keptNow());
    if (JSON.stringify(next) !== JSON.stringify(was)) P.put('hl2Rxs', next);
  });
}

/** The session's radio taken: the receivers on other HL2s it had beside it, back with every setting; those whose
 * radio the station no longer knows, dropped (said so). */
export function restore(): void {
  const st = useStore.getState();
  const besideMac = boundMac();
  if (!besideMac || onOthers()) return;
  const kept = P.get('hl2Rxs');
  const { back, gone } = H.toRestore(kept, besideMac, st.radios);
  if (gone.length) {
    const names = [...new Set(gone.map(H.keptName))];
    const many = names.length > 1;
    notify(`${names.join(', ')} ${many ? 'aren’t' : 'isn’t'} among the station’s radios now: ${gone.length > 1 ? `the receivers on ${many ? 'them' : 'it'} weren’t` : 'its receiver wasn’t'} brought back`);
    P.put('hl2Rxs', kept.filter((k) => !gone.includes(k)));
  }
  if (!back.length) return;
  restoring = Date.now() + 5000;
  for (const b of back) {
    if (Object.keys(useStore.getState().receivers).length >= V.MAX_RX) break;
    st.send({ case: 'receiverCreate', value: { clientRef: BACK_REF, params: b.params, audio: codecSub(st.codec), radio: { radioId: b.radioId } } } as never);
  }
}
