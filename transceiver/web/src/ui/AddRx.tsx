// A new receiver: one "Add receiver…" button (the receive audio panel, and the strip) opens a window choosing where it
// listens: this radio, another of the station's HL2s, an UberSDR instance, a KiwiSDR (Offload) box, or an SDR on the
// server's USB. Each kind's own list is its window's (the UberSDR, KiwiSDR and USB SDR windows stay, to manage what's
// saved); the kind last chosen is the one shown next time.

import { useEffect, useRef, type KeyboardEvent as KeyEvent } from 'react';
import { useStore } from '../store';
import * as V from '../engine/vfos';
import { SourceMark } from './SourceLogo';
import { Hl2Choice } from './Hl2Rx';
import { UbersdrBrowse } from './Ubersdr';
import { FirmwareNote, KiwiBrowse, openKiwi } from './Kiwi';
import { openUsb, UsbBrowse } from './Usb';
import * as hl2ctl from './hl2ctl';

export type { AddRxKind as Kind } from '../engine/prefs';
import type { AddRxKind as Kind } from '../engine/prefs';

/** The kinds: each one's name and its line. */
export const KINDS: [Kind, string, string][] = [
  ['radio', 'This radio', 'Another receiver on your radio, in the focused pane'],
  ['hl2', 'Another HL2', 'One of your other HL2s, held receive only beside your radio'],
  ['ubersdr', 'UberSDR', 'An UberSDR receiver anywhere, its audio through this server'],
  ['kiwi', 'KiwiSDR (Offload)', 'A KiwiSDR running kiwi-offload: raw I/Q here, or demodulated on the box'],
  ['usb', 'USB SDR', 'An SDRplay RSP or Airspy HF+ plugged into this server: every control works'],
];

/** Why a receiver can't be added on this radio ('' when it can). */
export function radioReason(bound: number | null, count: number): string {
  if (bound === null) return 'Take a radio first: no radio is in use';
  if (count >= V.MAX_RX) return `At most ${V.MAX_RX} receivers: remove one first`;
  return '';
}

/** "Add receiver…": the window. */
export function AddRxButton() {
  const set = useStore((s) => s.set);
  return (
    <button className="btn" aria-haspopup="dialog" title="A new receiver: on this radio, another HL2, an UberSDR receiver, a KiwiSDR (Offload) or a USB SDR on this server" onClick={() => set({ addRxOpen: true })}>
      Add receiver…
    </button>
  );
}

/** The window, over the page. `onRadio`: a receiver on this radio (as "Add receiver" made one). */
export function AddRxDialog({ onRadio }: { onRadio: () => void }) {
  const open = useStore((s) => s.addRxOpen);
  return open ? <AddRx onRadio={onRadio} /> : null;
}

export function AddRx({ onRadio }: { onRadio: () => void }) {
  const set = useStore((s) => s.set);
  const kind = useStore((s) => s.addRxKind);
  const tabs = useRef<HTMLDivElement>(null);
  const close = () => set({ addRxOpen: false });
  useEffect(() => {
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && set({ addRxOpen: false });
    window.addEventListener('keydown', esc);
    // (the kind shown takes the focus: the arrows move between kinds)
    tabs.current?.querySelector<HTMLButtonElement>('[aria-selected="true"]')?.focus();
    return () => window.removeEventListener('keydown', esc);
  }, [set]);
  const go = (k: Kind) => set({ addRxKind: k });
  const arrow = (e: KeyEvent) => {
    const d = e.key === 'ArrowDown' || e.key === 'ArrowRight' ? 1 : e.key === 'ArrowUp' || e.key === 'ArrowLeft' ? -1 : 0;
    if (!d) return;
    e.preventDefault();
    const i = KINDS.findIndex(([k]) => k === kind);
    const next = KINDS[(i + d + KINDS.length) % KINDS.length]![0];
    go(next);
    tabs.current?.querySelector<HTMLButtonElement>(`#addrx-${next}`)?.focus();
  };
  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && close()}>
      <section className="picker ub addrx" role="dialog" aria-modal="true" aria-label="Add receiver">
        <header>
          <h2>Add receiver</h2>
          <button className="btn" aria-label="Close" onClick={close}>
            ✕
          </button>
        </header>
        <div className="addrx-body">
          <div ref={tabs} className="addrx-kinds" role="tablist" aria-label="Where it listens" aria-orientation="vertical" onKeyDown={arrow}>
            {KINDS.map(([k, name, line]) => (
              <button
                key={k}
                id={`addrx-${k}`}
                role="tab"
                aria-selected={k === kind}
                aria-controls="addrx-panel"
                tabIndex={k === kind ? 0 : -1}
                className={`addrx-kind ${k === kind ? 'on' : ''}`}
                onClick={() => go(k)}
              >
                <b>
                  {k !== 'radio' && <SourceMark kind={k} size={12} />} {name}
                </b>
                <span className="dim">{line}</span>
              </button>
            ))}
          </div>
          <div id="addrx-panel" className="addrx-panel" role="tabpanel" aria-labelledby={`addrx-${kind}`}>
            {kind === 'radio' && <RadioKind onRadio={() => (onRadio(), close())} />}
            {kind === 'hl2' && <Hl2Kind />}
            {kind === 'ubersdr' && <UbersdrKind />}
            {kind === 'kiwi' && <KiwiKind />}
            {kind === 'usb' && <UsbKind />}
          </div>
        </div>
      </section>
    </div>
  );
}

function RadioKind({ onRadio }: { onRadio: () => void }) {
  const bound = useStore((s) => s.bound);
  const count = useStore((s) => Object.keys(s.receivers).length);
  const name = useStore((s) => s.radios.find((r) => r.radioId === s.bound)?.name ?? '');
  const why = radioReason(bound, count);
  return (
    <div className="addrx-radio">
      <p className="dim">A receiver on {name || 'your radio'}, at the centre of the focused pane. Every control works.</p>
      <button className="btn primary" disabled={!!why} title={why || undefined} onClick={onRadio}>
        Add receiver
      </button>
      {why && <p className="warn-text">{why}</p>}
    </div>
  );
}

function Hl2Kind() {
  const radios = useStore((s) => s.radios);
  const bound = useStore((s) => s.bound);
  return (
    <div className="addrx-list">
      <Hl2Choice radios={radios} bound={bound} onPick={(id) => hl2ctl.listen(id)} />
    </div>
  );
}

/** A kind's own window, to manage what's saved there. */
function Manage({ what, onOpen }: { what: string; onOpen: () => void }) {
  const set = useStore((s) => s.set);
  return (
    <button className="btn addrx-manage" title={`The ${what} window: saved ones changed or removed`} onClick={() => (set({ addRxOpen: false }), onOpen())}>
      Manage…
    </button>
  );
}

function UbersdrKind() {
  const set = useStore((s) => s.set);
  return (
    <>
      <div className="addrx-head">
        <span className="dim">Its audio comes through this server (noise reduction, EQ, decoders and the mixer as on your radio’s). No radio is needed to listen.</span>
        <Manage what="UberSDR" onOpen={() => set({ ubersdrOpen: true })} />
      </div>
      <UbersdrBrowse />
    </>
  );
}

function KiwiKind() {
  return (
    <div className="kw-body">
      <div className="addrx-head">
        <FirmwareNote short />
        <Manage what="KiwiSDR (Offload)" onOpen={openKiwi} />
      </div>
      <KiwiBrowse />
    </div>
  );
}

function UsbKind() {
  return (
    <div className="kw-body">
      <div className="addrx-head">
        <span className="dim">An SDR on this server’s own USB, run through this server’s receiver: every control works, as on your radio’s. Receivers on one device share it. No radio is needed to listen.</span>
        <Manage what="USB SDRs" onOpen={openUsb} />
      </div>
      <UsbBrowse />
    </div>
  );
}
