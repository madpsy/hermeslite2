// Diversity from the app's side: each diversity receiver's state as the server last sent it, and its log as it came;
// a receiver's settings changed (ReceiverUpdate, the whole Diversity message); Null now, Peak now and Reset; turning
// it on (through the wiring dialog first when the radio has no partner); pairing two radios with the wiring
// confirmed (and their clock settings set to it, if asked); each receiver's last minute (engine/divhist.ts); the
// Diversity panel opened (in the dock, docked, floating or in a window of its own; over the page without a dock).

import { create as protoCreate } from '@bufbuild/protobuf';
import { create } from 'zustand';
import { notify, useStore } from '../store';
import * as D from '../engine/diversity';
import * as H from '../engine/divhist';
import * as W from '../engine/divpair';
import { DivActionKind, DivAuto, ReceiverParamsSchema, type DiversityState } from '../wire/gen/control_pb';

export interface LogLine {
  at: number;
  text: string;
}

/** The log kept per receiver (lines). */
export const LOG_MAX = 300;

interface DivStore {
  /** Each diversity receiver's state, as last sent. */
  states: Record<number, DiversityState>;
  /** Each one's log, oldest first (the server sends what happened since its last state). */
  logs: Record<number, LogLine[]>;
  /** The Diversity panel open over the page (no dock: a phone). */
  sheet: boolean;
  /** The wiring dialog: for which receiver (null: from nowhere in particular), and whether diversity goes on once
   * it's confirmed; asked from the main page ('main'), or from the Diversity panel in a window of its own ('view',
   * shown there). */
  wiring: { rx: number | null; enable: boolean; from: 'main' | 'view' } | null;
}

export const useDiv = create<DivStore>(() => ({ states: {}, logs: {}, sheet: false, wiring: null }));

/** Each receiver's last minute (not in the store: it changes with every state, which redraws what shows it). */
const hist = new Map<number, H.Sample[]>();
export const historyOf = (rx: number): readonly H.Sample[] => hist.get(rx) ?? [];

/** A log, a state's lines added (stamped as they came), the oldest let go past the limit. */
export function appendLog(log: LogLine[] | undefined, lines: readonly string[], at: number): LogLine[] {
  const cur = log ?? [];
  if (!lines.length) return cur;
  const next = [...cur, ...lines.map((text) => ({ at, text }))];
  return next.length > LOG_MAX ? next.slice(next.length - LOG_MAX) : next;
}

export function onState(s: DiversityState): void {
  const st = useDiv.getState();
  const logs = s.log.length ? { ...st.logs, [s.receiverId]: appendLog(st.logs[s.receiverId], s.log, Date.now()) } : st.logs;
  const ring = hist.get(s.receiverId) ?? [];
  hist.set(s.receiverId, H.push(ring, H.sampleOf(s, performance.now() / 1000)));
  useDiv.setState({ states: { ...st.states, [s.receiverId]: s }, logs });
}

/** The receiver went: its state, log, history and dialog with it. */
export function gone(rx: number): void {
  const st = useDiv.getState();
  hist.delete(rx);
  const { [rx]: _s, ...states } = st.states;
  const { [rx]: _l, ...logs } = st.logs;
  useDiv.setState({ states, logs, wiring: st.wiring?.rx === rx ? null : st.wiring });
}

/** The radio went (or the connection): every receiver's. */
export function reset(): void {
  hist.clear();
  useDiv.setState({ states: {}, logs: {}, wiring: null });
}

export function clearLog(rx: number): void {
  const { [rx]: _l, ...logs } = useDiv.getState().logs;
  useDiv.setState({ logs });
}

/** The receiver's settings changed. */
export function setDiv(rx: number, patch: Partial<D.DivSettings>): void {
  const st = useStore.getState();
  const r = st.receivers[rx];
  if (!r) return;
  const diversity = D.divParams(r.params?.diversity, patch);
  st.send({ case: 'receiverUpdate', value: { receiverId: rx, params: protoCreate(ReceiverParamsSchema, { diversity }) } } as never);
  // (off: what it said is old news)
  if (patch.on === false) {
    const { [rx]: _s, ...states } = useDiv.getState().states;
    hist.delete(rx);
    useDiv.setState({ states });
  }
}

/** Null now, Peak now, Reset: each sets the weight once (combining then stops adjusting by itself, the weight kept
 * until changed). */
export function act(rx: number, action: DivActionKind): void {
  const d = D.settingsOf(useStore.getState().receivers[rx]?.params?.diversity);
  // (Null while keeping the null, Peak while keeping the peak: only the action; else adjusting stops, the weight kept)
  const same = (action === DivActionKind.DIV_NULL_NOW && d.auto === DivAuto.DIV_NULL) || (action === DivActionKind.DIV_PEAK_NOW && d.auto === DivAuto.DIV_PEAK);
  if (!same && (d.auto !== DivAuto.DIV_OFF || d.manual || d.hold)) setDiv(rx, { auto: DivAuto.DIV_OFF, manual: false, hold: false });
  useStore.getState().send({ case: 'diversityAction', value: { receiverId: rx, action } } as never);
}

/** This page may pair radios (a radio setting: signed in, or on this computer). */
export const canPair = (): boolean => useStore.getState().access === 'full';

/** The radio a receiver is on: the one this page holds, or (a receiver on another HL2) that radio; with no receiver,
 * the one this page holds. Diversity pairs it with its own partner. */
export function radioOf(rx: number | null | undefined): number | null {
  const st = useStore.getState();
  const r = rx != null ? st.receivers[rx] : undefined;
  return r?.radioRx?.radioId || st.bound;
}

/** The receiver's radio (the one this page holds, with none) and its partner, if paired. */
export function pairNow(rx?: number | null): { partner: number; wiring: string } | null {
  const st = useStore.getState();
  return W.pairOf(st.divPairs, st.radios, radioOf(rx));
}

/** Diversity on: at once when the receiver's radio has a partner; else the wiring dialog first (on once it's
 * confirmed). */
export function turnOn(rx: number, from: 'main' | 'view' = 'main'): void {
  // (an RSPduo's tuner: the other tuner is its partner, nothing to pair)
  if (D.usbPairable(useStore.getState().receivers[rx]?.usbRx?.key)) return setDiv(rx, { on: true, partnerRadioId: 0 });
  if (pairNow(rx)) return setDiv(rx, { on: true, partnerRadioId: 0 });
  if (!canPair()) {
    notify('Diversity needs a second radio paired with this one: sign in (or use this computer) to pair them');
    return;
  }
  useDiv.setState({ wiring: { rx, enable: true, from } });
}

export function openWiring(rx: number | null, from: 'main' | 'view' = 'main'): void {
  useDiv.setState({ wiring: { rx, enable: false, from } });
}

export function closeWiring(): void {
  useDiv.setState({ wiring: null });
}

/** Requests whose failure is said as a pairing's. */
const pending = new Set<number>();

/** Two radios paired with the wiring confirmed; their clock settings changed to it if `clocks` (RadioClockSet); the
 * receiver's diversity on, if the dialog was opened for that. The receiver's partner is "the paired one" (0): the
 * server takes these in order, so the pair is there before the receiver asks for it. */
export function confirmPair(a: number, b: number, wiring: string, clocks: W.ClockChange[]): void {
  const st = useStore.getState();
  const req = st.send({ case: 'divPairSet', value: { radioA: a, radioB: b, wiring } } as never);
  if (req >= 0) pending.add(req);
  for (const c of clocks) st.send({ case: 'radioClockSet', value: { radioId: c.radioId, clockIn: c.clockIn, clockOut: c.clockOut } } as never);
  const w = useDiv.getState().wiring;
  if (w?.enable && w.rx !== null) setDiv(w.rx, { on: true, partnerRadioId: 0 });
  closeWiring();
}

/** The pair undone (DivPairSet with no wiring). */
export function unpair(a: number, b: number): void {
  const req = useStore.getState().send({ case: 'divPairSet', value: { radioA: a, radioB: b, wiring: '' } } as never);
  if (req >= 0) pending.add(req);
  closeWiring();
}

/** An error for one of the pairings: said as such (true), else not ours. */
export function onError(reqId: number, message: string): boolean {
  if (!pending.delete(reqId)) return false;
  notify(`The radios couldn't be paired: ${message}`);
  return true;
}

/** Opens the Diversity panel where it lives (the dock sets this: docked, floating or in its own window); without one,
 * over the page. */
let opener: () => boolean = () => false;
export function setOpener(f: () => boolean): void {
  opener = f;
}

/** The Diversity panel for receiver `rx`: it follows the selected receiver, so `rx` is selected. */
export function open(rx: number): void {
  if (useStore.getState().receivers[rx]) useStore.getState().set({ selectedRx: rx });
  if (!opener()) useDiv.setState({ sheet: true });
}

/** Over the page: closed. */
export function closeSheet(): void {
  useDiv.setState({ sheet: false });
}
