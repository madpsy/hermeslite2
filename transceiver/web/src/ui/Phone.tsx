// A phone's controls, under the spectrum: the pad or one panel, the PTT's row, and the row of groups the panels are
// found through (engine/phone.ts). The panels are the dock's own, put in this frame instead of the dock's.

import { useEffect, useState } from 'react';
import * as G from '../engine/phone';
import * as P from '../engine/prefs';
import { useStore } from '../store';
import * as digi from './digictl';
import * as divctl from './divctl';
import { setPhonePanel, Slot, useDock } from './Dock';
import { openKiwi } from './Kiwi';
import { openOpenings } from './openctl';
import { openRotator } from './Rotator';
import { openUsb } from './Usb';

/** The panels that open over the page here: they need its whole height. */
const OVER: Record<string, () => void> = {
  rotator: openRotator,
  openings: () => openOpenings(),
  kiwi: openKiwi,
  usb: openUsb,
  diversity: () => {
    const rx = useStore.getState().selectedRx;
    if (rx !== null) divctl.open(rx);
  },
};

/** The pad, or the panel chosen, with its name and the way back. */
export function PhonePanel() {
  const id = useDock((s) => s.phone);
  const [tall, setTall] = useState(() => P.get('phoneTall'));
  if (id === G.DIGITAL) return null;
  if (id === G.PAD)
    return (
      <div className="phone-panel">
        <Slot key={id} id={id} className="phone-slot panel-body" />
      </div>
    );
  return (
    <section className={`phone-panel other ${tall ? 'tall' : ''}`} aria-label={G.titleOf(id)}>
      <header className="phone-head">
        <button
          type="button"
          className="phone-title"
          aria-expanded={tall}
          title={tall ? 'Shorter: more of the spectrum' : 'Taller: more of the panel'}
          onClick={() => {
            setTall(!tall);
            P.put('phoneTall', !tall);
          }}
        >
          <b>{G.titleOf(id)}</b>
          <i aria-hidden="true" />
        </button>
        <button type="button" aria-label="Close: back to the pad" onClick={() => setPhonePanel(G.PAD)}>
          ✕
        </button>
      </header>
      <Slot key={id} id={id} className="phone-slot panel-body" />
    </section>
  );
}

/** The row at the foot: the pad, and the groups, each opening its list over the sheet. */
export function PhoneTabs({ keyed }: { keyed: boolean }) {
  const id = useDock((s) => s.phone);
  const [menu, setMenu] = useState<string | null>(null);
  const running = useStore((s) => digi.tabOf(s.decoders));
  const here = G.groupOf(id);
  const list = G.GROUPS.find((g) => g.id === menu);
  useEffect(() => {
    if (!menu) return;
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && setMenu(null);
    window.addEventListener('keydown', esc);
    return () => window.removeEventListener('keydown', esc);
  }, [menu]);
  return (
    <>
      {/* (a tap anywhere else puts the list away, and does nothing else) */}
      {list && <div className="phone-scrim" onClick={() => setMenu(null)} aria-hidden="true" />}
      <div className="phone-foot">
        {list && (
          <nav className="phone-list" aria-label={list.title}>
            {list.panels.map((p) => (
              <button
                key={p}
                type="button"
                className={p === id ? 'on' : ''}
                aria-current={p === id ? 'true' : undefined}
                onClick={() => {
                  setMenu(null);
                  if (OVER[p]) OVER[p]();
                  else setPhonePanel(p);
                }}
              >
                {G.titleOf(p)}
              </button>
            ))}
          </nav>
        )}
        <nav className="sheet-tabs" aria-label="Controls">
          <button
            type="button"
            className={id === G.PAD ? 'on' : ''}
            aria-current={id === G.PAD ? 'true' : undefined}
            onClick={() => {
              setMenu(null);
              setPhonePanel(G.PAD);
            }}
          >
            Pad
          </button>
          {/* (named for what's decoding, while something is) */}
          <button
            type="button"
            className={`${id === G.DIGITAL ? 'on' : ''} ${running ? 'running' : ''}`}
            aria-current={id === G.DIGITAL ? 'true' : undefined}
            aria-label={running ? `Digital modes: ${running} running` : 'Digital modes'}
            onClick={() => {
              setMenu(null);
              setPhonePanel(G.DIGITAL);
            }}
          >
            {running || 'Digital'}
          </button>
          {G.GROUPS.map((g) => (
            <button
              key={g.id}
              type="button"
              className={`${here === g ? 'on' : ''} ${menu === g.id ? 'open' : ''} ${g.id === 'transmit' && keyed ? 'keyed' : ''}`}
              aria-expanded={menu === g.id}
              aria-haspopup="true"
              onClick={() => setMenu(menu === g.id ? null : g.id)}
            >
              {g.title}
            </button>
          ))}
        </nav>
      </div>
    </>
  );
}
