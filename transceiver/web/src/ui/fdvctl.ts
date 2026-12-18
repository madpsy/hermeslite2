// FreeDV Reporter (qso.freedv.org) in the page, through the server (report/freedv.rs): the list of stations on air
// while the RADE panel shows or a receiver is in RADE, and this page's part in the station's report: shown as on air
// while a receiver is in RADE (and the operator hasn't hidden it), at that receiver's frequency, with the message
// set; and each station the decoder hears. Whether the station reports at all is the session's (Station:
// FreeDV Reporter), decided by the server.

import { create } from 'zustand';
import { create as make } from '@bufbuild/protobuf';
import { useStore } from '../store';
import { FreedvHeardSchema, FreedvStateSchema, Mode, type FreedvStation, type FreedvStations } from '../wire/gen/control_pb';
import * as P from '../engine/prefs';
import * as D from '../engine/dock';
import * as R from '../engine/rade/runs';
import { useDock } from './Dock';
import * as xvtrctl from './xvtrctl';
import * as tune from './tunectl';

interface FdvStore {
  list: { connected: boolean; reporting: boolean; error: string; stations: FreedvStation[] } | null;
  showUs: boolean;
  message: string;
}

export const useFdv = create<FdvStore>(() => ({ list: null, showUs: P.get('radeShowUs'), message: P.get('radeMessage') }));

/** The server's list. */
export function take(m: FreedvStations): void {
  useFdv.setState({ list: { connected: m.connected, reporting: m.reporting, error: m.error, stations: m.stations } });
}

export function setShowUs(on: boolean): void {
  P.put('radeShowUs', on);
  useFdv.setState({ showUs: on });
  sync();
}

export function setMessage(m: string): void {
  const v = m.slice(0, 100);
  P.put('radeMessage', v);
  useFdv.setState({ message: v });
  sync();
}

/** The receiver whose frequency is reported: the selected one if it's in RADE, else the first in RADE. */
export function radeReceiver(): number | null {
  const st = useStore.getState();
  const rade = Object.keys(st.receivers)
    .map(Number)
    .filter((id) => st.receivers[id]?.params?.mode === Mode.RADE)
    .sort((a, b) => a - b);
  if (st.selectedRx !== null && rade.includes(st.selectedRx)) return st.selectedRx;
  return rade[0] ?? null;
}

let last = '';

/** The page's part now, sent if it changed (and again after a reconnect). */
export function sync(): void {
  const st = useStore.getState();
  if (!st.connected) {
    last = '';
    return;
  }
  const l = useDock.getState().layout;
  const rx = radeReceiver();
  const panel = D.visible(l, 'rade') || D.inWindow(l, 'rade');
  const f = useFdv.getState();
  const freqHz = rx === null ? 0 : Math.round(xvtrctl.shown(tune.dialOf(rx)));
  const state = { watch: panel || rx !== null, shown: rx !== null && f.showUs, freqHz: BigInt(Math.max(0, freqHz)), transmitting: false, message: f.message };
  const key = JSON.stringify({ ...state, freqHz: freqHz });
  if (key === last) return;
  // (done with it: the list forgotten too)
  if (!state.watch && last === '') return;
  last = state.watch ? key : '';
  st.send({ case: 'freedvState', value: make(FreedvStateSchema, state) });
  if (!state.watch) useFdv.setState({ list: null });
}

let started = false;

/** Kept in step with the receivers, the panel, the connection; the stations heard reported. */
export function start(): void {
  if (started) return;
  started = true;
  useStore.subscribe((s, p) => {
    if (s.connected !== p.connected && !s.connected) last = '';
    if (s.receivers !== p.receivers || s.selectedRx !== p.selectedRx || s.connected !== p.connected || s.xvtr !== p.xvtr) sync();
  });
  useDock.subscribe((s, p) => s.layout !== p.layout && sync());
  R.onCall((_rx, call, snr) => {
    if (last) useStore.getState().send({ case: 'freedvHeard', value: make(FreedvHeardSchema, { callsign: call, snr }) });
  });
  // (in sync with no callsign read: an empty report about once a second, as FreeDV sends)
  setInterval(() => {
    if (!last) return;
    const rx = radeReceiver();
    const s = rx === null ? undefined : R.useRade.getState().status[rx];
    if (s?.sync && Number.isFinite(s.snr)) useStore.getState().send({ case: 'freedvHeard', value: make(FreedvHeardSchema, { callsign: '', snr: s.snr }) });
  }, 1000);
}
