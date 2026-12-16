// The net scheduler in the page: the session's nets (engine/nets.ts) in the store, one timer armed at the soonest
// reminder (and woken at least each minute, so a computer that slept or a clock that moved is caught up), the
// reminder shown as a banner with Tune now; Tune now tunes the selected receiver as recalling a memory does. Never
// keys the transmitter.

import { notify, useStore } from '../store';
import * as N from '../engine/nets';
import { Mode } from '../wire/gen/control_pb';
import * as tune from './tunectl';
import * as xvtrctl from './xvtrctl';

export function load(): N.Net[] {
  return N.load(localStorage);
}

export function setNets(nets: N.Net[]): void {
  N.save(localStorage, nets);
  useStore.setState({ nets: N.load(localStorage) });
}

/** At most this long asleep: then the next reminder is worked out again against the clock. */
const WAKE_MS = 60_000;

export function run(): () => void {
  useStore.setState({ nets: load() });
  const sched = new N.Scheduler();
  let armed: N.Pending | null = null;
  let timer = 0;
  const arm = () => {
    window.clearTimeout(timer);
    const now = Date.now();
    armed = N.nextReminder(useStore.getState().nets, now);
    // (a hair past the moment, so the next arming looks past it)
    const wait = armed ? Math.min(Math.max(0, armed.reminder - now) + 200, WAKE_MS) : WAKE_MS;
    timer = window.setTimeout(wake, wait);
  };
  const wake = () => {
    const nets = useStore.getState().nets;
    for (const d of sched.due(nets, armed, Date.now())) useStore.setState({ netReminder: { id: d.net.id, occurrence: d.occurrence } });
    arm();
  };
  arm();
  let last = useStore.getState().nets;
  const unsub = useStore.subscribe((st) => {
    if (st.nets === last) return;
    last = st.nets;
    // (a change can bring a reminder sooner: armed again, what's due fired)
    wake();
  });
  return () => {
    window.clearTimeout(timer);
    unsub();
  };
}

const MODE: Record<string, Mode> = { LSB: Mode.LSB, USB: Mode.USB, CWL: Mode.CWL, CWU: Mode.CWU, AM: Mode.AM, SAM: Mode.SAM, FM: Mode.FM };

/** Tune the selected receiver to a net: its frequency, and its mode and filter when the radio has the mode. */
export function tuneNow(n: N.Net): boolean {
  const st = useStore.getState();
  const id = st.selectedRx;
  if (id === null || !st.receivers[id]) {
    notify('Open a receiver to tune to the net');
    return false;
  }
  if (st.locked[id]) {
    notify('That receiver is locked: unlock it to tune to the net');
    return false;
  }
  const m = N.modeOf(n.preset.mode, n.preset.freq);
  const filter = n.preset.rxFilterLow !== 0 || n.preset.rxFilterHigh !== 0 ? { lowHz: n.preset.rxFilterLow, highHz: n.preset.rxFilterHigh } : {};
  if (!tune.jump(id, xvtrctl.toIf(n.preset.freq * 1e6), m ? { mode: MODE[m], ...filter } : {})) return false;
  notify(m || !n.preset.mode ? `Tuned to ${n.name}` : `Tuned to ${n.name} (the radio has no ${n.preset.mode} mode: the mode is as it was)`);
  return true;
}

/** The selected receiver as a net's preset (Capture). */
export function capture(): Partial<N.Preset> | null {
  const st = useStore.getState();
  const p = st.selectedRx !== null ? st.receivers[st.selectedRx]?.params : undefined;
  if (!p) return null;
  const hz = xvtrctl.shown(Number(p.freqMhz) / 1000);
  const name = Object.entries(MODE).find(([, v]) => v === p.mode)?.[0] ?? '';
  return { freq: Math.round(hz) / 1e6, mode: name, rxFilterLow: p.lowHz, rxFilterHigh: p.highHz };
}
