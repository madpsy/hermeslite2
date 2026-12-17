// UberSDR receivers, the page's controller: requests to the server and their answers (a check of an address, a save),
// a receiver started on an instance, resumed when it has dropped, the operator's presence passed on (instances let
// an absent listener go), and the receivers on instances kept for after a reload or a reconnect.

import { create } from '@bufbuild/protobuf';
import { notify, useStore } from '../store';
import * as P from '../engine/prefs';
import * as U from '../engine/ubersdr';
import * as V from '../engine/vfos';
import { defaultWidth } from '../engine/rxdefaults';
import { Mode, ReceiverParamsSchema, UbersdrRxState_Phase as Phase, type ReceiverParams, type ServerMessage } from '../wire/gen/control_pb';
import { codecSub, passbandFor } from './Receiver';

type Msg = ServerMessage['msg'];
type Reply = { ok: true; msg: Msg } | { ok: false; error: string };

/** A receiver made from this window: selected when it comes. */
export const NEW_REF = 5n;
/** One brought back after a reload: not selected (the radio's own come back as they were). */
export const BACK_REF = 6n;

const pending = new Map<number, (r: Reply) => void>();

function request(m: unknown, timeoutMs = 20_000): Promise<Msg> {
  const id = useStore.getState().send(m as never);
  return new Promise((resolve, reject) => {
    if (typeof id !== 'number') return reject(new Error('not connected'));
    const t = window.setTimeout(() => {
      pending.delete(id);
      reject(new Error('the server didn’t answer'));
    }, timeoutMs);
    pending.set(id, (r) => {
      window.clearTimeout(t);
      if (r.ok) resolve(r.msg);
      else reject(new Error(r.error));
    });
  });
}

/** An answer to one of these requests (taken: true), from the socket. */
export function reply(reqId: number, msg: Msg): boolean {
  const f = pending.get(reqId);
  if (!f) return false;
  pending.delete(reqId);
  if (msg.case === 'error') f({ ok: false, error: msg.value.message });
  else f({ ok: true, msg });
  return true;
}

/** Check an address (and a password, if given): where it answers and what it is. */
export async function probe(address: string, password?: string) {
  const m = await request({ case: 'ubersdrProbe', value: { address, ...(password ? { password } : {}) } });
  if (m.case !== 'ubersdrProbed') throw new Error('unexpected answer');
  return m.value;
}

/** Save (add or change) an instance; its id and a word on the password. */
export async function save(inst: { id?: number; label?: string; url?: string; origin?: string; originKey?: string }, password?: string, clearPassword = false) {
  const m = await request({
    case: 'ubersdrSave',
    value: { instance: { id: inst.id ?? 0, label: inst.label ?? '', url: inst.url ?? '', origin: inst.origin ?? '', originKey: inst.originKey ?? '' }, ...(password ? { password } : {}), clearPassword },
  });
  if (m.case !== 'ubersdrSaved') throw new Error('unexpected answer');
  return m.value;
}

export async function remove(id: number): Promise<void> {
  await request({ case: 'ubersdrDelete', value: { id } });
}

/** Look for instances: on the server's network, in the public list (or both). The answers come as `ubersdrFound`. */
export function browse(local: boolean, pub: boolean, refresh = false): void {
  useStore.getState().send({ case: 'ubersdrBrowse', value: { local, public: pub, refresh } } as never);
}

/** The selected receiver's dial and mode, if there is one. */
function selected(): { hz: number; mode: Mode; params: ReceiverParams } | null {
  const st = useStore.getState();
  const r = st.selectedRx !== null ? st.receivers[st.selectedRx] : undefined;
  if (!r?.params) return null;
  return { hz: Number(r.params.freqMhz ?? 0n) / 1000, mode: (r.params.mode ?? Mode.USB) as Mode, params: r.params };
}

/** Listen on an instance: a new receiver there, on the selected receiver's frequency if the instance tunes it (the
 * same signal from afar), else on the instance's own default. */
export function listen(row: U.Row, d?: { defaultFrequencyHz: number; defaultMode: string }): void {
  const st = useStore.getState();
  if (Object.keys(st.receivers).length >= V.MAX_RX) return notify(`At most ${V.MAX_RX} receivers: remove one first`);
  const sel = selected();
  const at = U.startAt(sel, row, d as never);
  let params: Partial<ReceiverParams>;
  if (at.same && sel) params = { ...V.sameAs(sel.params as V.Tuning) } as Partial<ReceiverParams>;
  else {
    const [lowHz, highHz] = passbandFor(at.mode, defaultWidth(at.mode));
    params = { freqMhz: BigInt(Math.round(at.hz * 1000)), mode: at.mode, lowHz, highHz };
  }
  const label = row.name;
  st.send({
    case: 'receiverCreate',
    value: {
      clientRef: NEW_REF,
      params: create(ReceiverParamsSchema, params as never),
      audio: codecSub(st.codec),
      ubersdr: row.saved ? { instanceId: row.saved, url: '', label } : { instanceId: 0, url: row.url, label },
    },
  } as never);
  st.set({ ubersdrOpen: false });
}

/** Connect a receiver again (after it ended, or now instead of waiting to retry). */
export function resume(id: number): void {
  useStore.getState().send({ case: 'ubersdrResume', value: { receiverId: id } } as never);
}

/** The operator is here: passed on now (the badge's "Still listening?"). */
export function stillHere(): void {
  lastActive = Date.now();
  useStore.getState().send({ case: 'ubersdrActive', value: {} } as never);
}

const hasRemote = () => Object.values(useStore.getState().receivers).some((r) => r.ubersdr);

/** At most this often: the operator's presence, when they've done anything on the page. */
const ACTIVE_EVERY_MS = 30_000;
let lastActive = 0;

/** Pass the operator's presence on (they moved, typed, clicked, scrolled) while there are receivers on instances. */
export function watchActivity(): () => void {
  const seen = () => {
    if (Date.now() - lastActive < ACTIVE_EVERY_MS || !hasRemote() || document.hidden) return;
    stillHere();
  };
  const evs = ['pointerdown', 'pointermove', 'keydown', 'wheel', 'touchstart'] as const;
  for (const e of evs) window.addEventListener(e, seen, { passive: true, capture: true });
  return () => {
    for (const e of evs) window.removeEventListener(e, seen, { capture: true });
  };
}

// Kept: the receivers on instances, as they are, while connected (a page that loses its connection keeps the list:
// they come back with it); not while they're being brought back.
let restoring = 0;

function keptNow(): U.Kept[] {
  const st = useStore.getState();
  return Object.values(st.receivers)
    .filter((r) => r.ubersdr && r.params && r.ubersdr.phase !== Phase.ENDED)
    .map((r) => {
      const p = r.params!;
      const u = r.ubersdr!;
      return {
        instanceId: u.instanceId,
        url: u.instanceId ? '' : u.url,
        label: u.label,
        hz: Number(p.freqMhz ?? 0n) / 1000,
        mode: (p.mode ?? Mode.USB) as Mode,
        lowHz: p.lowHz ?? 100,
        highHz: p.highHz ?? 2800,
        keep: !!p.keepDuringTx,
        opus: !!p.ubersdrOpus,
        margin: p.ubersdrIqMarginDb ?? U.MARGIN_DEFAULT,
      };
    });
}

export function watchKept(): () => void {
  return useStore.subscribe((s, p) => {
    if (s.receivers === p.receivers || !s.connected || !p.connected || restoring > Date.now()) return;
    const k = keptNow();
    if (JSON.stringify(k) !== JSON.stringify(P.get('ubersdrRxs'))) P.put('ubersdrRxs', k);
  });
}

/** After a (re)connection: the receivers on instances there were, back (signed-in pages: the server reaches out). */
export function restore(): void {
  const st = useStore.getState();
  const kept = P.get('ubersdrRxs');
  if (!kept.length || st.access !== 'full' || hasRemote()) return;
  restoring = Date.now() + 5000;
  for (const k of kept) {
    st.send({
      case: 'receiverCreate',
      value: {
        clientRef: BACK_REF,
        params: create(ReceiverParamsSchema, {
          freqMhz: BigInt(Math.round(k.hz * 1000)),
          mode: k.mode,
          lowHz: k.lowHz,
          highHz: k.highHz,
          keepDuringTx: k.keep,
          ubersdrOpus: k.opus,
          ubersdrIqMarginDb: k.margin,
        } as never),
        audio: codecSub(st.codec),
        ubersdr: { instanceId: k.instanceId, url: k.url, label: k.label },
      },
    } as never);
  }
}
