// KiwiSDR (Offload) receivers, the page's controller: requests to the server and their answers (an address checked,
// a box saved or removed, the network searched), the server's lists taken into the store, a receiver started on a
// box or resumed, who demodulates it (chosen, remembered per box, switched), and the receivers on boxes kept (every
// setting, and who demodulates) for after a reload or a reconnect.

import { create } from '@bufbuild/protobuf';
import { notify, useStore } from '../store';
import * as P from '../engine/prefs';
import * as K from '../engine/kiwi';
import * as V from '../engine/vfos';
import * as C from '../engine/rxcaps';
import { defaultWidth } from '../engine/rxdefaults';
import { KiwiRxState_Phase as Phase, Mode, ReceiverParamsSchema, RxAgc, type KiwiBox, type ReceiverParams } from '../wire/gen/control_pb';
import { request, reply, type Msg } from './reqctl';
import { BACK_REF, NEW_REF } from './uberctl';
import { codecSub, modeParams, passbandFor } from './Receiver';

/** Check an address (host, host:port, or the box's page address): what answered there, or why not. */
export async function probe(address: string) {
  const m = await request({ case: 'kiwiProbe', value: { address } });
  if (m.case !== 'kiwiProbed') throw new Error('unexpected answer');
  return m.value;
}

export type BoxEdit = Partial<Pick<KiwiBox, 'id' | 'label' | 'host' | 'port' | 'webPort' | 'origin' | 'originKey' | 'calDb' | 'attenuatorDb' | 'attenuateTx'>>;

/** Save a box (a new one: id 0), or change one: the whole of it is sent, as it should be after. */
export async function save(b: BoxEdit) {
  const m = await request({
    case: 'kiwiSave',
    value: {
      box: {
        id: b.id ?? 0,
        label: b.label ?? '',
        host: b.host ?? '',
        port: b.port ?? 0,
        webPort: b.webPort ?? 0,
        origin: b.origin ?? '',
        originKey: b.originKey ?? '',
        calDb: b.calDb ?? 0,
        attenuatorDb: b.attenuatorDb ?? 0,
        attenuateTx: b.attenuateTx ?? false,
      },
    },
  });
  if (m.case !== 'kiwiSaved') throw new Error('unexpected answer');
  return m.value;
}

/** A saved box as an edit (to change some of it and send it all back). */
export function editOf(b: KiwiBox): BoxEdit {
  return { id: b.id, label: b.label, host: b.host, port: b.port, webPort: b.webPort, origin: b.origin, originKey: b.originKey, calDb: b.calDb, attenuatorDb: b.attenuatorDb, attenuateTx: b.attenuateTx };
}

export async function remove(id: number): Promise<void> {
  await request({ case: 'kiwiDelete', value: { id } });
}

/** Search the server's network for boxes; the answers come as `kiwiFound` (several, until `done`). */
export function browse(refresh = false): void {
  useStore.getState().send({ case: 'kiwiBrowse', value: { refresh } } as never);
}

/** A message for these (true: taken): the server's lists into the store, an answer to a request. */
export function take(reqId: number, msg: Msg): boolean {
  switch (msg.case) {
    case 'kiwiBoxes':
      useStore.getState().set({ kiwiBoxes: msg.value.boxes });
      return true;
    case 'kiwiFound':
      useStore.getState().set({ kiwiFound: msg.value });
      return true;
    case 'kiwiProbed':
    case 'kiwiSaved':
      reply(reqId, msg);
      return true;
    default:
      return false;
  }
}

/** The selected receiver's dial and mode, if there is one. */
function selected(): { hz: number; mode: Mode; params: ReceiverParams } | null {
  const st = useStore.getState();
  const r = st.selectedRx !== null ? st.receivers[st.selectedRx] : undefined;
  if (!r?.params) return null;
  return { hz: Number(r.params.freqMhz ?? 0n) / 1000, mode: (r.params.mode ?? Mode.USB) as Mode, params: r.params };
}

type Box = Pick<K.Target, 'boxId' | 'label' | 'address'>;

/** The source a new receiver on this box is made with: a saved one by its id, else by its address (host:port); who
 * demodulates it. */
export function sourceFor(t: Box, who: K.Who = 'server'): { boxId: number; address: string; label: string; demod: number } {
  const demod = K.demodOf(who);
  return t.boxId ? { boxId: t.boxId, address: '', label: t.label, demod } : { boxId: 0, address: t.address, label: t.label, demod };
}

/** Who last demodulated a new receiver on this box (this server unless the box was chosen). */
export const choiceFor = (t: Box): K.Who => K.choiceFor(useStore.getState().kiwiDemod, t);

/** Remember who demodulates a new receiver on this box (kept with the page's settings). */
export function choose(t: Box, who: K.Who): void {
  const st = useStore.getState();
  const next = K.withChoice(st.kiwiDemod, t, who);
  if (JSON.stringify(next) !== JSON.stringify(st.kiwiDemod)) st.set({ kiwiDemod: next });
}

/** What a receiver's settings need changed for a demodulator that hasn't them all (null: none): a mode it hasn't
 * (RADE) as USB, a filter wider than it has at its widest, an AGC speed it hasn't (medium) as slow. */
export function fitFor(c: C.Caps, p: Partial<ReceiverParams>): Partial<ReceiverParams> | null {
  const out: Partial<ReceiverParams> = {};
  const mode = (p.mode ?? Mode.USB) as Mode;
  const width = (p.highHz ?? 0) - (p.lowHz ?? 0);
  if (!C.hasMode(c, mode)) Object.assign(out, modeParams(Mode.USB, width, c.maxWidthHz));
  else if (width > c.maxWidthHz) Object.assign(out, modeParams(mode, width, c.maxWidthHz));
  const speed = p.agc?.speed ?? RxAgc.MEDIUM;
  if (!C.hasAgc(c, speed)) out.agc = { ...(p.agc ?? {}), speed: C.hasAgc(c, RxAgc.SLOW) ? RxAgc.SLOW : RxAgc.FAST } as never;
  return Object.keys(out).length ? out : null;
}

/** Listen on a box: a new receiver there, on the selected receiver's frequency when the box reaches it, demodulated
 * by `who` (remembered for the box), else by whoever was chosen last for it. */
export function listen(t: Box, who?: K.Who): void {
  const st = useStore.getState();
  if (Object.keys(st.receivers).length >= V.MAX_RX) return notify(`At most ${V.MAX_RX} receivers: remove one first`);
  if (who) choose(t, who);
  const w = who ?? choiceFor(t);
  const sel = selected();
  const at = K.startAt(sel);
  let params: Partial<ReceiverParams>;
  if (at.same && sel) params = { ...V.sameAs(sel.params as V.Tuning) } as Partial<ReceiverParams>;
  else {
    const [lowHz, highHz] = passbandFor(at.mode, defaultWidth(at.mode));
    params = { freqMhz: BigInt(Math.round(at.hz * 1000)), mode: at.mode, lowHz, highHz };
  }
  // (the box's demodulator: what it hasn't, as near as it has)
  if (w === 'box') params = { ...params, ...fitFor(C.KIWI_BOX, params) };
  st.send({
    case: 'receiverCreate',
    value: { clientRef: NEW_REF, params: create(ReceiverParamsSchema, params as never), audio: codecSub(st.codec), kiwi: sourceFor(t, w) },
  } as never);
  st.set({ kiwiOpen: false, addRxOpen: false });
}

/** Connect a receiver's box again (after it ended, or another host had it). */
export function resume(id: number): void {
  useStore.getState().send({ case: 'kiwiResume', value: { receiverId: id } } as never);
}

/** Switch who demodulates a receiver: the server connects it again the other way, tuned as it was (what the box's
 * demodulator hasn't, changed first to what it has). Remembered for its box. */
export function setDemod(id: number, who: K.Who): void {
  const st = useStore.getState();
  const r = st.receivers[id];
  if (!r?.kiwi || K.whoOf(r.kiwi.demod) === who) return;
  const fit = who === 'box' && r.params ? fitFor(C.KIWI_BOX, r.params) : null;
  if (fit) st.send({ case: 'receiverUpdate', value: { receiverId: id, params: create(ReceiverParamsSchema, fit as never) } } as never);
  st.send({ case: 'kiwiDemodSet', value: { receiverId: id, demod: K.demodOf(who) } } as never);
  choose({ boxId: r.kiwi.boxId, label: r.kiwi.label, address: r.kiwi.address }, who);
}

const onBoxes = () => Object.values(useStore.getState().receivers).some((r) => r.kiwi);

// Kept: the receivers on boxes, as they are, while connected (a page that loses its connection keeps the list:
// they come back with it); not while they're being brought back.
let restoring = 0;

export function keptNow(): K.Kept[] {
  return Object.values(useStore.getState().receivers)
    .filter((r) => r.kiwi && r.params && r.kiwi.phase !== Phase.ENDED)
    .map((r) => K.keptOf(r.kiwi!, r.params!));
}

export function watchKept(): () => void {
  return useStore.subscribe((s, p) => {
    if (s.receivers === p.receivers || !s.connected || !p.connected || restoring > Date.now()) return;
    const k = keptNow();
    if (JSON.stringify(k) !== JSON.stringify(P.get('kiwiRxs'))) P.put('kiwiRxs', k);
  });
}

/** After a (re)connection: the receivers on boxes there were, back with every setting (signed-in pages: the server
 * reaches out to the box). */
export function restore(): void {
  const st = useStore.getState();
  const kept = P.get('kiwiRxs');
  if (!kept.length || st.access !== 'full' || onBoxes()) return;
  restoring = Date.now() + 5000;
  for (const k of kept) {
    const params = K.paramsOf(k);
    if (!params) continue;
    st.send({
      case: 'receiverCreate',
      value: { clientRef: BACK_REF, params, audio: codecSub(st.codec), kiwi: { boxId: k.boxId, address: k.address, label: k.label, demod: K.demodOf(k.demod) } },
    } as never);
  }
}
