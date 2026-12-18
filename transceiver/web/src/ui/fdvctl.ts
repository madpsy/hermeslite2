// FreeDV Reporter (qso.freedv.org) in the page, through the server (report/freedv.rs): the list of stations on air
// while the RADE panel shows, a receiver is in RADE or its spots are on (Spots: FreeDV Reporter), one list for all
// three: the panel's table and the spots (every station, the source on; else those transmitting, while a receiver
// is in RADE) are made from it; and this page's part in the station's report: shown as on air
// while a receiver is in RADE (and the operator hasn't hidden it), at that receiver's frequency, with the message
// set; and each station the decoder hears. Whether the station reports at all is the session's (Station:
// FreeDV Reporter), decided by the server.

import { create } from 'zustand';
import { create as make } from '@bufbuild/protobuf';
import { useStore } from '../store';
import { FreedvHeardSchema, FreedvStateSchema, Mode, type FreedvStation, type FreedvStations, type TxStatus } from '../wire/gen/control_pb';
import { useTxNow } from '../engine/smeter';
import * as P from '../engine/prefs';
import * as S from '../engine/spots';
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

/** Whether the list is wanted: the panel showing, a receiver in RADE, or the spots on. */
export function wanted(panel: boolean, rade: boolean, spots: boolean): boolean {
  return panel || rade || spots;
}

/** The spots the list makes: every station with the source on, those transmitting while a receiver is in RADE, else
 * none. */
export function spotsOf(list: FdvStore['list'], spotsOn: boolean, rade: boolean, now: number): S.Spot[] {
  if (!list || (!spotsOn && !rade)) return [];
  return S.fromFreedv(list.stations, spotsOn, now);
}

let lastSpots = '';
let spotting = false;

/** The source's spots in step with the list (only when they changed, or when they've gone from the spots: cleared,
 * or the source switched off with RADE's markers still wanted). */
export function syncSpots(): void {
  // (its own change of the spots comes back here)
  if (spotting) return;
  const st = useStore.getState();
  const made = spotsOf(useFdv.getState().list, st.spotCfg.freedv, radeReceiver() !== null, Date.now());
  const k = made.map((s) => `${s.call}|${s.hz}|${s.mode}|${s.comment}`).join(';');
  const had = st.spots.some((s) => s.source === 'freedv');
  if (k === lastSpots && (had || !made.length)) return;
  lastSpots = k;
  spotting = true;
  try {
    useStore.setState({ spots: S.replaceSource(st.spots, 'freedv', made, Date.now()) });
  } finally {
    spotting = false;
  }
}

let last = '';

/** This station transmitting RADE now (keyed, the transmitter in RADE): FreeDV Reporter shows it so, as FreeDV's
 *  program reports its own overs. */
export function transmittingRade(tx: TxStatus | null | undefined): boolean {
  return !!tx && (tx.keyed || tx.ptt) && !!tx.settings?.rade;
}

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
  // (the side its passband is on, as the sideband rule put it: below the carrier, LSB)
  const sideband = rx === null ? '' : (st.receivers[rx]?.params?.highHz ?? 1) <= 0 ? 'LSB' : 'USB';
  const state = {
    watch: wanted(panel, rx !== null, st.spotCfg.freedv),
    shown: rx !== null && f.showUs,
    freqHz: BigInt(Math.max(0, freqHz)),
    transmitting: transmittingRade(useTxNow.getState().st),
    message: f.message,
    mode: R.modeName(R.useRade.getState().version),
    sideband,
  };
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
    if (s.receivers !== p.receivers || s.selectedRx !== p.selectedRx || s.connected !== p.connected || s.xvtr !== p.xvtr || s.spotCfg.freedv !== p.spotCfg.freedv) sync();
    // (a receiver into or out of RADE, the source switched, the spots changed by others: Spots' settings drop a
    // source's spots when it's off)
    if (s.receivers !== p.receivers || s.spotCfg !== p.spotCfg || s.spots !== p.spots) syncSpots();
  });
  useFdv.subscribe((s, p) => s.list !== p.list && syncSpots());
  useDock.subscribe((s, p) => s.layout !== p.layout && sync());
  // (keyed and released: the status comes many times a second, `sync` sends only a change)
  useTxNow.subscribe((s, p) => transmittingRade(s.st) !== transmittingRade(p.st) && sync());
  // (the version changed: the station's mode reported)
  R.useRade.subscribe((s, p) => s.version !== p.version && sync());
  R.onCall((_rx, call, snr, mode) => {
    if (last) useStore.getState().send({ case: 'freedvHeard', value: make(FreedvHeardSchema, { callsign: call, snr, mode }) });
  });
  // (in sync with no callsign read: an empty report about once a second, as FreeDV sends)
  setInterval(() => {
    if (!last) return;
    const rx = radeReceiver();
    const s = rx === null ? undefined : R.useRade.getState().status[rx];
    // (the version locked to: while decoding both, not always the station's)
    const mode = R.modeName(s?.version ?? R.useRade.getState().version);
    if (s?.sync && Number.isFinite(s.snr)) useStore.getState().send({ case: 'freedvHeard', value: make(FreedvHeardSchema, { callsign: '', snr: s.snr, mode }) });
  }, 1000);
}
