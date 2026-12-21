// The page's side of CAT: what it tells the server (the VFOs, modes, PTT; the server answers programs from it) and
// the programs' changes it carries out, as its own controls would.

import * as xvtrctl from './xvtrctl';
import { create } from '@bufbuild/protobuf';
import { useStore } from '../store';
import * as V from '../engine/vfos';
import * as C from '../engine/cat';
import { s9 } from '../engine/calib';
import { CatStateSchema, Mode, ReceiverParamsSchema, type CatCommand, type CatState } from '../wire/gen/control_pb';
import { DEFAULT_WIDTH, passbandFor } from './Receiver';
import * as tune from './tunectl';
import * as vfoctl from './vfoctl';
import * as txctl from './txctl';
import * as spotsctl from './spotsctl';
import * as spotsE from '../engine/spots';

const ids = () => Object.keys(useStore.getState().receivers).map(Number);

/** The receive VFO (A: the selected receiver, or while split the one not transmitting) and the transmit VFO. */
export function vfos(): { rx: number | null; tx: number | null; split: boolean } {
  const st = useStore.getState();
  const all = ids();
  const tx = V.txReceiver(all, st.selectedRx, st.txRx);
  const split = vfoctl.splitOn();
  let rx = st.selectedRx !== null && all.includes(st.selectedRx) ? st.selectedRx : null;
  if (split && rx === tx) rx = V.other(all, tx);
  return { rx, tx, split };
}

const width = (id: number | null) => {
  const p = id !== null ? useStore.getState().receivers[id]?.params : undefined;
  return Math.abs((p?.highHz ?? 0) - (p?.lowHz ?? 0));
};

/** The state CAT answers from. */
export function state(on: boolean): CatState {
  const st = useStore.getState();
  const t = txctl.get();
  const { rx, tx, split } = vfos();
  const p = (id: number | null) => (id !== null ? st.receivers[id]?.params : undefined);
  // (a transverter in use: programs see its RF)
  const rxHz = rx !== null ? xvtrctl.shown(tune.dialOf(rx)) : 0;
  const txHz = tx !== null ? xvtrctl.shown(tune.dialOf(tx)) : 0;
  const data = t?.data() ?? false;
  const sig = rx !== null ? st.signal[rx] : undefined;
  const rit = p(rx)?.rit;
  return create(CatStateSchema, {
    on,
    rxHz: BigInt(Math.round(rxHz)),
    rxMode: C.toHamlib(p(rx)?.mode, data && rx === tx, (p(rx)?.highHz ?? 1) <= 0),
    rxPassband: width(rx),
    split,
    txHz: BigInt(Math.round(txHz)),
    txMode: C.toHamlib(p(tx)?.mode, data, (p(tx)?.highHz ?? 1) <= 0),
    txPassband: width(tx),
    ptt: !!st.tx?.keyed,
    ritHz: rit?.on ? Math.round(rit.hz) : 0,
    xitHz: Math.round(t?.xitHz() ?? 0),
    strengthDb: sig !== undefined && Number.isFinite(sig) && rxHz > 0 ? sig - s9(rxHz) : NaN,
    powerW: st.tx?.keyed ? (t?.powerW() ?? NaN) : NaN,
    swr: st.tx?.keyed ? (t?.swr() ?? NaN) : NaN,
    canPtt: t?.canPtt() ?? false,
    rxId: rx ?? 0,
    rxLowHz: p(rx)?.lowHz ?? 0,
    rxHighHz: p(rx)?.highHz ?? 0,
    canTx: t?.canTx() ?? false,
    tune: t?.tune() ?? false,
  });
}

/** The transmit VFO, made (split on) if there is none: B arrives from the server a moment later. */
async function txVfo(): Promise<number | null> {
  if (!vfoctl.splitOn()) vfoctl.split(true);
  for (let i = 0; i < 40 && !vfoctl.splitOn(); i++) await new Promise((r) => setTimeout(r, 50));
  return vfoctl.splitOn() ? useStore.getState().txRx : null;
}

/** The state as a string, to compare. */
export const key = (s: CatState) => JSON.stringify(s, (_, v) => (typeof v === 'bigint' ? v.toString() : Number.isNaN(v) ? 'NaN' : v));
/** The state without its meters (they move all the time): to see a change land. */
export const settled = (s: CatState) => key({ ...s, strengthDb: 0, powerW: 0, swr: 0 } as CatState);

/** What tells the server the CAT state while this browser serves it: at once when anything but the meters changed (a
 * frequency, mode, split, RIT/XIT...), the meters (they move all the time) at most every `meterMs`. `look()` checks
 * now; `soon()` once at the end of this turn (many store changes in one turn: one look). `read` gives null while
 * there's nothing to tell (not connected, no radio). */
export function pusher(read: () => CatState | null, send: (s: CatState) => void, meterMs: number, now = () => performance.now()) {
  let last = '';
  let lastSettled = '';
  let lastAt = -Infinity;
  let queued = false;
  const look = () => {
    queued = false;
    const s = read();
    if (!s) return;
    const k = key(s);
    if (k === last) return;
    const st = settled(s);
    const t = now();
    if (st === lastSettled && t - lastAt < meterMs) return;
    last = k;
    lastSettled = st;
    lastAt = t;
    send(s);
  };
  const soon = () => {
    if (queued) return;
    queued = true;
    queueMicrotask(look);
  };
  return { look, soon };
}

/** Carry out a program's change and answer it, telling the server the state it made first (programs read back what
 * they set at once): it waits up to 400 ms for the change to show (a receiver's echo, a new VFO B). */
export async function serve(c: CatCommand, send: (m: unknown) => void): Promise<void> {
  const before = settled(state(true));
  let r: [number, string];
  try {
    r = await apply(c);
  } catch (e) {
    r = [-7, String(e)];
  }
  if (r[0] === C.OK && c.op.case !== 'spot') {
    for (let i = 0; i < 20 && settled(state(true)) === before; i++) await new Promise((res) => setTimeout(res, 20));
    send({ case: 'catState', value: state(true) });
  }
  send({ case: 'catResult', value: { id: c.id, code: r[0], why: r[1] } });
}

/** Carry out a program's change: [code, why]. */
export async function apply(c: CatCommand): Promise<[number, string]> {
  const st = useStore.getState();
  const op = c.op;
  const t = txctl.get();
  switch (op.case) {
    case 'freq': {
      if (op.value.tx && st.tx?.keyed && !vfoctl.splitOn()) return [C.ERJCTED, 'not while transmitting'];
      const id = op.value.tx ? await txVfo() : vfos().rx;
      if (id === null) return [C.ENAVAIL, 'no receiver'];
      if (useStore.getState().locked[id]) return [C.ERJCTED, 'that VFO is locked'];
      const hz = xvtrctl.toIf(Number(op.value.hz));
      if (!(hz >= 0 && hz <= 38.4e6)) return [C.EINVAL, 'outside the radio (and its transverters)'];
      if (Math.abs(tune.dialOf(id) - hz) >= 1) tune.tuneTo(id, hz);
      return [C.OK, ''];
    }
    case 'mode': {
      const m = C.fromHamlib(op.value.mode);
      if (!m) return [C.EINVAL, `no mode ${op.value.mode}`];
      const id = op.value.tx ? await txVfo() : vfos().rx;
      if (id === null) return [C.ENAVAIL, 'no receiver'];
      const p = useStore.getState().receivers[id]?.params;
      // RADE reads as USB or LSB with data (toHamlib): a program setting that back, with no width, leaves it RADE.
      if (p?.mode === Mode.RADE && (m.mode === Mode.USB || m.mode === Mode.LSB) && m.data && !(op.value.passband > 0)) return [C.OK, ''];
      // The width asked for; none: the present one, or for a new mode its usual one (3 kHz for data).
      const cur = width(id);
      const w = op.value.passband > 0 ? op.value.passband : p?.mode === m.mode ? cur : m.data ? 3000 : (DEFAULT_WIDTH[m.mode] ?? 2700);
      if (p?.mode !== m.mode || w !== cur) {
        const [lowHz, highHz] = passbandFor(m.mode, w);
        useStore.getState().send({ case: 'receiverUpdate', value: { receiverId: id, params: create(ReceiverParamsSchema, { mode: m.mode, lowHz, highHz }) } } as never);
      }
      // (data is the transmitter's: it follows the transmit VFO's mode)
      if (t && id === vfos().tx && t.data() !== m.data) t.setData(m.data);
      return [C.OK, ''];
    }
    case 'ptt': {
      if (!t) return [C.ENAVAIL, 'no transmitter'];
      const why = t.catPtt(op.value, false);
      return why === null ? [C.OK, ''] : [C.ERJCTED, why];
    }
    case 'tciPtt': {
      if (!t) return [C.ENAVAIL, 'no transmitter'];
      const why = t.catPtt(op.value, op.value);
      return why === null ? [C.OK, ''] : [C.ERJCTED, why];
    }
    case 'tune': {
      if (!t) return [C.ENAVAIL, 'no transmitter'];
      const why = t.catTune(op.value);
      return why === null ? [C.OK, ''] : [C.ERJCTED, why];
    }
    case 'filter': {
      const id = vfos().rx;
      if (id === null) return [C.ENAVAIL, 'no receiver'];
      const { lowHz, highHz } = op.value;
      if (!(lowHz < highHz)) return [C.EINVAL, 'the low edge must be below the high'];
      useStore.getState().send({ case: 'receiverUpdate', value: { receiverId: id, params: create(ReceiverParamsSchema, { lowHz, highHz }) } } as never);
      return [C.OK, ''];
    }
    case 'split': {
      if (st.tx?.keyed) return vfoctl.splitOn() === op.value ? [C.OK, ''] : [C.ERJCTED, 'not while transmitting'];
      if (op.value) return (await txVfo()) !== null ? [C.OK, ''] : [C.ENAVAIL, 'no second receiver'];
      vfoctl.split(false);
      return [C.OK, ''];
    }
    case 'ritHz': {
      const id = vfos().rx;
      if (id === null) return [C.ENAVAIL, 'no receiver'];
      useStore.getState().send({ case: 'receiverUpdate', value: { receiverId: id, params: create(ReceiverParamsSchema, { rit: { on: op.value !== 0, hz: op.value } }) } } as never);
      return [C.OK, ''];
    }
    case 'xitHz': {
      if (!t) return [C.ENAVAIL, 'no transmitter'];
      t.setXitHz(op.value);
      return [C.OK, ''];
    }
    case 'spot': {
      const w = op.value;
      if (!useStore.getState().spotCfg.tci) return [C.OK, ''];
      if (w.remove) spotsctl.drop('tci', w.call);
      else {
        const s = spotsE.fromWire({ ...w, source: 'tci' }, Date.now());
        if (s) spotsctl.add([s]);
      }
      return [C.OK, ''];
    }
    case 'cw': {
      // (MQTT's CW: as the page's own CW text, its checks and all)
      if (!t) return [C.ENAVAIL, 'no transmitter'];
      if (op.value.stop) {
        t.cwStop();
        return [C.OK, ''];
      }
      const why = t.cwSend(op.value.text, op.value.wpm);
      return why === null ? [C.OK, ''] : [C.ERJCTED, why];
    }
    default:
      return [C.ENAVAIL, 'not supported'];
  }
}
