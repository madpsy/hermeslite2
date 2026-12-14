// The page's side of hardware controllers: Web MIDI and WebHID opened, each control's moves read, and carried out as
// its binding says (the same changes the controls and keys make). The last control touched is kept for binding it.

import { useStore } from '../store';
import * as C from '../engine/controllers';
import { run, type ActionContext } from './actions';
import * as tune from './tunectl';

let ctx: ActionContext | null = null;
/** The keyboard's action context (the band buttons' stacking), for bands from a controller. */
export function setContext(c: ActionContext): void {
  ctx = c;
}

export function setBindings(bindings: C.Binding[]): void {
  const c = { ...useStore.getState().ctl, bindings };
  C.save({ midi: c.midi, bindings });
  useStore.setState({ ctl: c });
}

// What each unbound CC has sent lately: to tell a knob from a fader before it's bound.
const seen = new Map<string, { values: number[]; at: number }>();

function kindOf(id: string): { kind: C.Kind; enc?: C.Enc } | undefined {
  const b = useStore.getState().ctl.bindings.find((x) => x.input === id);
  if (b) return { kind: b.kind, enc: b.enc };
  const s = seen.get(id);
  return s && s.values.length >= 3 ? C.classify(s.values) : undefined;
}

function note(id: string, v: number): void {
  const now = performance.now();
  let s = seen.get(id);
  if (!s || now - s.at > 1500) s = { values: [], at: now };
  s.values.push(v);
  if (s.values.length > 12) s.values.shift();
  s.at = now;
  seen.set(id, s);
}

/** The last control touched (for the dialog), with what it seems to be. */
export interface Touched {
  input: C.Input;
  enc?: C.Enc;
  at: number;
}

// The shuttle: tunes on while it's turned.
let shuttle = { rate: 0, timer: 0 };
function setShuttle(rate: number): void {
  shuttle.rate = rate;
  if (rate && !shuttle.timer)
    shuttle.timer = window.setInterval(() => {
      const sel = useStore.getState().selectedRx;
      if (!shuttle.rate) {
        window.clearInterval(shuttle.timer);
        shuttle = { rate: 0, timer: 0 };
      } else if (sel !== null) tune.tuneSteps(sel, shuttle.rate);
    }, 100);
}

/** One control's move: noted for binding, then done as bound. */
export function handle(e: C.Event): void {
  const st = useStore.getState();
  const b = st.ctl.bindings.find((x) => x.input === e.id);
  const k = kindOf(e.id);
  useStore.setState({ ctlLast: { input: { id: e.id, name: e.name, kind: k?.kind ?? e.kind }, enc: k?.enc, at: Date.now() } });
  // (a PTT input's release always goes through, whatever else is going on: nothing may stay keyed)
  if (b?.target.t === 'ptt' && e.kind === 'button' && !e.down) {
    pttUp(e.id);
    return;
  }
  // (while binding, the dialog is open: a control does nothing but show itself)
  if (!b || st.ctlOpen || st.bound === null) return;
  const sign = b.invert ? -1 : 1;
  const sel = st.selectedRx;
  if (e.kind === 'knob') {
    const d = e.delta * sign;
    switch (b.target.t) {
      case 'vfo':
        if (sel !== null) tune.tuneSteps(sel, d);
        break;
      case 'volume':
        st.set({ volume: Math.max(0, Math.min(1, st.volume + d * 0.02)) });
        break;
      case 'filter':
        for (let i = 0; i < Math.min(5, Math.abs(d)); i++) run(d > 0 ? 'filter.wider' : 'filter.narrower', ctx!);
        break;
      case 'band':
        ctx?.band(Math.sign(d));
        break;
    }
  } else if (e.kind === 'fader') {
    const v = b.invert ? 1 - e.value : e.value;
    if (b.target.t === 'volume') st.set({ volume: v });
    else if (b.target.t === 'shuttle') setShuttle(C.shuttleRate(v));
  } else {
    if (b.target.t === 'ptt') {
      // (the space bar's PTT: the same rules, CW's key included)
      if (e.down && !pttDown.has(e.id)) {
        pttDown.add(e.id);
        window.dispatchEvent(new KeyboardEvent('keydown', { code: 'Space', key: ' ' }));
      }
    } else if (b.target.t === 'action' && e.down && ctx) {
      run(b.target.id, ctx);
    }
  }
}

/** PTT inputs held down now: released by their own button-up, or all at once when a device goes. */
const pttDown = new Set<string>();
function pttUp(id: string): void {
  if (!pttDown.delete(id)) return;
  if (pttDown.size === 0) window.dispatchEvent(new KeyboardEvent('keyup', { code: 'Space', key: ' ' }));
}
/** A device went (unplugged, closed): whatever PTT it held is let go. */
export function releaseAll(): void {
  if (pttDown.size === 0) return;
  pttDown.clear();
  window.dispatchEvent(new KeyboardEvent('keyup', { code: 'Space', key: ' ' }));
}

// ---------------------------------------------------------------------------------------------------------------
// MIDI

let midi: MIDIAccess | null = null;

function listDevices(): void {
  const names: string[] = [];
  if (midi) for (const i of midi.inputs.values()) if (i.state === 'connected') names.push(i.name ?? 'MIDI');
  for (const d of hids) names.push(d.productName || 'HID');
  useStore.setState({ ctlDevices: names });
}

function wireMidi(): void {
  if (!midi) return;
  for (const i of midi.inputs.values()) {
    i.onmidimessage = (m) => {
      if (!m.data) return;
      const d = m.data;
      if ((d[0]! & 0xf0) === 0xb0) note(`midi:${(i.name ?? 'MIDI').replace(/:/g, ' ')}:cc:${(d[0]! & 0x0f) + 1}:${d[1]}`, d[2]!);
      const e = C.fromMidi(d, i.name ?? 'MIDI', kindOf);
      if (e) handle(e);
    };
  }
  listDevices();
}

export function midiSupported(): boolean {
  return typeof navigator !== 'undefined' && 'requestMIDIAccess' in navigator;
}

/** MIDI on (asks the browser's permission the first time) or off; remembered. Returns why not, or null. */
export async function setMidi(on: boolean): Promise<string | null> {
  const c = { ...useStore.getState().ctl, midi: on };
  C.save({ midi: on, bindings: c.bindings });
  useStore.setState({ ctl: c });
  if (!on) {
    if (midi) for (const i of midi.inputs.values()) i.onmidimessage = null;
    midi = null;
    releaseAll();
    listDevices();
    return null;
  }
  if (!midiSupported()) return 'This browser has no MIDI (Chrome, Edge and Firefox do)';
  try {
    midi = await navigator.requestMIDIAccess({ sysex: false });
    midi.onstatechange = (ev) => {
      if ((ev as MIDIConnectionEvent).port?.state === 'disconnected') releaseAll();
      wireMidi();
    };
    wireMidi();
    return null;
  } catch (e) {
    useStore.setState({ ctl: { ...useStore.getState().ctl, midi: false } });
    return `MIDI: ${(e as Error).message}`;
  }
}

// ---------------------------------------------------------------------------------------------------------------
// HID (WebHID: Chrome and Edge; its types, as far as used here)

interface HIDDevice {
  opened: boolean;
  vendorId: number;
  productId: number;
  productName: string;
  open(): Promise<void>;
  oninputreport: ((e: { data: DataView }) => void) | null;
}
interface HID {
  requestDevice(o: { filters: { vendorId: number; productId?: number }[] }): Promise<HIDDevice[]>;
  getDevices(): Promise<HIDDevice[]>;
  onconnect: ((e: { device: HIDDevice }) => void) | null;
  ondisconnect: ((e: { device: HIDDevice }) => void) | null;
}
const hidApi = (): HID => (navigator as unknown as { hid: HID }).hid;

const hids: HIDDevice[] = [];

export function hidSupported(): boolean {
  return typeof navigator !== 'undefined' && 'hid' in navigator;
}

async function openHid(d: HIDDevice): Promise<void> {
  if (hids.includes(d)) return;
  if (!d.opened) await d.open();
  const s: C.HidState = {};
  d.oninputreport = (r) => {
    for (const e of C.fromHid(d.vendorId, d.productId, new Uint8Array(r.data.buffer, r.data.byteOffset, r.data.byteLength), s)) handle(e);
  };
  hids.push(d);
  // A knob new to this browser: its usual bindings, unless the operator has bound its controls.
  const st = useStore.getState().ctl;
  const defaults = C.hidDefaults(d.vendorId);
  if (defaults.length && !st.bindings.some((b) => defaults.some((x) => x.input === b.input))) setBindings([...st.bindings, ...defaults]);
  listDevices();
}

/** Ask for a tuning knob (the browser's chooser: needs a click). */
export async function addHid(): Promise<string | null> {
  if (!hidSupported()) return 'This browser has no WebHID (Chrome and Edge do)';
  try {
    const ds = await hidApi().requestDevice({ filters: C.HID_FILTERS });
    for (const d of ds) await openHid(d);
    return ds.length ? null : 'No knob chosen';
  } catch (e) {
    return `HID: ${(e as Error).message}`;
  }
}

/** Open what this page may use already (MIDI if it was on, knobs allowed before); returns the stop. */
export function start(): () => void {
  if (useStore.getState().ctl.midi) void setMidi(true);
  if (hidSupported()) {
    void hidApi().getDevices().then((ds) => ds.forEach((d) => void openHid(d).catch(() => undefined)));
    hidApi().onconnect = (e) => void openHid(e.device).catch(() => undefined);
    hidApi().ondisconnect = (e) => {
      const i = hids.indexOf(e.device);
      if (i >= 0) hids.splice(i, 1);
      releaseAll();
      listDevices();
    };
  }
  return () => {
    if (midi) for (const i of midi.inputs.values()) i.onmidimessage = null;
    for (const d of hids) d.oninputreport = null;
    releaseAll();
    setShuttle(0);
  };
}
