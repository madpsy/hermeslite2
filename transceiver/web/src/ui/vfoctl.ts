// The VFO pair's operations, for the strip's buttons and the keyboard alike.

import * as P from '../engine/prefs';
import { create } from '@bufbuild/protobuf';
import { useStore } from '../store';
import { bandOf } from '../engine/logfields';
import { strip } from '../engine/mixer';
import * as V from '../engine/vfos';
import * as N from '../engine/notify';
import * as panes from '../engine/panes';
import { splitText } from '../engine/spotsplit';
import { notify } from '../store';
import { ReceiverParamsSchema } from '../wire/gen/control_pb';
import { codecSub } from './Receiver';
import * as tune from './tunectl';
import * as xvtrctl from './xvtrctl';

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
  if (!on && undoSpotSplit()) return;
  // (by hand: the operator's own from here)
  mine();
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
  mine();
  st.set({ txRx: rx !== null && rx in st.receivers ? rx : null });
}

/** A decoder window's "Transmit on X": the lock moved to X while TX is locked, else X selected (TX follows it). */
export function transmitOn(rx: number): void {
  const st = useStore.getState();
  if (st.tx?.keyed) return notify('Not while transmitting');
  mine();
  if (txLocked() !== null) st.set({ txRx: rx in st.receivers ? rx : null });
  else st.set({ selectedRx: rx });
}

// ---------------------------------------------------------------------------------------------------------------
// Split set by a click on a spot ("UP 2"): the same lock, on another of the radio's receivers tuned to where the
// station listens. Known apart from the operator's own, which no spot touches: a click on a spot working simplex, or
// Undo, takes only a spot's off, and puts the receiver it borrowed back where it was (one made for it goes).

/** The receiver made for a spot's split, as the server gives it back (App). */
export const SPOT_REF = 7n;
/** How long one asked for is waited for. */
const MAKING_MS = 5000;

interface SpotSplit {
  /** The receiver transmitting, and the one the lock was on before (null: none). */
  tx: number;
  was: number | null;
  /** Where the split put it (Hz), and its tuning before; null: made for this. */
  hz: number;
  back: V.Tuning | null;
  /** The receiver hearing it, the band both are on, and whether the server has had it there yet. */
  rx: number;
  band: string;
  there: boolean;
}
let bySpot: SpotSplit | null = null;
/** B asked for, not here yet: the split it's for (a later click's, or null: none wanted any more). */
let making: { at: number; want: Want | null } | null = null;

interface Want {
  /** The receiver that hears the station. */
  rx: number;
  rxHz: number;
  /** The transmitter's, and what it adds to be shown (a transverter's offset). */
  t: V.Tuning;
  hz: number;
  offset: number;
}

/** The split is the operator's own now (they set or took off one by hand). */
function mine(): void {
  bySpot = null;
  if (making) making.want = null;
}

/** Split is on because a spot was clicked. */
export function splitBySpot(): boolean {
  return bySpot !== null && useStore.getState().txRx === bySpot.tx;
}

/** Whether a receiver can be borrowed to transmit: the radio's own, not locked, nothing decoding on it. */
function spare(id: number): boolean {
  const st = useStore.getState();
  const r = st.receivers[id];
  return !!r && panes.kindOf(r) === 'radio' && !st.locked[id] && !st.decoders[id] && !st.transcribe[id];
}

/** Split for a spot: `rx` hears it on `rxHz`, the transmitter goes on another receiver, tuned `t` with its dial at
 * `txHz` (both the radio's Hz; `offset` to what's shown). Not while transmitting, nor over a split or a TX lock the
 * operator set. */
export function splitForSpot(rx: number, rxHz: number, txHz: number, t: V.Tuning, offset = 0): void {
  const st = useStore.getState();
  // (no transmitter here: nothing to split)
  if (!st.tx) return;
  if (st.tx.keyed) return notify('Not while transmitting');
  const w: Want = { rx, rxHz, t: { ...t, freqMhz: BigInt(Math.round(txHz * 1000)), rit: { on: false, hz: 0 } }, hz: txHz, offset };
  if (!splitBySpot() && splitOn()) {
    const L = V.letter(ids(), st.txRx!);
    return N.done('spot-split', `It listens on ${khz(txHz + offset)} (${splitText(rxHz, txHz)}): your own split is on, so TX stays on ${L}`, `Transmitting on ${khz(tune.dialOf(st.txRx!) + offset)}. Turn Split off and click the spot again to have it set.`, []);
  }
  const all = ids();
  const last = splitBySpot() ? bySpot!.tx : null;
  const tx = last !== null && last !== rx && spare(last) ? last : [V.other(all, rx), ...V.order(all)].find((id): id is number => id !== null && id !== rx && spare(id));
  if (tx !== undefined) return borrow(tx, w, tuning(tx));
  if (making && Date.now() - making.at < MAKING_MS) {
    making.want = w;
    return;
  }
  // (the last one's receiver isn't to be had: the split there isn't this station's)
  undoSpotSplit();
  if (all.length >= V.MAX_RX) return notify(`It listens on ${khz(txHz + offset)}: no receiver free to transmit there with (${V.MAX_RX} at most)`);
  making = { at: Date.now(), want: w };
  st.send({ case: 'receiverCreate', value: { clientRef: SPOT_REF, params: w.t, audio: codecSub(st.codec) } } as never);
}

/** The receiver made for a spot's split is here (its audio off: App mutes it): the transmitter on it, unless it isn't
 * wanted any more, or transmitting has begun meanwhile. */
export function madeForSpot(id: number): void {
  const w = making?.want ?? null;
  making = null;
  const st = useStore.getState();
  if (w && !st.tx?.keyed && w.rx in st.receivers && (splitBySpot() || !splitOn())) return borrow(id, w, null);
  if (w && st.tx?.keyed) notify('Split not set: you were transmitting. Click the spot again');
  st.send({ case: 'receiverDelete', value: { receiverId: id } } as never);
}

function borrow(tx: number, w: Want, back: V.Tuning | null): void {
  const again = splitBySpot() && bySpot!.tx === tx;
  // (on another receiver than the last: that one put back first)
  if (!again) undoSpotSplit();
  const st = useStore.getState();
  bySpot = { tx, hz: w.hz, rx: w.rx, band: bandOf(w.hz + w.offset), there: false, ...(again ? { was: bySpot!.was, back: bySpot!.back } : { was: st.txRx, back }) };
  // (dual watch: B stays where the split puts it, that being its offset from now on)
  const tr = st.track;
  if (tr && [tr.a, tr.b].includes(tx) && [tr.a, tr.b].includes(w.rx)) st.set({ track: { a: tr.a, b: tr.b, offset: tr.b === tx ? w.hz - w.rxHz : w.rxHz - w.hz } });
  if (Math.abs(tune.dialOf(tx) - w.hz) >= 1 || back) {
    const { freqMhz: _, ...rest } = w.t;
    tune.tuneTo(tx, w.hz, rest);
  }
  st.set({ txRx: tx });
  N.done('spot-split', `Split: transmitting on ${khz(w.hz + w.offset)} (${splitText(w.rxHz, w.hz)}), VFO ${V.letter(ids(), tx)}`, `Listening on ${khz(w.rxHz + w.offset)}`, [{ label: 'Undo split', run: 'split.undo' }]);
}

const khz = (hz: number) => `${(hz / 1000).toFixed(2).replace(/0$/, '')} kHz`;

/** A spot's split taken off (a simplex spot clicked, or Undo): the transmitter as it was, and the receiver borrowed
 * for it put back, unless it has been tuned or listened to since. False: there was none (or not while transmitting). */
export function undoSpotSplit(): boolean {
  if (making) making.want = null;
  const st = useStore.getState();
  if (!splitBySpot() || st.tx?.keyed) return false;
  const b = bySpot!;
  bySpot = null;
  st.set({ txRx: b.was !== null && b.was in st.receivers ? b.was : null });
  N.dismissToast('spot-split');
  const heard = b.tx === st.selectedRx || (b.back === null && !strip(st.mix, b.tx).mute);
  if (!heard && spare(b.tx) && Math.abs(tune.dialOf(b.tx) - b.hz) < 1) {
    if (!b.back) st.send({ case: 'receiverDelete', value: { receiverId: b.tx } } as never);
    else if (b.back.freqMhz !== undefined) {
      const { freqMhz, ...rest } = b.back;
      tune.tuneTo(b.tx, Number(freqMhz) / 1000, rest);
    }
  }
  return true;
}
/** The receiver tuned away to another band, or closed: a spot's split comes off, rather than transmit on the band left. */
useStore.subscribe((s, p) => {
  if (s.receivers === p.receivers || !bySpot || s.txRx !== bySpot.tx) return;
  const r = s.receivers[bySpot.rx];
  const on = r ? bandOf(xvtrctl.shown(Number(r.params?.freqMhz ?? 0n) / 1000)) : '';
  if (on === bySpot.band) bySpot.there = true;
  else if ((bySpot.there || !r) && undoSpotSplit()) notify('Split off: you’ve left the band it was on');
});

N.registerAction('split.undo', () => {
  if (undoSpotSplit()) notify('Split off: transmitting where you listen');
  else if (splitBySpot()) throw new Error('Not while transmitting');
});
