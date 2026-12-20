// Diversity in the receiver's controls: the toggle (shown with two radios known), its status beside it (Starting,
// Locked, Not locked, a problem), and the button that opens the Diversity panel; and DivHost: the panel in the dock
// (docked, floating, or in a window of its own), or over the page without a dock (a phone), and the wiring dialog
// asked for from the main page.

import { useEffect } from 'react';
import { useStore } from '../store';
import * as D from '../engine/diversity';
import * as W from '../engine/divpair';
import * as dock from '../engine/dock';
import * as windows from '../engine/windows';
import type { ReceiverState } from '../wire/gen/control_pb';
import * as divctl from './divctl';
import { edit, InPanel, useDock } from './Dock';
import { DivView } from './DivView';
import { WiringDialog } from './DivWiring';

export function DiversityToggle({ r }: { r: ReceiverState }) {
  const radios = useStore((s) => s.radios);
  const bound = useStore((s) => s.bound);
  const pairs = useStore((s) => s.divPairs);
  const full = useStore((s) => s.access) === 'full';
  const st = divctl.useDiv((s) => s.states[r.receiverId]);
  // (its radio: the one held, or another HL2 a receiver is on beside it, paired with that radio's own partner; or an
  // RSPduo's tuner, the other tuner its partner)
  const own = r.radioRx?.radioId || bound;
  const usb = D.usbPairable(r.usbRx?.key);
  // (shown by the receiver's controls on receivers on radios, and on an RSPduo's tuners)
  if (!usb && (bound === null || !W.toggleShown(radios, own, false))) return null;
  const rx = r.receiverId;
  const d = D.settingsOf(r.params?.diversity);
  const status = D.toggleStatus(d, st);
  if (usb) {
    const title = d.on
      ? `Diversity on${status ? `: ${status.title}` : ''}. Click to turn it off`
      : 'Diversity: combine this tuner with the RSPduo’s other tuner (one clock). Both tuners then run at 2 MS/s, 1.4 MHz across';
    return (
      <span className="nr div-tog">
        <button
          className={`btn ${d.on ? 'on' : ''} ${status?.tone === 'bad' || status?.tone === 'warn' ? 'warn' : ''}`}
          aria-pressed={d.on}
          title={title}
          onClick={() => divctl.setDiv(rx, d.on ? { on: false } : { on: true, partnerRadioId: 0 })}
        >
          Diversity
          {status && <span className={`div-chip div-${status.tone || 'plain'}`}>{status.text}</span>}
        </button>
        <button className="btn div-open" aria-label="Open the Diversity panel" title="The Diversity panel: status, the weight pad, the meters, the last minute" onClick={() => divctl.open(rx)}>
          ↗
        </button>
      </span>
    );
  }
  const pair = W.pairOf(pairs, radios, own);
  const partner = pair ? radios.find((x) => x.radioId === pair.partner)?.name : undefined;
  const title = d.on
    ? `Diversity on${status ? `: ${status.title}` : ''}. Click to turn it off`
    : pair
      ? `Diversity: combine this receiver with ${partner ?? 'the paired radio'} (on the same clock)`
      : full
        ? 'Diversity: combine this receiver with a second radio on the same clock (you choose the radio and the wiring first)'
        : 'Diversity needs a second radio paired with this one: sign in (or use this computer) to pair them';
  return (
    <span className="nr div-tog">
      <button
        className={`btn ${d.on ? 'on' : ''} ${status?.tone === 'bad' || status?.tone === 'warn' ? 'warn' : ''} ${!d.on && !pair && !full ? 'blocked' : ''}`}
        aria-pressed={d.on}
        title={title}
        onClick={() => (d.on ? divctl.setDiv(rx, { on: false }) : divctl.turnOn(rx, 'main'))}
      >
        Diversity
        {status && <span className={`div-chip div-${status.tone || 'plain'}`}>{status.text}</span>}
      </button>
      <button className="btn div-open" aria-label="Open the Diversity panel" title="The Diversity panel: status, the weight pad, the meters, the last minute" onClick={() => divctl.open(rx)}>
        ↗
      </button>
    </span>
  );
}

/** The panel opened where the dock keeps it (its window brought forward if it has one); false without a dock. */
function openInDock(): boolean {
  if (!useDock.getState().docked) return false;
  if (!windows.focus('p-diversity')) edit((l) => dock.show(l, 'diversity', true));
  return true;
}

/** The panel over the page (no dock). */
function DivSheet() {
  useEffect(() => {
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && !divctl.useDiv.getState().wiring && divctl.closeSheet();
    window.addEventListener('keydown', esc);
    return () => window.removeEventListener('keydown', esc);
  }, []);
  return (
    <div className="picker-wrap div-sheet-wrap" onClick={(e) => e.target === e.currentTarget && divctl.closeSheet()}>
      <section className="picker div-sheet" role="dialog" aria-modal="true" aria-label="Diversity">
        <DivView sheet />
      </section>
    </div>
  );
}

export function DivHost() {
  const docked = useDock((s) => s.docked);
  const sheet = divctl.useDiv((s) => s.sheet);
  const wiring = divctl.useDiv((s) => s.wiring);
  useEffect(() => divctl.setOpener(openInDock), []);
  // (a dock now: the panel there instead of over the page)
  useEffect(() => {
    if (docked && sheet) {
      divctl.closeSheet();
      openInDock();
    }
  }, [docked, sheet]);
  return (
    <>
      {docked ? (
        <InPanel id="diversity">
          <DivView />
        </InPanel>
      ) : (
        sheet && <DivSheet />
      )}
      {wiring && wiring.from === 'main' && <WiringDialog />}
    </>
  );
}
