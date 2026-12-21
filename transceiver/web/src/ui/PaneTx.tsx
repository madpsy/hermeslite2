// A pane's TX button: locks the transmitter to the pane's receiver, so another clicked (to listen, to tune) leaves
// it there. Grey: the transmitter is elsewhere; red: it's here only because this receiver is selected; solid red:
// locked here. Pressed again it follows the selected receiver as before; closing the receiver lets go too.

import { useStore } from '../store';
import * as panes from '../engine/panes';
import * as V from '../engine/vfos';
import * as vfoctl from './vfoctl';

export type TxLook = 'off' | 'here' | 'locked';

/** How a receiver's TX button looks: locked to it, on it as the selected one, or elsewhere (or nowhere). */
export function txLook(ids: number[], sel: number | null, txRx: number | null, rx: number): TxLook {
  if (txRx !== null && ids.includes(txRx)) return txRx === rx ? 'locked' : 'off';
  return V.txReceiver(ids, sel, null) === rx ? 'here' : 'off';
}

export function PaneTx({ view, paneKey }: { view: { center: number; span: number }; paneKey: number }) {
  const receivers = useStore((s) => s.receivers);
  const sel = useStore((s) => s.selectedRx);
  const txRx = useStore((s) => s.txRx);
  const keyed = useStore((s) => !!s.tx?.keyed);
  const src = useStore((s) => s.paneSources[paneKey] ?? 0);
  const ids = Object.keys(receivers).map(Number).sort((a, b) => a - b);
  // (the receiver TX is locked to if it's in this pane, so the lock is seen and let go of where it is, whichever is
  // selected; else the pane's own, as its Decode button has it: the selected one if it's here, else the one nearest
  // the middle)
  const list = ids.filter((id) => panes.sourceOf(id, receivers) === src).map((id) => ({ id, freq: Number(receivers[id]!.params?.freqMhz ?? 0n) / 1000 }));
  const inView = list.filter((x) => panes.shows(view, x.freq)).map((x) => x.id);
  if (!inView.length) return null;
  const rx = txRx !== null && inView.includes(txRx) ? txRx : panes.paneReceiver(list, sel, view);
  if (rx === null) return null;
  const look = txLook(ids, sel, txRx, rx);
  const L = V.letter(ids, rx);
  const title =
    look === 'locked'
      ? `TX locked to ${L}: other receivers can be clicked to listen without moving it. Click to follow the selected receiver again`
      : look === 'here'
        ? `The transmitter is on ${L} as the selected receiver: click to lock it here (clicking another receiver then leaves it on ${L})`
        : `Lock TX to ${L} (clicking another receiver then leaves it on ${L})`;
  return (
    <button
      className={`pane-tx ${look}`}
      aria-pressed={look === 'locked'}
      aria-label={look === 'locked' ? `TX locked to ${L}` : `Lock TX to ${L}`}
      title={keyed ? `${title} (not while transmitting)` : title}
      onClick={(e) => {
        e.stopPropagation();
        vfoctl.lockTx(look === 'locked' ? null : rx);
      }}
    >
      TX
    </button>
  );
}
