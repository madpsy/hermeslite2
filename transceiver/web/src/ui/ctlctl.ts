// The page's side of hardware controllers: Web MIDI and WebHID opened, each control's moves read, and carried out as
// its binding says (the catalogue's handlers, ui/ctltargets.ts: the same changes the controls and keys make). The
// last control touched is kept for binding it. Controllers plugged into the server computer come here too: their
// moves as the server forwards them (CtlInput), bound and carried out the same way. The E-Coder: ui/ecoderctl.ts.

import { useStore } from '../store';
import * as C from '../engine/controllers';
import type { ActionContext } from './actions';
import * as ctltargets from './ctltargets';
import * as ecoderctl from './ecoderctl';
import { HID_FILTER as ECODER_FILTER } from '../engine/ecoder';

/** The keyboard's action context (the band buttons' stacking), for bands from a controller. */
export function setContext(c: ActionContext): void {
  ctltargets.setContext(c);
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

/** One control's move: noted for binding, then done as bound. */
export function handle(e: C.Event): void {
  const st = useStore.getState();
  const b = st.ctl.bindings.find((x) => x.input === e.id);
  const k = kindOf(e.id);
  useStore.setState({ ctlLast: { input: { id: e.id, name: e.name, kind: k?.kind ?? e.kind }, enc: k?.enc, at: Date.now() } });
  // (a button's release always goes through, whatever else is going on: nothing may stay keyed)
  if (b && e.kind === 'button' && !e.down) {
    ctltargets.button(b.target, false, e.id);
    return;
  }
  // (while binding, the dialog is open: a control does nothing but show itself)
  if (!b || st.ctlOpen || st.bound === null) return;
  if (e.kind === 'knob') ctltargets.knob(b.target, b.invert ? -e.delta : e.delta);
  else if (e.kind === 'fader') ctltargets.fader(b.target, b.invert ? 1 - e.value : e.value);
  else ctltargets.button(b.target, true, e.id);
}

/** A device went (unplugged, closed): whatever PTT it held is let go. */
export function releaseAll(): void {
  ctltargets.releaseAll();
}

/** A control of a device on the server computer, forwarded to this page (it applies that device). */
export function serverInput(device: string, data: Uint8Array): void {
  const d = useStore.getState().ctlServer?.devices.find((x) => x.id === device);
  if (!d) return;
  if (d.kind === 'ecoder') ecoderctl.serverReport(device, data);
  else if (d.kind === 'midi') {
    const e = C.fromMidi(data, d.name, kindOf);
    if (e) handle(e);
  }
}

/** The server's list of its controllers. */
export function serverDevices(v: { devices: { id: string; kind: string; name: string; radio: string; radioName: string; here: boolean; applying: boolean }[]; available: boolean; error: string }): void {
  const was = useStore.getState().ctlServer;
  // (a MIDI device this page applied, gone or applied elsewhere: what it held is let go)
  if (was?.devices.some((d) => d.applying && d.kind === 'midi' && !v.devices.some((x) => x.id === d.id && x.applying))) releaseAll();
  useStore.setState({ ctlServer: { devices: v.devices as never, available: v.available, error: v.error } });
  ecoderctl.serverDevices(v.devices);
}

/** Take a device of the server's for this page's radio, or let it go. */
export function assign(device: string, on: boolean): void {
  useStore.getState().send({ case: 'ctlAssign', value: { device, on } } as never);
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

type HIDDevice = ecoderctl.HidDev;
interface HID {
  requestDevice(o: { filters: { vendorId: number; productId?: number; usagePage?: number }[] }): Promise<HIDDevice[]>;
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
  if (ecoderctl.isEcoder(d)) {
    await ecoderctl.attach(d);
    hids.push(d);
    listDevices();
    return;
  }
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

/** Ask for an E-Coder panel (the browser's chooser: needs a click). */
export async function addEcoder(): Promise<string | null> {
  if (!hidSupported()) return 'This browser has no WebHID (Chrome and Edge do; Firefox and Safari don’t)';
  try {
    const ds = await hidApi().requestDevice({ filters: [ECODER_FILTER] });
    for (const d of ds) await openHid(d);
    return ds.length ? null : 'No E-Coder chosen';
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
      ecoderctl.detach(e.device);
      releaseAll();
      listDevices();
    };
  }
  const stopEcoder = ecoderctl.start();
  // The page hid: what controls hold is let go (a hidden page's lease stops too).
  const vis = () => document.visibilityState === 'hidden' && releaseAll();
  document.addEventListener('visibilitychange', vis);
  return () => {
    if (midi) for (const i of midi.inputs.values()) i.onmidimessage = null;
    stopEcoder();
    for (const d of hids) d.oninputreport = null;
    document.removeEventListener('visibilitychange', vis);
    releaseAll();
    ctltargets.setShuttle(0);
  };
}
