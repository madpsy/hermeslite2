// CW's DEC button.

import { notify, useStore } from '../store';
import * as decwin from './decwin';

/** The CW decoder on this receiver (Decode, CW here): started and its window opened, or the window again. */
export function CwDecode({ rx }: { rx: number }) {
  const spec = useStore((s) => s.decoders[rx]);
  const on = spec?.kind === 'cw';
  const show = () => {
    if (!on) decwin.attach(rx, 'cw');
    else if (!decwin.show(rx)) notify('The browser didn’t open the decoder’s window: allow pop-ups for this page');
  };
  return (
    <button className={`btn ${on ? 'on' : ''}`} aria-pressed={on} title={on ? 'CW is being read here: its window (stop it from the CW button’s ▾)' : 'Read CW here, in a window of its own'} onClick={show}>
      DEC
    </button>
  );
}
