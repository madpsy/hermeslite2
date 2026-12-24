// The page's side of hardware controllers: Web MIDI and WebHID opened, each control's moves read (engine/midi.ts:
// notes, CCs, 14-bit CCs, NRPN, pitch bend, aftertouch) and carried out as its binding says (the catalogue's
// handlers, ui/ctltargets.ts: the same changes the controls and keys make) in the device's layer, on its deck's
// receiver, fine while its jog wheel is touched; a button's hold and double press told apart (engine/press.ts).
// What a controller shows goes back to it: LEDs following what their binding is (or one of the E-Coder's states),
// rings following a value, meters on level LEDs, rate-limited. The last control touched is kept for binding it.
// Controllers plugged into the server computer come here too: their moves as the server forwards them (CtlInput),
// bound and carried out the same way, and what they show sent back (CtlOut). The E-Coder: ui/ecoderctl.ts; the
// RC-28: ui/rc28ctl.ts; the TM-2: ui/tm2ctl.ts.

import { useStore } from '../store';
import * as C from '../engine/controllers';
import * as desktop from '../engine/desktop';
import * as windows from '../engine/windows';
import * as M from '../engine/midi';
import * as E from '../engine/ecoder';
import * as V from '../engine/vfos';
import { Presser, type Which } from '../engine/press';
import type { Bound } from '../engine/catalogue';
import type { ActionContext } from './actions';
import * as ctlstate from './ctlstate';
import * as ctltargets from './ctltargets';
import * as ecoderctl from './ecoderctl';
import * as rc28ctl from './rc28ctl';
import * as tm2ctl from './tm2ctl';
import { HID_FILTER as ECODER_FILTER } from '../engine/ecoder';
import { HID_FILTER as RC28_FILTER } from '../engine/rc28';
import { HID_FILTER as TM2_FILTER } from '../engine/tm2';

/** The keyboard's action context (the band buttons' stacking), for bands from a controller. */
export function setContext(c: ActionContext): void {
  ctltargets.setContext(c);
}

function put(p: Partial<C.Saved>): void {
  const c = { ...useStore.getState().ctl, ...p };
  C.save(c);
  useStore.setState({ ctl: c });
  pressers.clear();
  limiter.reset();
}

export function setBindings(bindings: C.Binding[]): void {
  put({ bindings });
  sendKeyer();
}

export function setMeters(meters: C.MeterOut[]): void {
  put({ meters });
}

/** A device's bindings and meters from a profile's text, in place of its own (throws: not a profile). */
export function importProfile(device: string, text: string): void {
  const s = C.importProfile(useStore.getState().ctl, device, text);
  put({ bindings: s.bindings, meters: s.meters });
  sendKeyer();
}

// What each unbound CC has sent lately: to tell a knob from a fader before it's bound.
const seen = new Map<string, { values: number[]; at: number }>();

function kindOf(id: string): M.Ctl | undefined {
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

/** Each device's parser (14-bit pairs and NRPN state are a device's), by where it's read. */
const parsers = new Map<string, M.Parser>();
function parserFor(key: string, name: string): M.Parser {
  let p = parsers.get(key);
  if (!p) parsers.set(key, (p = new M.Parser(name, kindOf)));
  return p;
}

/** One MIDI message from a device: noted (for learning a CC), read, handled. */
export function midiIn(key: string, name: string, data: ArrayLike<number>): void {
  const d = Array.from(data);
  if ((d[0]! & 0xf0) === 0xb0 && d[1]! < 96) note(`midi:${name.replace(/:/g, ' ')}:cc:${(d[0]! & 0x0f) + 1}:${d[1]}`, d[2]!);
  for (const e of parserFor(key, name).read(d)) handle(e);
}

/** The last control touched (for the dialog), with what it seems to be. */
export interface Touched {
  input: C.Input;
  enc?: C.Enc;
  at: number;
}

/** What each button's press did (its release goes to the same, whatever the layer is by then), by key. */
const downs = new Map<string, { b: Bound; c: Partial<ctltargets.Ctx> }>();
const pressers = new Map<string, Presser>();
/** Jog wheels' touch-sensitive tops held now. */
const touched = new Set<string>();

function ctxOf(b: C.Binding, device: string, extra: Partial<ctltargets.Ctx> = {}): Partial<ctltargets.Ctx> {
  const st = useStore.getState();
  const rx = b.deck ? (V.order(Object.keys(st.receivers).map(Number))[b.deck - 1] ?? null) : st.selectedRx;
  return { rx, device, ...extra, fine: !!extra.fine || ctltargets.fineOf(device) };
}

function down(key: string, b: Bound, c: Partial<ctltargets.Ctx>): void {
  downs.set(key, { b, c });
  ctltargets.button(b, true, key, c);
}
function up(key: string): void {
  const d = downs.get(key);
  downs.delete(key);
  if (d) ctltargets.button(d.b, false, key, d.c);
}

/** One control's move: noted for binding, then done as bound. */
export function handle(e: C.Event): void {
  const st = useStore.getState();
  const device = C.deviceOf(e.id);
  const k = kindOf(e.id);
  if (!e.aux) useStore.setState({ ctlLast: { input: { id: e.id, name: e.name, kind: k?.kind ?? e.kind }, enc: k?.enc, at: Date.now() } });
  // A jog wheel's top: held, its wheel goes fine (or turns only then); let go, it stops.
  if (e.kind === 'button' && st.ctl.bindings.some((b) => b.touch === e.id)) {
    if (e.down) touched.add(e.id);
    else {
      touched.delete(e.id);
      ctltargets.setShuttle(0);
    }
  }
  // (a button's release always goes through, whatever else is going on: nothing may stay keyed)
  if (e.kind === 'button' && !e.down) {
    const p = pressers.get(e.id);
    if (p) p.up();
    else up(e.id);
    return;
  }
  // (while binding, the dialog is open: a control does nothing but show itself)
  if (st.ctlOpen || st.bound === null) return;
  const b = C.bindingFor(st.ctl.bindings, e.id, ctltargets.layerOf(device));
  if (!b) return;
  if (e.kind === 'knob') {
    const t = b.touch ? touched.has(b.touch) : false;
    if (b.touch && b.touchMode === 'only' && !t) return;
    ctltargets.knob(b, b.invert ? -e.delta : e.delta, ctxOf(b, device, { key: e.id, fine: t && b.touchMode !== 'only' }));
  } else if (e.kind === 'fader') ctltargets.fader(b, b.invert ? 1 - e.value : e.value, ctxOf(b, device, { key: e.id }));
  else if (b.second || b.double) {
    let p = pressers.get(e.id);
    const o = { second: !!b.second, double: !!b.double };
    if (!p) {
      const id = e.id;
      const c = ctxOf(b, device, { velocity: e.velocity });
      pressers.set(
        id,
        (p = new Presser(o, (w: Which, d: boolean) => {
          const key = w === 'main' ? id : `${id}#${w}`;
          const now = C.bindingFor(useStore.getState().ctl.bindings, id, ctltargets.layerOf(device));
          const what = w === 'second' ? now?.second : w === 'double' ? now?.double : now;
          if (!d) up(key);
          else if (what) down(key, { fn: what.fn, map: what.map }, c);
        })),
      );
    } else p.set(o);
    p.down();
  } else down(e.id, b, ctxOf(b, device, { velocity: e.velocity }));
}

/** A device went (unplugged, closed), the page hid, the link dropped: whatever controls held is let go. */
export function releaseAll(): void {
  for (const p of pressers.values()) p.cancel();
  pressers.clear();
  downs.clear();
  touched.clear();
  ctltargets.releaseAll();
}

/** A control of a device on the server computer, forwarded to this page (it applies that device). */
export function serverInput(device: string, data: Uint8Array): void {
  const d = useStore.getState().ctlServer?.devices.find((x) => x.id === device);
  if (!d) return;
  if (d.kind === 'ecoder') ecoderctl.serverReport(device, data);
  else if (d.kind === 'rc28') rc28ctl.serverReport(device, data);
  else if (d.kind === 'tm2') tm2ctl.serverReport(device, data);
  else if (d.kind === 'midi') midiIn(device, d.name, data);
}

/** The server's list of its controllers. */
export function serverDevices(v: { devices: { id: string; kind: string; name: string; radio: string; radioName: string; here: boolean; applying: boolean }[]; available: boolean; error: string }): void {
  const was = useStore.getState().ctlServer;
  // (a MIDI device this page applied, gone or applied elsewhere: what it held is let go)
  if (was?.devices.some((d) => d.applying && d.kind === 'midi' && !v.devices.some((x) => x.id === d.id && x.applying))) releaseAll();
  useStore.setState({ ctlServer: { devices: v.devices as never, available: v.available, error: v.error } });
  ecoderctl.serverDevices(v.devices);
  rc28ctl.serverDevices(v.devices);
  tm2ctl.serverDevices(v.devices);
  limiter.reset();
  sendKeyer();
}

/** Take a device of the server's for this page's radio, or let it go. */
export function assign(device: string, on: boolean): void {
  useStore.getState().send({ case: 'ctlAssign', value: { device, on } } as never);
}

/** The MIDI controls bound to PTT, as the server keys them on a device of its own ("note:1:36", "cc:1:64"). */
export function midiPtt(): { control: string; toggle: boolean }[] {
  const out: { control: string; toggle: boolean }[] = [];
  const st = useStore.getState();
  const mine = (st.ctlServer?.devices ?? []).filter((d) => d.kind === 'midi' && d.applying);
  for (const b of st.ctl.bindings) {
    if (b.kind !== 'button' || b.layer || b.second || b.double || b.fn !== 'tx.ptt') continue;
    const p = M.idParts(b.input);
    const d = p && mine.find((x) => x.name.replace(/:/g, ' ') === p.device);
    if (d && (p.type === 'note' || p.type === 'cc')) out.push({ control: `${d.id}/${p.type}:${p.ch}:${p.n}`, toggle: b.map.m === 'toggle' });
  }
  return out;
}

/** The server keys PTT from its devices' controls as this page's bindings say: the MIDI ones here, the RC-28's and
 * the TM-2's from theirs. Sent with the E-Coder's footswitch and paddle (one message: the server's keyer settings). */
export function sendKeyer(): void {
  ecoderctl.sendKeyer();
}
ctlstate.offerPtt(midiPtt);

// ---------------------------------------------------------------------------------------------------------------
// Back to the controller: LEDs, rings, meters

const limiter = new M.OutLimiter(50);
let outTimer: ReturnType<typeof setInterval> | null = null;

/** Where a device's messages go: this browser's MIDI output of its name, or the server's device applied here. */
function sendTo(device: string, msgs: number[][]): void {
  if (!msgs.length) return;
  const name = device.slice(device.indexOf(':') + 1);
  if (midi) for (const o of midi.outputs.values()) if ((o.name ?? 'MIDI').replace(/:/g, ' ') === name && o.state === 'connected') for (const m of msgs) o.send(m);
  const st = useStore.getState();
  for (const d of st.ctlServer?.devices ?? [])
    if (d.kind === 'midi' && d.applying && d.name.replace(/:/g, ' ') === name) st.send({ case: 'ctlOut', value: { device: d.id, data: new Uint8Array(msgs.flat()) } } as never);
}

/** The messages for what each binding's LED and each meter show now (the tests' seam: no device needed). */
export function feedback(s: C.Saved, blinkOn: boolean, layerOf: (device: string) => number = ctltargets.layerOf): { to: string; msgs: number[][] }[] {
  const out: { to: string; msgs: number[][] }[] = [];
  let state: E.Lit | null = null;
  for (const b of s.bindings) {
    if (!b.led) continue;
    const device = C.deviceOf(b.input);
    if (C.bindingFor(s.bindings, b.input, layerOf(device)) !== b) continue;
    const to = b.led.to ?? b.input;
    const c = ctxOf(b, device);
    let msgs: number[][] | null;
    if (b.led.when === 'value') msgs = M.out(to, ctltargets.placeFor(b, c) ?? 0);
    else {
      let lit: boolean;
      if (b.led.when === 'fn') lit = ctltargets.litFor(b, c);
      else lit = E.shows(b.led.when as E.LedWhat, (state ??= ctlstate.lit()));
      msgs = M.led(to, lit && (!b.led.blink || blinkOn), b.led.on ?? 127, b.led.off ?? 0);
    }
    if (msgs) out.push({ to, msgs });
  }
  for (const m of s.meters) {
    const w = C.METER_WHATS.find((x) => x.v === m.what)!;
    const msgs = M.out(m.to, M.meterValue(ctlstate.meter(m.what), w.lo, w.hi, m.segments ?? 0));
    if (msgs) out.push({ to: m.to, msgs });
  }
  return out;
}

function refreshOut(): void {
  sendKeyer();
  const s = useStore.getState().ctl;
  if (!s.meters.length && !s.bindings.some((b) => b.led)) return;
  const now = performance.now();
  const byDev = new Map<string, number[][]>();
  for (const { to, msgs } of feedback(s, Math.floor(now / 400) % 2 === 0)) {
    const m = limiter.offer(to, msgs, now);
    if (m) byDev.set(C.deviceOf(to), [...(byDev.get(C.deviceOf(to)) ?? []), ...m]);
  }
  for (const [dev, msgs] of byDev) sendTo(dev, msgs);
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
    const name = i.name ?? 'MIDI';
    i.onmidimessage = (m) => m.data && midiIn(`here:${name}`, name, m.data);
  }
  limiter.reset();
  listDevices();
}

export function midiSupported(): boolean {
  return typeof navigator !== 'undefined' && 'requestMIDIAccess' in navigator;
}

/** MIDI on (asks the browser's permission the first time) or off; remembered. Returns why not, or null. */
export async function setMidi(on: boolean): Promise<string | null> {
  put({ midi: on });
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
  for (const [is, attach] of [
    [ecoderctl.isEcoder, ecoderctl.attach],
    [rc28ctl.isRc28, rc28ctl.attach],
    [tm2ctl.isTm2, tm2ctl.attach],
  ] as const) {
    if (!is(d)) continue;
    await attach(d);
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

/** Opened, tried again for a few seconds if it won't open yet (a reloaded page's device still held by the page it
 * replaced, or a device just plugged in still settling): what fails is said in the console, not dropped silently. */
async function openRetrying(d: HIDDevice, tries = 6): Promise<void> {
  for (let i = 1; ; i++) {
    try {
      await openHid(d);
      return;
    } catch (e) {
      if (i >= tries) {
        console.warn(`controllers: ${d.productName?.trim() || 'a HID device'} wouldn’t open: ${(e as Error).message}`);
        return;
      }
      await new Promise((r) => setTimeout(r, 500 * i));
    }
  }
}

async function ask(filters: { vendorId: number; productId?: number }[], what: string): Promise<string | null> {
  if (!hidSupported()) return 'This browser has no WebHID (Chrome and Edge do; Firefox and Safari don’t)';
  try {
    const ds = await hidApi().requestDevice({ filters });
    for (const d of ds) await openHid(d);
    return ds.length ? null : `No ${what} chosen`;
  } catch (e) {
    return `HID: ${(e as Error).message}`;
  }
}

/** Ask for a tuning knob, an E-Coder, an RC-28 or a TM-2 (the browser's chooser: needs a click). */
export const addHid = () => ask(C.HID_FILTERS, 'knob');
export const addEcoder = () => ask([ECODER_FILTER], 'E-Coder');
export const addRc28 = () => ask([RC28_FILTER], 'RC-28');
export const addTm2 = () => ask([TM2_FILTER], 'TM-2');

const DESKTOP_KEY = 'desktop:ptt';

/** Open what this page may use already (MIDI if it was on, knobs allowed before); returns the stop. */
export function start(): () => void {
  if (useStore.getState().ctl.midi) void setMidi(true);
  if (hidSupported()) {
    void hidApi().getDevices().then((ds) => ds.forEach((d) => void openRetrying(d)));
    hidApi().onconnect = (e) => void openRetrying(e.device);
    hidApi().ondisconnect = (e) => {
      const i = hids.indexOf(e.device);
      if (i >= 0) hids.splice(i, 1);
      ecoderctl.detach(e.device);
      rc28ctl.detach(e.device);
      tm2ctl.detach(e.device);
      releaseAll();
      listDevices();
    };
  }
  const stops = [ecoderctl.start(), rc28ctl.start(), tm2ctl.start()];
  outTimer = setInterval(refreshOut, 100);
  // The desktop app's push-to-talk key, as a control's PTT button.
  desktop.key(desktop.bridge(), {
    press: (toggle) => ctltargets.button({ fn: 'tx.ptt', map: { m: toggle ? 'toggle' : 'hold' } }, true, DESKTOP_KEY),
    release: () => ctltargets.release(DESKTOP_KEY),
    may: windows.showing,
  });
  // The page hid: what controls hold is let go (a hidden page's lease stops too).
  const vis = () => document.visibilityState === 'hidden' && releaseAll();
  document.addEventListener('visibilitychange', vis);
  // The link dropped: the same.
  const unsub = useStore.subscribe((s, was) => {
    if (was.connected && !s.connected) releaseAll();
  });
  return () => {
    if (midi) for (const i of midi.inputs.values()) i.onmidimessage = null;
    for (const s of stops) s();
    desktop.bridge()?.onPtt(() => {});
    for (const d of hids) d.oninputreport = null;
    if (outTimer) clearInterval(outTimer);
    outTimer = null;
    document.removeEventListener('visibilitychange', vis);
    unsub();
    releaseAll();
    ctltargets.setShuttle(0);
  };
}
