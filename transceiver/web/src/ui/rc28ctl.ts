// The page's side of the Icom RC-28: its reports (from this browser's WebHID, or from the server computer where it's
// plugged in there) carried out as its settings say, and its LEDs set from the page's state. The dial goes through
// its binding (the frequency by default); the TX button is PTT (held, or on/off a press) through the same paths and
// guards as the page's own (on the server the server keys it, and it never reaches here); F1 and F2 do their tap's
// binding, or held 600 ms their hold's. Nothing is left keyed when the device goes, the page hides or closes, or its
// link drops. TX's LED is red while the transmitter is keyed; F1's and F2's follow what they do (or a state chosen);
// Link is lit while the page is connected to a radio (blinking while not). Engine: engine/rc28.ts.

import { useStore } from '../store';
import * as R from '../engine/rc28';
import * as E from '../engine/ecoder';
import type { Bound } from '../engine/catalogue';
import { Presser } from '../engine/press';
import * as ctlstate from './ctlstate';
import * as ctltargets from './ctltargets';
import type { HidDev } from './ecoderctl';

const cfg = () => useStore.getState().rc28;

export function setSettings(s: R.Settings): void {
  R.save(s);
  useStore.setState({ rc28: s });
  pressers.clear();
  refresh();
}

/** What the drawing shows: the buttons down, the LEDs lit (0x0F all off), whether one is here. */
export interface View {
  buttons: number;
  leds: number;
  here: string | null;
}
let view: View = { buttons: R.BUTTONS_IDLE, leds: 0x0f, here: null };
const subs = new Set<() => void>();
export const getView = () => view;
export function subscribe(f: () => void): () => void {
  subs.add(f);
  return () => void subs.delete(f);
}
function setView(p: Partial<View>): void {
  view = { ...view, ...p };
  subs.forEach((f) => f());
}

// ---------------------------------------------------------------------------------------------------------------
// The controls

const dials = new Map<string, R.Dial>();
const flush = new Map<string, ReturnType<typeof setTimeout>>();
const pressers = new Map<string, Presser>();
const held = new Set<R.Button>();
const downs = new Map<string, Bound>();
const ctx = (key: string) => ({ key: `rc28:${key}`, device: 'rc28', fine: ctltargets.fineOf('rc28') });

function turn(src: string, detents: number): void {
  if (!detents || useStore.getState().bound === null) return;
  const s = cfg();
  ctltargets.knob(s.dial, s.invert ? -detents : detents, ctx('dial'));
}

function press(key: string, b: Bound | null, down: boolean): void {
  if (down) {
    if (!b) return;
    downs.set(key, b);
    ctltargets.button(b, true, `rc28:${key}`, ctx(key));
  } else {
    const was = downs.get(key);
    downs.delete(key);
    if (was) ctltargets.button(was, false, `rc28:${key}`, ctx(key));
  }
}

/** A button down or up. (The picker in the Controllers window takes presses while it's open: they do nothing.) */
function button(b: R.Button, down: boolean): void {
  const s = cfg();
  const st = useStore.getState();
  if (down && (st.ctlOpen || st.bound === null)) return;
  if (b === 'ptt') return press('ptt', { fn: 'tx.ptt', map: { m: s.ptt } }, down);
  const tap = b === 'f1' ? s.f1 : s.f2;
  const hold = b === 'f1' ? s.f1Hold : s.f2Hold;
  // (PTT can't wait to see whether it's a hold: bound to PTT, a button keys at once)
  if (!hold || tap?.fn === 'tx.ptt') return press(b, tap, down);
  let p = pressers.get(b);
  if (!p)
    pressers.set(
      b,
      (p = new Presser({ second: true, double: false }, (w, d) => {
        const c = cfg();
        const what = w === 'second' ? (b === 'f1' ? c.f1Hold : c.f2Hold) : b === 'f1' ? c.f1 : c.f2;
        if (w === 'second') {
          if (d) held.add(b);
          else held.delete(b);
          refresh();
        }
        press(w === 'second' ? `${b}h` : b, d ? what : null, d);
      })),
    );
  if (down) p.down();
  else p.up();
}

function report(src: string, data: Uint8Array, reportId: number, was: { buttons: number }): void {
  if (R.parseFirmware(data, reportId) !== null) return;
  const r = R.parseReport(data, reportId);
  if (!r) return;
  let d = dials.get(src);
  if (!d) dials.set(src, (d = new R.Dial()));
  d.feed(r);
  if (d.counts && !flush.has(src))
    flush.set(
      src,
      setTimeout(() => {
        flush.delete(src);
        turn(src, dials.get(src)?.take() ?? 0);
      }, R.DIAL_FLUSH_MS),
    );
  for (const e of R.buttonEvents(was.buttons, r.buttons)) if (e.c === 'btn') button(e.b, e.down);
  was.buttons = r.buttons;
  setView({ buttons: r.buttons });
}

/** Everything let go: PTT, held values (a device went, the page hid, its link dropped). */
export function releaseAll(): void {
  for (const p of pressers.values()) p.cancel();
  for (const k of [...downs.keys()]) press(k, null, false);
  // (a PTT toggled on from here too: nothing it keyed stays keyed)
  for (const k of ['ptt', 'f1', 'f2', 'f1h', 'f2h']) ctltargets.release(`rc28:${k}`);
  held.clear();
  for (const t of flush.values()) clearTimeout(t);
  flush.clear();
  dials.clear();
}

// ---------------------------------------------------------------------------------------------------------------
// The LEDs

function ledOf(what: R.Settings['f1Led'], b: Bound | null): boolean {
  if (what === 'fn') return !!b && ctltargets.litFor(b, { device: 'rc28' });
  return E.shows(what, ctlstate.lit());
}

/** The LED byte for now. */
export function ledsNow(): number {
  const s = cfg();
  const st = useStore.getState();
  const l = ctlstate.lit();
  return R.ledByte(
    R.lights(s, {
      keyed: !!st.tx?.keyed || ctltargets.pttHeld(),
      connected: l.connected,
      f1: ledOf(s.f1Led, s.f1 ?? s.f1Hold),
      f2: ledOf(s.f2Led, s.f2 ?? s.f2Hold),
      held,
      blinkOn: Math.floor(performance.now() / R.BLINK_MS) % 2 === 0,
    }),
  );
}

/** Where the LED byte goes: this browser's RC-28, the server's this page applies. */
const sinks = new Map<string, { sent: number | null; send: (b: number) => void }>();
let tick: ReturnType<typeof setInterval> | null = null;

export function refresh(): void {
  if (!sinks.size) return;
  const b = ledsNow();
  setView({ leds: b });
  for (const s of sinks.values()) {
    if (s.sent === b) continue;
    s.sent = b;
    s.send(b);
  }
}
function addSink(key: string, send: (b: number) => void): void {
  if (!sinks.has(key)) sinks.set(key, { sent: null, send });
  if (!tick) tick = setInterval(refresh, 100);
  refresh();
}
function dropSink(key: string): void {
  sinks.delete(key);
  if (!sinks.size) {
    if (tick) clearInterval(tick);
    tick = null;
  }
}

// ---------------------------------------------------------------------------------------------------------------
// This browser's RC-28 (WebHID)

type Dev = Omit<HidDev, 'oninputreport'> & { oninputreport: ((e: { data: DataView; reportId?: number }) => void) | null };
export const isRc28 = (d: { vendorId: number; productId: number }) => d.vendorId === R.VENDOR && d.productId === R.PRODUCT;

let here: Dev | null = null;

/** Writes an output report (no report IDs: the command is the first byte, as FlexRC-28 writes it). */
const write = (d: Dev, r: Uint8Array) => void d.sendReport(0, r).catch(() => undefined);

export async function attach(d0: HidDev): Promise<void> {
  const d = d0 as unknown as Dev;
  if (here === d) return;
  if (!d.opened) await d.open();
  here = d;
  const was = { buttons: R.BUTTONS_IDLE };
  d.oninputreport = (e) => report('browser', new Uint8Array(e.data.buffer, e.data.byteOffset, e.data.byteLength), e.reportId ?? 0, was);
  setView({ here: d.productName || 'RC-28' });
  addSink('browser', (b) => write(d, R.ledReport(b)));
  write(d, R.queryReport());
}

export function detach(d0: HidDev): void {
  const d = d0 as unknown as Dev;
  if (here !== d) return;
  d.oninputreport = null;
  here = null;
  releaseAll();
  dropSink('browser');
  setView({ here: null, buttons: R.BUTTONS_IDLE, leds: 0x0f });
}

/** The page closing: the LEDs dark, nothing keyed. */
export function stop(): void {
  releaseAll();
  if (here) {
    write(here, R.ledReport(0x0f));
    here.oninputreport = null;
  }
}

// ---------------------------------------------------------------------------------------------------------------
// The server computer's RC-28s

const serverWas = new Map<string, { buttons: number }>();

/** A report from a server device this page applies (its TX button's bit released: the server keys it). */
export function serverReport(device: string, data: Uint8Array): void {
  let w = serverWas.get(device);
  if (!w) serverWas.set(device, (w = { buttons: R.BUTTONS_IDLE }));
  report(device, data, 0, w);
}

export function serverDevices(list: { id: string; kind: string; applying: boolean }[]): void {
  const mine = new Set(list.filter((d) => d.kind === 'rc28' && d.applying).map((d) => d.id));
  for (const k of [...sinks.keys()])
    if (k !== 'browser' && !mine.has(k)) {
      dropSink(k);
      serverWas.delete(k);
      releaseAll();
    }
  for (const d of mine) addSink(d, (b) => useStore.getState().send({ case: 'ctlOut', value: { device: d, data: R.ledReport(b) } } as never));
}

/** The controls the server keys PTT from on its RC-28s. */
function ptt(): { control: string; toggle: boolean }[] {
  const s = cfg();
  const out = [{ control: 'rc28:ptt', toggle: s.ptt === 'toggle' }];
  for (const b of ['f1', 'f2'] as const) {
    const t = s[b];
    if (t?.fn === 'tx.ptt') out.push({ control: `rc28:${b}`, toggle: t.map.m === 'toggle' });
  }
  return out;
}

export function start(): () => void {
  const vis = () => document.visibilityState === 'hidden' && releaseAll();
  document.addEventListener('visibilitychange', vis);
  const unsub = useStore.subscribe((s, p) => {
    if ((p.connected && !s.connected) || (p.bound !== null && s.bound === null)) releaseAll();
  });
  const unPtt = ctlstate.offerPtt(ptt);
  window.addEventListener('pagehide', stop);
  return () => {
    document.removeEventListener('visibilitychange', vis);
    window.removeEventListener('pagehide', stop);
    unsub();
    unPtt();
    stop();
  };
}

/** For tests: back to nothing held. */
export function reset(): void {
  releaseAll();
  pressers.clear();
  sinks.clear();
  serverWas.clear();
  if (tick) clearInterval(tick);
  tick = null;
}
