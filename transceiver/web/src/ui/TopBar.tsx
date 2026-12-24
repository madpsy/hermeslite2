import * as xvtrctl from './xvtrctl';
import { LookupButton } from './Qrz';
import { LogButton } from './Logbook';
import { PanelsMenu } from './Dock';
import { RadioChip } from './Radios';
import { useTopFit } from './topfit';
import { useStation } from '../engine/station';
import { useEffect, useRef, useState } from 'react';
import { ScoreChip } from './Contest';
import { FilteredDot, SpotsButton } from './Spots';
import { PropagationButton } from './Propagation';
import { NetsButton } from './Nets';
import { RotatorButton } from './Rotator';
import { So2rButton } from './So2r';
import { NotifyButton } from './Notifications';
import { MqttButton } from './Mqtt';
import { ColoursMenu } from './Colours';
import type { Geometry } from '../engine/panadapter';
import { BAND_HI, BAND_LO } from '../engine/panadapter';
import { useStore } from '../store';
import { Monitors } from './Monitors';
import type { Monitor } from '../engine/monitors';
import type { Band } from '../engine/bandplan';

const NONE: never[] = [];

/** The focused pane's view, from the saved layout. */
function focusedGeom(): Geometry {
  const l = useStore.getState().layout;
  const p = l.panes.find((x) => x.key === l.focus) ?? l.panes[0]!;
  return { center: p.center, span: p.span };
}

/** A phone's bar: the log and the notifications in it, the rest in a menu (hidden, not gone, when it's closed: they keep
 * up with what they show). It closes on a choice, but not on one in a menu inside it (Layouts, Colours). */
function PhoneTools({ onRecall }: { onRecall: (m: Monitor) => void }) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  const set = useStore((s) => s.set);
  useEffect(() => {
    if (!open) return;
    const off = (e: PointerEvent) => !ref.current?.contains(e.target as Node) && setOpen(false);
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && setOpen(false);
    window.addEventListener('pointerdown', off);
    window.addEventListener('keydown', esc);
    return () => {
      window.removeEventListener('pointerdown', off);
      window.removeEventListener('keydown', esc);
    };
  }, [open]);
  return (
    <>
      <LogButton />
      <ScoreChip at="top" short />
      <SpotsButton />
      <NotifyButton />
      <div className="top-more" ref={ref}>
        <button className={`btn ${open ? 'on' : ''}`} aria-label="More" aria-expanded={open} title="Layouts, lookup, spots, propagation, nets, rotator, colours and more" onClick={() => setOpen(!open)}>
          ☰
          <FilteredDot />
        </button>
        <div className={`top-tools ${open ? 'open' : ''}`} onClick={(e) => !(e.target as Element).closest('.monitors') && (e.target as Element).closest('button') && setOpen(false)}>
          <SpotsButton />
          <LookupButton />
          <PropagationButton />
          <NetsButton />
          <So2rButton />
          <RotatorButton />
          <MqttButton />
          <ControllersButton onClick={() => set({ ctlOpen: true })} />
          <Monitors onRecall={onRecall} />
          <ColoursMenu />
        </div>
      </div>
    </>
  );
}

const ControllersButton = ({ onClick }: { onClick: () => void }) => (
  <button className="btn" title="MIDI and HID controllers: a tuning knob, buttons, faders" aria-label="Controllers" onClick={onClick}>
    ⎈
  </button>
);

export function TopBar({
  phone,
  onView,
  onAdd,
  onBand,
  onRecall,
}: {
  phone: boolean;
  onView: (g: Geometry, add?: boolean) => void;
  onAdd: (g: Geometry) => void;
  onBand: (b: Band, add?: boolean, xvtr?: string) => void;
  onRecall: (m: Monitor) => void;
}) {
  const plan = useStore((s) => s.bandPlan);
  const xvtr = useStore((s) => s.xvtr);
  const xvtrs = useStore((s) => s.radios.find((r) => r.radioId === s.bound)?.transverters ?? NONE);
  const set = useStore((s) => s.set);
  // The selected receiver's dial: the band it's in lit (a transverter's when one is in use there).
  const dial = useStore((s) => (s.selectedRx !== null ? Number(s.receivers[s.selectedRx]?.params?.freqMhz ?? -1n) / 1000 : -1));
  const onXv = !!xvtr && dial >= 0 && xvtrctl.offsetAt(dial) !== 0;
  // Every receiver's dial with its letter (in id order), as a string so the bar redraws only when one moves.
  const tuned = useStore((s) =>
    Object.keys(s.receivers)
      .map(Number)
      .sort((a, b) => a - b)
      .map((id, i) => `${String.fromCharCode(65 + i)}:${Number(s.receivers[id]?.params?.freqMhz ?? -1n) / 1000}`)
      .join(','),
  );
  const rxs = tuned ? tuned.split(',').map((t) => ({ letter: t.split(':')[0]!, hz: Number(t.split(':')[1]) })) : [];
  // (a receiver in the transverter's IF window is on the transverter's band, not the HF band under it)
  const onIf = (hz: number) => !!xvtr && xvtrctl.offsetAt(hz) !== 0;
  const hereOf = (lo: number, hi: number) => rxs.filter((r) => !onIf(r.hz) && r.hz >= lo && r.hz <= hi).map((r) => r.letter);
  const xvHere = rxs.filter((r) => onIf(r.hz)).map((r) => r.letter);
  // (what's in the bar, as far as its width goes)
  const bar = useRef<HTMLElement>(null);
  const radio = useStore((s) => s.radios.find((r) => r.radioId === s.bound));
  const receiveOnly = useStore((s) => !!s.status?.receiveOnly);
  const clock = useStore((s) => s.clock);
  const st = useStation();
  useTopFit(bar, [radio?.name, radio?.antenna, receiveOnly, clock, st.call, st.locator, ...plan.bands.map((b) => b.name), ...xvtrs.map((x) => x.name)].join('\n'), phone);
  return (
    <header className="top" ref={bar}>
      <a className="top-logo" href="https://hl2trx.com" target="_blank" rel="noopener noreferrer" title="hl2trx.com (a new tab)">
        <img src="/favicon.svg" width={24} height={24} alt="hl2trx" />
      </a>
      <RadioChip />
      <nav className="bands" aria-label="Bands">
        <button title="Another pane as this one, with a receiver of its own: the band buttons and the dial then move it (shift-click a band for a pane without one)" aria-label="New pane and receiver" onClick={() => onAdd(focusedGeom())}>
          +
        </button>
        <button onClick={(e) => onView({ center: (BAND_LO + BAND_HI) / 2, span: BAND_HI - BAND_LO }, e.shiftKey)}>Full</button>
        {plan.bands.map((b) => {
          // Lit: a receiver is on this band; underlined: the selected one is.
          const here = hereOf(b.lo, b.hi);
          const sel = !onXv && dial >= b.lo && dial <= b.hi;
          return (
            <button
              key={b.name + b.lo}
              className={`${here.length ? 'has' : ''} ${sel ? 'on' : ''}`}
              aria-current={sel ? 'true' : undefined}
              title={`${b.name}: ${(b.lo / 1e6).toFixed(4)}–${(b.hi / 1e6).toFixed(4)} MHz${here.length ? ` · receiver${here.length > 1 ? 's' : ''} ${here.join(', ')} here` : ''}. Tunes the receiver to where it was on this band; again: the band's next setting (3 kept a band). Shift-click: the band in a new pane`}
              onClick={(e) => onBand(b, e.shiftKey)}
            >
              {b.name}
            </button>
          );
        })}
        {xvtrs.map((x) => (
          <button
            key={'xv' + x.name}
            className={`xvtr-band ${xvtr === x.name ? 'chosen' : ''} ${xvtr === x.name && xvHere.length ? 'has' : ''} ${onXv && xvtr === x.name ? 'on' : ''}`}
            aria-pressed={xvtr === x.name}
            title={`Transverter ${x.name}: ${(x.rfHz / 1e6).toFixed(3)}–${((x.rfHz + x.widthHz) / 1e6).toFixed(3)} MHz on a ${(x.ifHz / 1e6).toFixed(3)} MHz IF (its pins, drive ≤ ${x.maxDrive}${x.pa ? '' : ', PA off'}). Frequencies show as its RF.`}
            onClick={(e) => onBand({ name: `xv:${x.name}`, lo: x.ifHz, hi: x.ifHz + x.widthHz, segments: [] }, e.shiftKey, x.name)}
          >
            {x.name}
          </button>
        ))}
        <button title="Edit the band plan" aria-label="Band plan" onClick={() => set({ bandPlanOpen: true })}>
          ⋯
        </button>
      </nav>
      {phone ? (
        <PhoneTools onRecall={onRecall} />
      ) : (
        <>
          <PanelsMenu />
          <Monitors onRecall={onRecall} />
          <LookupButton />
          <LogButton />
          <ScoreChip at="top" />
          <SpotsButton />
          <PropagationButton />
          <NetsButton />
          <NotifyButton />
          <So2rButton />
          <RotatorButton />
          <MqttButton />
          <ColoursMenu />
          <ControllersButton onClick={() => set({ ctlOpen: true })} />
          <button className="btn keys-btn" title="Keyboard shortcuts (?)" aria-label="Keyboard shortcuts" onClick={() => set({ keysOpen: true })}>
            ⌨
          </button>
        </>
      )}
    </header>
  );
}
