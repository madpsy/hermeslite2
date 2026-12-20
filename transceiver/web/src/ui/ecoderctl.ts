// The page's side of the E-Coder panel: its reports (from this browser's WebHID, or from the server computer where
// it's plugged in there) carried out as its settings say, and its LEDs and backlight set from the page's state. The
// dial always tunes the selected receiver; the knobs, keys, pushes and footswitch go through the catalogue's
// handlers (ui/ctltargets.ts) as MIDI's do; the paddle keys through the Transmit panel's keyer. Nothing is left
// keyed when the device goes, the page hides or closes, or its link drops. While the Controllers window is open the
// keys, pushes, footswitch and paddle only pick their part on its drawing (the dial and knobs work as ever).

import { notify, useStore } from '../store';
import * as E from '../engine/ecoder';
import * as Cat from '../engine/catalogue';
import { Presser } from '../engine/press';
import { family } from '../engine/tuning';
import { loadSettings as loadKeyer } from '../engine/keyer';
import * as ctlstate from './ctlstate';
import * as ctltargets from './ctltargets';
import * as tune from './tunectl';
import * as txctl from './txctl';

/** What the drawing shows (it subscribes while the Controllers window is open). */
export const live = new E.Live();
/** The part a press picked while the window is open (its editor follows). */
export const picked = { fn: null as ((p: E.Part) => void) | null };

const cfg = () => useStore.getState().ecoder;

export function setSettings(s: E.Settings): void {
  E.save(s);
  useStore.setState({ ecoder: s });
  refresh();
}

// ---------------------------------------------------------------------------------------------------------------
// The controls

/** Each knob on its second function. */
const second: [boolean, boolean, boolean] = [false, false, false];
let shiftHeld = false;
/** What each key, push and the footswitch did when it went down (its release goes to the same). */
const downTarget = new Map<string, Cat.Bound>();
/** Keys with a second action when held: told apart by time. */
const pressers = new Map<number, Presser>();
const dial = new E.Dial();
const id = (what: string) => `ecoder:${what}`;

/** A report's events from either source. `word`: the switches now. */
export function handle(word: number, evs: E.Ev[], source: 'browser' | 'server', now = performance.now()): void {
  live.feed(word, evs, source, now);
  const st = useStore.getState();
  const s = st.ecoder;
  const learning = st.ctlOpen;
  for (const e of evs) {
    switch (e.c) {
      case 'dial': {
        const sel = st.selectedRx;
        if (sel === null || !st.receivers[sel]) break;
        const r = dial.turn(e.delta, now, s.dial, family(st.receivers[sel]?.params?.mode));
        if ('hz' in r) {
          if (r.hz) tune.tuneTo(sel, tune.dialOf(sel) + r.hz);
          if (r.hz && live.watched) live.tune(r.hz, now);
        } else if (r.steps) {
          const from = tune.dialOf(sel);
          tune.tuneSteps(sel, r.steps);
          if (live.watched) live.tune(tune.dialOf(sel) - from, now);
        }
        break;
      }
      case 'knob': {
        const k = s.knobs[e.i]!;
        ctltargets.knob(k.switches && second[e.i] ? k.b : k.a, k.invert ? -e.delta : e.delta, { key: id(`knob${e.i}`), device: 'ecoder', fine: ctltargets.fineOf('ecoder') });
        break;
      }
      case 'push': {
        const k = s.knobs[e.i]!;
        if (learning) {
          if (e.down) picked.fn?.({ k: 'knob', i: e.i });
          release(id(`push${e.i}`), e.down);
        } else if (k.switches) {
          if (e.down) {
            second[e.i] = !second[e.i];
            notify(`${['Left', 'Middle', 'Right'][e.i]} knob: ${Cat.boundLabel(second[e.i] ? k.b : k.a)}`);
            refresh();
          }
        } else press(id(`push${e.i}`), e.down ? k.push : null, e.down);
        break;
      }
      case 'key': {
        if (learning) {
          if (e.down) picked.fn?.({ k: 'key', n: e.n });
          release(id(`key${e.n}`), e.down);
          break;
        }
        if (s.shift === e.n) {
          shiftHeld = e.down;
          refresh();
          break;
        }
        const k = s.keys[e.n - 1]!;
        if (k.hold) {
          let pr = pressers.get(e.n);
          if (!pr) {
            const n = e.n;
            pressers.set(
              n,
              (pr = new Presser({ second: true, double: false }, (w, down) => {
                const kk = cfg().keys[n - 1]!;
                const what = w === 'second' ? (kk.hold ?? null) : shiftHeld && kk.b ? kk.b : kk.a;
                press(id(`key${n}${w === 'second' ? 'h' : ''}`), down ? what : null, down);
              })),
            );
          }
          if (e.down) pr.down();
          else pr.up();
          break;
        }
        press(id(`key${e.n}`), e.down ? (shiftHeld && k.b ? k.b : k.a) : null, e.down);
        break;
      }
      case 'foot':
        if (learning) {
          if (e.down) picked.fn?.({ k: 'foot' });
          release(id('foot'), e.down);
        } else press(id('foot'), e.down ? s.foot : null, e.down);
        break;
      case 'paddle': {
        if (learning) {
          if (e.down) picked.fn?.({ k: 'paddle' });
          if (!e.down) paddle(e.p, false);
          break;
        }
        paddle(e.p, e.down);
        break;
      }
    }
  }
}

/** A key's (push's, footswitch's) down with what it does now, or its up (to what its down did). */
function press(key: string, t: Cat.Bound | null, down: boolean): void {
  if (down) {
    if (!t) return;
    downTarget.set(key, t);
    ctltargets.button(t, true, key, { device: 'ecoder' });
  } else release(key, false);
}

function release(key: string, down: boolean): void {
  if (down) return;
  const t = downTarget.get(key);
  downTarget.delete(key);
  if (t) ctltargets.button(t, false, key);
}

/** The paddle: swapped if set; straight: the dot contact is the key. */
function paddle(contact: 'dot' | 'dash', down: boolean): void {
  const { mode, swap } = cfg().paddle;
  const c = swap ? (contact === 'dot' ? 'dash' : 'dot') : contact;
  if (mode === 'straight' && c !== 'dot') return;
  txctl.get()?.paddle(c === 'dot' ? 'dit' : 'dah', down, mode);
}

/** Everything let go: PTT, the paddle, Shift (a device went, the page hid, its link dropped). */
export function releaseAll(): void {
  for (const p of pressers.values()) p.cancel();
  for (const k of [...downTarget.keys()]) release(k, false);
  txctl.get()?.paddleStop();
  shiftHeld = false;
  dial.reset();
}

// ---------------------------------------------------------------------------------------------------------------
// The lights

function lit(): E.Lit {
  return { ...ctlstate.lit(), shift: shiftHeld, second: [...second] };
}

/** Where the output byte goes: this browser's device, and the server's this page applies. */
interface Sink {
  q: E.OutQueue;
  send: (bits: number) => void;
}
const sinks = new Map<string, Sink>();
let timer: ReturnType<typeof setTimeout> | null = null;
let tick: ReturnType<typeof setInterval> | null = null;
let keyerSent = '';

/** The output byte again (a state changed, or the tick): sent where it differs, coalesced. */
export function refresh(): void {
  if (!sinks.size) return;
  const now = performance.now();
  const bits = E.outBits(cfg(), lit(), Math.floor(now / 400) % 2 === 0);
  live.output(bits);
  for (const s of sinks.values()) {
    const b = s.q.offer(bits, now);
    if (b !== null) s.send(b);
  }
  const wait = Math.min(...[...sinks.values()].map((s) => s.q.wait(now) ?? Infinity));
  if (wait !== Infinity && timer === null)
    timer = setTimeout(() => {
      timer = null;
      const n = performance.now();
      for (const s of sinks.values()) {
        const b = s.q.due(n);
        if (b !== null) s.send(b);
      }
    }, wait);
  sendKeyer();
}

/** The server keys from its devices' footswitch and paddle, and from the radio's key jack (in CW as this page's keyer
 * mode and Reverse say: straight, the tip; iambic, the tip the dot paddle and the ring the dash), as this page's
 * settings say. Sent whenever it has a radio (the jack is always there). */
export function sendKeyer(): void {
  const st = useStore.getState();
  if (!st.connected || st.bound === null) return;
  const s = cfg();
  const ks = loadKeyer();
  const k = { foot: E.footCode(s.foot), paddle: s.paddle.mode, swap: s.paddle.swap, wpm: txctl.get()?.cwWpm() ?? 20, weight: ks.weight, ptt: ctlstate.pttInputs(), jack: ks.mode, jackSwap: ks.reverse };
  const key = JSON.stringify(k);
  if (key === keyerSent) return;
  keyerSent = key;
  st.send({ case: 'ctlKeyer', value: k } as never);
}

function addSink(key: string, send: (bits: number) => void): void {
  if (!sinks.has(key)) sinks.set(key, { q: new E.OutQueue(50), send });
  // (the state sampled 10 times a second while any device is here: the LEDs follow, blinking included)
  if (!tick) tick = setInterval(refresh, 100);
  refresh();
}

function dropSink(key: string): void {
  sinks.delete(key);
  if (!sinks.size) {
    if (tick) clearInterval(tick);
    tick = null;
    if (timer) clearTimeout(timer);
    timer = null;
    live.output(0);
  }
}

// ---------------------------------------------------------------------------------------------------------------
// This browser's E-Coder (WebHID)

export interface HidDev {
  opened: boolean;
  vendorId: number;
  productId: number;
  productName: string;
  open(): Promise<void>;
  close(): Promise<void>;
  sendReport(id: number, data: Uint8Array): Promise<void>;
  oninputreport: ((e: { data: DataView }) => void) | null;
}

export const isEcoder = (d: { vendorId: number; productId: number }) => d.vendorId === E.VENDOR && d.productId === E.PRODUCT;

let here: HidDev | null = null;

/** This browser's E-Coder opened: its reports read (never a feature report: one wedged it), its lights set at once. */
export async function attach(d: HidDev): Promise<void> {
  if (here === d) return;
  if (!d.opened) await d.open();
  here = d;
  // (the first report is where the switches are: anything held already, the footswitch say, does nothing until
  // it's let go and pressed again)
  let word: number | null = null;
  d.oninputreport = (r) => {
    const rep = E.parse(new Uint8Array(r.data.buffer, r.data.byteOffset, r.data.byteLength));
    if (!rep) return;
    const evs = E.events(rep, word ?? rep.word);
    word = rep.word;
    if (evs.length) handle(word, evs, 'browser');
  };
  useStore.setState({ ecoderHere: d.productName || 'E-Coder' });
  addSink('browser', (bits) => void d.sendReport(0, new Uint8Array([bits])).catch(() => undefined));
}

/** It went (unplugged, closed): nothing left keyed. */
export function detach(d: HidDev): void {
  if (here !== d) return;
  d.oninputreport = null;
  here = null;
  releaseAll();
  dropSink('browser');
  live.gone();
  useStore.setState({ ecoderHere: null });
}

/** The page closing: the panel dark, nothing keyed. */
export function stop(): void {
  releaseAll();
  if (here) {
    void here.sendReport(0, new Uint8Array([0])).catch(() => undefined);
    here.oninputreport = null;
  }
}

// ---------------------------------------------------------------------------------------------------------------
// The server computer's E-Coders

const serverWords = new Map<string, number>();

/** A report from a server device this page applies (the footswitch's and paddle's bits cleared where the server
 * keys from them). */
export function serverReport(device: string, data: Uint8Array): void {
  const rep = E.parse(data);
  if (!rep) return;
  const evs = E.events(rep, serverWords.get(device) ?? rep.word);
  serverWords.set(device, rep.word);
  if (evs.length) handle(rep.word, evs, 'server');
}

/** The server's list changed: the devices this page applies get its lights; the others none from here. */
export function serverDevices(list: { id: string; kind: string; applying: boolean }[]): void {
  const mine = new Set(list.filter((d) => d.kind === 'ecoder' && d.applying).map((d) => d.id));
  for (const k of [...sinks.keys()])
    if (k !== 'browser' && !mine.has(k)) {
      dropSink(k);
      serverWords.delete(k);
      // (it may have held a key from here: a key's PTT goes with it)
      releaseAll();
    }
  keyerSent = '';
  for (const d of mine) addSink(d, (bits) => useStore.getState().send({ case: 'ctlLeds', value: { device: d, bits } } as never));
}

/** The page hid, or its link dropped: let go. (A hidden page keeps its lights: the backlight's 'visible' follows.) */
export function start(): () => void {
  const vis = () => {
    if (document.visibilityState === 'hidden') releaseAll();
    refresh();
  };
  document.addEventListener('visibilitychange', vis);
  const unsub = useStore.subscribe((s, p) => {
    if ((p.connected && !s.connected) || (p.bound !== null && s.bound === null)) {
      releaseAll();
      keyerSent = '';
    }
    // (the keyer's settings as they are now: the speed among them; sent only when they differ)
    sendKeyer();
    if (s.tx?.keyed !== p.tx?.keyed || s.selectedRx !== p.selectedRx || s.receivers !== p.receivers || s.mix !== p.mix || s.locked !== p.locked || s.recording !== p.recording) refresh();
  });
  window.addEventListener('pagehide', stop);
  return () => {
    document.removeEventListener('visibilitychange', vis);
    window.removeEventListener('pagehide', stop);
    unsub();
    stop();
  };
}

/** For tests: back to nothing held. */
export function reset(): void {
  second.fill(false);
  shiftHeld = false;
  downTarget.clear();
  pressers.clear();
  dial.reset();
  sinks.clear();
  if (tick) clearInterval(tick);
  tick = null;
  if (timer) clearTimeout(timer);
  timer = null;
  serverWords.clear();
  keyerSent = '';
}

export const secondOn = (i: number) => second[i]!;
export const shiftOn = () => shiftHeld;
