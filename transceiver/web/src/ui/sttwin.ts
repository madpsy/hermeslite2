// A receiver's transcription from the app's side: started, its window, stopped, and taken off the receiver. It runs in
// engine/transcribe/runs.ts, from the store's `transcribe`, window or no window; stopped, it lasts as long as its
// window (its text is still there to read and copy).

import { notify, useStore } from '../store';
import * as V from '../engine/vfos';
import * as vfo from '../engine/vfo';
import * as windows from '../engine/windows';
import * as settings from '../engine/transcribe/settings';
import type { SttSpec } from '../engine/transcribe/spec';
import type { TranscriberEnv } from '../engine/transcribe/transcriber';
import { MODES } from './Receiver';

/** Its window's id (engine/windows.ts). */
export const winId = (rx: number) => `s${rx}`;

export const letterOf = (rx: number) => V.letter(Object.keys(useStore.getState().receivers).map(Number), rx);
/** The receiver the station transmits on (none, without a transmitter). */
export const transmitsOn = (rx: number) => {
  const s = useStore.getState();
  return s.tx !== null && V.txReceiver(Object.keys(s.receivers).map(Number), s.selectedRx, s.txRx) === rx;
};
export const modeOf = (rx: number) => MODES.find(([m]) => m === useStore.getState().receivers[rx]?.params?.mode)?.[1] ?? '';

function put(rx: number, spec: SttSpec | null): void {
  const transcribe = { ...useStore.getState().transcribe };
  if (spec) transcribe[rx] = spec;
  else delete transcribe[rx];
  useStore.getState().set({ transcribe });
}

export function update(rx: number, f: (s: SttSpec) => SttSpec): void {
  const s = useStore.getState().transcribe[rx];
  if (s) put(rx, f(s));
}

export const env = (rx: number): Omit<TranscriberEnv, 'duck'> => ({
  dialHz: () => vfo.rxHz(useStore.getState().receivers[rx]?.params),
  mode: () => modeOf(rx),
  keyed: () => !!useStore.getState().tx?.keyed,
  ended: (message) => {
    const s = useStore.getState().transcribe[rx];
    if (!s) return;
    // (its window says why; without one, the page does)
    if (s.shown) return put(rx, { ...s, on: false });
    notify(`Transcribing ${letterOf(rx)} stopped. ${message}`);
    put(rx, null);
  },
});

/** The receiver's transcription: started, and its window opened. */
export function attach(rx: number): void {
  // (a phone has no windows of its own for the page, and the text is the point)
  if (!windows.available()) return notify('Transcription opens in a window of its own: use a wider screen');
  put(rx, { on: true, lang: settings.get().lang });
  if (!show(rx)) notify('Transcribing; the browser didn’t open its window (allow pop-ups for this page, or click its button again)');
}

/** Its window, opened (or brought forward). False when the browser refused it. */
export function show(rx: number): boolean {
  const spec = useStore.getState().transcribe[rx];
  if (!spec || !windows.available()) return false;
  const id = winId(rx);
  if (windows.focus(id)) return true;
  const ok = windows.open(id, {
    size: { w: 760, h: 520 },
    at: spec.win,
    onMoved: (win) => update(rx, (s) => ({ ...s, win })),
    onClosed: () => {
      if (useStore.getState().transcribe[rx]?.on) update(rx, (s) => ({ ...s, shown: false }));
      else put(rx, null);
    },
  });
  if (!ok) return false;
  update(rx, (s) => ({ ...s, shown: true }));
  return true;
}

/** Off the receiver, or the receiver went: its window closed with it. */
export function gone(rx: number): void {
  if (!useStore.getState().transcribe[rx]) return;
  windows.close(winId(rx));
  put(rx, null);
}
