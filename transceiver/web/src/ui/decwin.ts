// A receiver's decoder from the app's side: attaching one (and tuning to a dial for it), its window, the receiver's
// audio subscription (lossless while it decodes, if it asks), and taking it off again. The decoder itself runs in
// engine/decoders/host.ts, from the store's `decoders`, window or no window.

import * as ftqso from '../engine/ftqso';
import * as wsprtx from '../engine/wsprtx';
import { create } from '@bufbuild/protobuf';
import { notify, useStore } from '../store';
import * as popouts from './popouts';
import * as tune from './tunectl';
import * as D from '../engine/decoders/spec';
import { codecSub } from './Receiver';
import { Mode, ReceiverParamsSchema } from '../wire/gen/control_pb';
import * as txctl from './txctl';
import * as vfo from '../engine/vfo';
import * as V from '../engine/vfos';
import * as host from '../engine/decoders/host';
import * as P from '../engine/prefs';

// What an RTTY decoder sends as: "RTTY on B", at the level its window sets.
host.setRttyEnv((rx) => ({
  source: () => `RTTY on ${V.letter(Object.keys(useStore.getState().receivers).map(Number), rx)}`,
  levelDb: () => P.get('rttyLevel'),
}));

const winId = (rx: number) => `d${rx}`;

function put(rx: number, spec: D.DecoderSpec | null): void {
  const decoders = { ...useStore.getState().decoders };
  if (spec) decoders[rx] = spec;
  else delete decoders[rx];
  useStore.getState().set({ decoders });
}

function setWin(rx: number, el: HTMLElement | null | undefined): void {
  const decWins = { ...useStore.getState().decWins };
  if (el === undefined) delete decWins[rx];
  else decWins[rx] = el;
  useStore.getState().set({ decWins });
}

/** Changes a receiver's decoder (its options, lossless, its window's place). */
export function update(rx: number, f: (s: D.DecoderSpec) => D.DecoderSpec): void {
  const s = useStore.getState().decoders[rx];
  if (!s) return;
  const n = f(s);
  put(rx, n);
  if (n.lossless !== s.lossless) resubscribe(rx);
}

/** The receiver's audio as its decoder wants it (or the global choice, without one). */
export function resubscribe(rx: number): void {
  const st = useStore.getState();
  if (!st.receivers[rx]) return;
  st.send({ case: 'audioSubscribe', value: { ...codecSub(D.codecFor(st.codec, st.decoders[rx])), receiverId: rx } } as never);
}

/** The receiver to a dial, set for the decoder: USB, the search range's passband. */
export function tuneToDial(rx: number, hz: number): void {
  tune.jump(rx, hz, { mode: Mode.USB, lowHz: D.SEARCH[0], highHz: D.SEARCH[1] });
}

/** What the decoder wants of the receiver: USB, the whole search range, no NR. */
export function fixReceiver(rx: number): void {
  const st = useStore.getState();
  const nr = st.receivers[rx]?.params?.nr;
  st.send({
    case: 'receiverUpdate',
    value: {
      receiverId: rx,
      params: create(ReceiverParamsSchema, {
        mode: Mode.USB,
        lowHz: D.SEARCH[0],
        highHz: D.SEARCH[1],
        ...(nr?.enabled ? { nr: { enabled: false, strength: nr.strength, model: nr.model } } : {}),
      }),
    },
  } as never);
}

/** A decoder on receiver `rx` (replacing any), tuned to `dialHz` if given, its window opened. */
export function attach(rx: number, mode: D.AnyMode, dialHz?: number): void {
  const had = useStore.getState().decoders[rx];
  if (had) {
    popouts.closeWindow(winId(rx));
    if (D.modeOf(had) !== mode) stopTx(rx);
  }
  const spec = D.specFor(mode);
  put(rx, { ...spec, ...(had?.win ? { win: had.win } : {}) });
  resubscribe(rx);
  if (dialHz !== undefined) tuneToDial(rx, dialHz);
  if (!show(rx)) notify(`${D.label(spec)} is decoding; the browser didn't open its window (allow pop-ups for this page, or click its button again)`);
}

/** The receiver's WSPR transmitting (made once, kept while the decoder is on it, window or no window): its dial,
 * hops to a band's dial, the tune carrier, and the transmitter's forward power. */
export function wsprDriver(rx: number): wsprtx.WsprTx {
  return wsprtx.of(rx, {
    dialHz: () => vfo.rxHz(useStore.getState().receivers[rx]?.params),
    source: () => `WSPR on ${V.letter(Object.keys(useStore.getState().receivers).map(Number), rx)}`,
    setDial: (hz) => tuneToDial(rx, hz),
    powerW: () => txctl.get()?.powerW() ?? NaN,
    driveDb: () => {
      const d = txctl.get()?.drive();
      return d ? d.driveDb + wsprtx.DRIVE4_DB * (d.drive4 - 15) : NaN;
    },
    tune: (on) => {
      const c = txctl.get();
      if (!c) return 'the Transmit panel isn’t connected';
      if (!on) return c.tune() ? c.catTune(false) : null;
      return c.catTune(true);
    },
  });
}

/** The receiver's transmit drivers stopped (whichever kind it had). */
function stopTx(rx: number): void {
  ftqso.drop(rx);
  wsprtx.drop(rx);
}

/** The QSO driver of receiver `rx`'s FT decoder (made if its window hasn't yet), or null without one. */
export function ftQsoOf(rx: number): ftqso.FtQso | null {
  const spec = useStore.getState().decoders[rx];
  if (!spec || spec.kind !== 'ft') return null;
  return ftqso.of(rx, spec.opts.mode, {
    dialHz: () => {
      const rr = useStore.getState().receivers[rx];
      return rr ? vfo.rxHz(rr.params) : 0;
    },
    source: () => {
      const st = useStore.getState();
      const sp = st.decoders[rx];
      return `${sp ? D.label(sp) : 'FT8'} on ${V.letter(Object.keys(st.receivers).map(Number), rx)}`;
    },
  });
}

/** The decoder off the receiver (its window closes; the audio goes back to the global choice). */
export function detach(rx: number): void {
  stopTx(rx);
  popouts.closeWindow(winId(rx));
  setWin(rx, undefined);
  put(rx, null);
  resubscribe(rx);
}

/** The decoder's window, opened (or brought forward). False when the browser refused it. */
export function show(rx: number): boolean {
  const spec = useStore.getState().decoders[rx];
  if (!spec || !popouts.available()) return false;
  const id = winId(rx);
  if (popouts.focusWindow(id)) return true;
  // (first opened tall, the decodes need the room, up to the screen's height; after, as it was left; either way
  // fitted to the screen by openWindow)
  const scr = popouts.screenNow();
  const tall = Math.min(1000, (scr.availHeight || 1000) - popouts.FRAME.h);
  const win = popouts.openWindow(id, spec.win, { w: 1100, h: tall }, {
    onEl: (el) => setWin(rx, el),
    onMoved: (g) => update(rx, (s) => ({ ...s, win: g })),
    onClosed: () => {
      setWin(rx, undefined);
      update(rx, (s) => ({ ...s, shown: false }));
    },
  });
  if (!win) return false;
  setWin(rx, null);
  update(rx, (s) => ({ ...s, shown: true }));
  return true;
}

/** The receiver went: its decoder and window with it. */
export function gone(rx: number): void {
  stopTx(rx);
  popouts.closeWindow(winId(rx));
  setWin(rx, undefined);
  put(rx, null);
}
