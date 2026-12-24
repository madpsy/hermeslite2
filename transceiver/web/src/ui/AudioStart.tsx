// The button that starts the receivers' audio: a browser plays nothing until its page has been clicked, so it stands
// over the spectrum, where it can't be missed, until there's sound (a click on the spectrum starts it too). The
// desktop app has no such rule: there it starts by itself, and the button is only for where that fails.

import { useEffect, useRef, useState } from 'react';
import { bridge } from '../engine/desktop';
import * as H from '../engine/hostaudio';
import * as V from '../engine/vfos';
import { useStore } from '../store';
import { offRadio } from '../engine/panes';

/** Whether there's audio waiting to be started here: a receiver that plays on this browser, and none heard yet. */
export function audioWaits(on: boolean, bound: boolean, ids: number[], hostOut: Record<string, string>): boolean {
  return !on && bound && ids.some((id) => !H.outOf(V.letter(ids, id), hostOut));
}

export function AudioStart({ onStart }: { onStart: () => void }) {
  const on = useStore((s) => s.audioOn);
  // (a radio's, or an UberSDR instance's or a KiwiSDR (Offload) box's with no radio)
  const bound = useStore((s) => s.bound !== null || Object.values(s.receivers).some((r) => offRadio(r)));
  const receivers = useStore((s) => s.receivers);
  const out = H.useHost((s) => s.out);
  const waits = audioWaits(on, bound, Object.keys(receivers).map(Number), out);
  const app = bridge() !== null;
  const tried = useRef(false);
  const start = useRef(onStart);
  start.current = onStart;
  useEffect(() => {
    if (!app || !waits || tried.current) return;
    tried.current = true;
    start.current();
  }, [app, waits]);
  // (a moment for it to start, before the button would show)
  const [late, setLate] = useState(false);
  useEffect(() => {
    if (!app || !waits) return setLate(false);
    const t = window.setTimeout(() => setLate(true), 3000);
    return () => window.clearTimeout(t);
  }, [app, waits]);
  if (!waits || (app && !late)) return null;
  return (
    <button className="audio-start" onClick={onStart}>
      <svg viewBox="0 0 24 24" width="30" height="30" aria-hidden="true">
        <path d="M4 9v6h4l5 4.5v-15L8 9Z" fill="currentColor" />
        <path d="M16 8.5a5 5 0 0 1 0 7M18.5 6a8.5 8.5 0 0 1 0 12" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
      </svg>
      <span>
        <b>Start audio</b>
        <small>Click to hear the receivers</small>
      </span>
    </button>
  );
}
