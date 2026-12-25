// A receiver's Decode button (its strip in the main window, and its own window's bar): with no decoder, a menu
// (FT8, FT4, FT2, FST4, WSPR, FST4W, PSK31 or JTTY where it is, or on a band's usual dial: USB, set for it; CW or RTTY where it is; packet on its own dials, some of them LSB); with one, its name, lit:
// its window, and beside it ▾, the same menu: another decoder in its place, or Stop.

import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { notify, useStore } from '../store';
import * as decwin from './decwin';
import * as D from '../engine/decoders/spec';
import { PACKET_DIALS } from '../engine/decoders/packetopts';
import * as panes from '../engine/panes';
import * as V from '../engine/vfos';
import { placePopup } from './popup';

export function DecodeButton({ rx, letter }: { rx: number; letter?: string }) {
  const spec = useStore((s) => s.decoders[rx]);
  const [menu, setMenu] = useState(false);
  const ref = useRef<HTMLSpanElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  // Placed inside the window, wherever the button has wrapped to: under it (above, without room), as far left or
  // right as it has to go to fit.
  useLayoutEffect(() => {
    const m = menuRef.current;
    const b = ref.current;
    if (!menu || !m || !b) return;
    placePopup(b, m, 'right');
  }, [menu]);
  // (closed by a click elsewhere, in whichever window it's in)
  useEffect(() => {
    if (!menu) return;
    const doc = ref.current?.ownerDocument ?? document;
    const away = (e: Event) => {
      if (!ref.current?.contains(e.target as Node)) setMenu(false);
    };
    doc.addEventListener('pointerdown', away, true);
    return () => doc.removeEventListener('pointerdown', away, true);
  }, [menu]);
  const showWin = () => {
    if (!decwin.show(rx)) notify('The browser didn’t open the decoder’s window: allow pop-ups for this page');
  };
  const now = spec ? D.modeOf(spec) : null;
  const go = (mode: D.AnyMode, dial?: number) => {
    setMenu(false);
    // (the one running, where it is: its window)
    if (mode === now && dial === undefined) return showWin();
    decwin.attach(rx, mode, dial);
  };
  const on = (m: D.AnyMode) => (m === now ? 'btn on' : 'btn');
  const which = letter ? `receiver ${letter}` : 'this receiver';
  return (
    <span className="dec-wrap" ref={ref}>
      {spec ? (
        <span className="dec-split">
          <button className="btn on dec-btn" title={`${D.label(spec)} is decoding ${which}: its window`} onClick={showWin}>
            {D.label(spec)}
            {letter ? ` ${letter}` : ''}
          </button>
          <button
            className={`btn on dec-more ${menu ? 'open' : ''}`}
            aria-expanded={menu}
            aria-haspopup="menu"
            aria-label="Another decoder"
            title={`Decode something else on ${which} (in place of ${D.label(spec)}), or stop`}
            onClick={() => setMenu(!menu)}
          >
            ▾
          </button>
        </span>
      ) : (
        <button className={`btn ${menu ? 'on' : ''}`} aria-expanded={menu} aria-haspopup="menu" title={`Decode ${which}: FT8, FT4, FT2, FST4, WSPR, FST4W, CW, RTTY, PSK31, JTTY, JS8, SSTV, packet`} onClick={() => setMenu(!menu)}>
          Decode{letter ? ` ${letter}` : ''}
        </button>
      )}
      {menu && (
        <div className="dec-menu" role="menu" ref={menuRef}>
          {spec && (
            <p className="dec-menu-note">
              {D.label(spec)} is decoding {which}. Another one here takes its place; to run both, decode on another receiver (click the spectrum to make one).
            </p>
          )}
          {(['ft8', 'ft4', 'ft2'] as const).map((m) => (
            <div key={m} className="dec-menu-row">
              <button className={on(m)} role="menuitem" title={`Decode ${D.MODE_NAME[m]} where this receiver is`} onClick={() => go(m)}>
                {D.MODE_NAME[m]} here
              </button>
              {D.DIALS[m].map((hz) => (
                <button key={hz} className="btn dec-band" role="menuitem" title={`${D.MODE_NAME[m]} on ${(hz / 1e6).toFixed(4).replace(/0+$/, '')} MHz, USB`} onClick={() => go(m, hz)}>
                  {D.bandOf(hz).replace(' m', '')}
                </button>
              ))}
            </div>
          ))}
          <div className="dec-menu-row">
            <button className={on('fst4')} role="menuitem" title="Decode FST4 (weaker signals than FT8, in periods of 15 s to 5 minutes) where this receiver is" onClick={() => go('fst4')}>
              FST4 here
            </button>
            {D.DIALS['fst4-60'].map((hz) => (
              <button key={hz} className="btn dec-band" role="menuitem" title={`FST4 on ${(hz / 1e6).toFixed(4).replace(/0+$/, '')} MHz, USB`} onClick={() => go('fst4', hz)}>
                {D.bandName(hz).replace(' m', '')}
              </button>
            ))}
          </div>
          <div className="dec-menu-row">
            <button className={on('wspr')} role="menuitem" title="Decode WSPR where this receiver is" onClick={() => go('wspr')}>
              WSPR here
            </button>
            {D.WSPR_DIALS.map((hz) => (
              <button key={hz} className="btn dec-band" role="menuitem" title={`WSPR on ${(hz / 1e6).toFixed(4).replace(/0+$/, '')} MHz, USB`} onClick={() => go('wspr', hz)}>
                {D.bandOf(hz).replace(' m', '')}
              </button>
            ))}
          </div>
          <div className="dec-menu-row">
            <button className={on('fst4w')} role="menuitem" title="Decode FST4W (beacons as WSPR's, weaker still, in periods of 2 to 30 minutes) where this receiver is" onClick={() => go('fst4w')}>
              FST4W here
            </button>
            {D.FST4W_DIALS.map((hz) => (
              <button key={hz} className="btn dec-band" role="menuitem" title={`FST4W on ${(hz / 1e6).toFixed(4).replace(/0+$/, '')} MHz, USB`} onClick={() => go('fst4w', hz)}>
                {D.bandName(hz).replace(' m', '')}
              </button>
            ))}
          </div>
          <div className="dec-menu-row">
            <button className={on('cw')} role="menuitem" title="Read CW where this receiver is (in CW, a station on frequency is heard at the pitch)" onClick={() => go('cw')}>
              CW here
            </button>
            <button className={on('rtty')} role="menuitem" title="Read and send RTTY where this receiver is (45.45 baud, 170 Hz shift; USB, the mark the higher tone)" onClick={() => go('rtty')}>
              RTTY here
            </button>
          </div>
          <div className="dec-menu-row">
            <button className={on('psk')} role="menuitem" title="Read and send PSK31, PSK63 and QPSK31 where this receiver is: every signal in the passband listed with its text" onClick={() => go('psk')}>
              PSK31 here
            </button>
            {D.PSK_DIALS.map((hz) => (
              <button key={hz} className="btn dec-band" role="menuitem" title={`PSK31 on ${(hz / 1e6).toFixed(3)} MHz, USB`} onClick={() => go('psk', hz)}>
                {D.pskDialName(hz)}
              </button>
            ))}
          </div>
          <div className="dec-menu-row">
            <button className={on('jtty')} role="menuitem" title="Read and send JTTY (WSJT-X's keyboard mode) where this receiver is" onClick={() => go('jtty')}>
              JTTY here
            </button>
            {D.JTTY_DIALS.map((hz) => (
              <button key={hz} className="btn dec-band" role="menuitem" title={`JTTY on ${(hz / 1e6).toFixed(3)} MHz, USB`} onClick={() => go('jtty', hz)}>
                {D.jttyDialName(hz)}
              </button>
            ))}
          </div>
          <div className="dec-menu-row">
            <button className={on('js8')} role="menuitem" title="Read and send JS8 (JS8Call's weak-signal chat) where this receiver is" onClick={() => go('js8')}>
              JS8 here
            </button>
            {D.JS8_DIALS.map((hz) => (
              <button key={hz} className="btn dec-band" role="menuitem" title={`JS8 on ${(hz / 1e6).toFixed(4).replace(/0$/, '')} MHz, USB`} onClick={() => go('js8', hz)}>
                {hz >= 144e6 ? '2' : hz >= 50e6 ? '6' : D.bandOf(hz).replace(' m', '')}
              </button>
            ))}
          </div>
          <div className="dec-menu-row">
            <button className={on('sstv')} role="menuitem" title="Receive and send SSTV pictures where this receiver is (on its sideband: lower below 10 MHz, as SSTV goes)" onClick={() => go('sstv')}>
              SSTV here
            </button>
            {D.SSTV_DIALS.map((d) => (
              <button key={d.hz} className="btn dec-band" role="menuitem" title={`SSTV on ${(d.hz / 1e6).toFixed(3)} MHz, ${d.lsb ? 'LSB' : 'USB'}`} onClick={() => go('sstv', d.hz)}>
                {D.bandOf(d.hz).replace(' m', '')}
              </button>
            ))}
          </div>
          <div className="dec-menu-row">
            <button className={on('packet')} role="menuitem" title="Read and send AX.25 packet (APRS, keyboards, mailboxes) where this receiver is, as last set: 300 baud to 9600, and a KISS TNC for other programs" onClick={() => go('packet')}>
              Packet here
            </button>
            {PACKET_DIALS.map((d) => (
              <button key={d.hz} className="btn dec-band" role="menuitem" title={`Packet on ${(d.hz / 1e6).toFixed(5).replace(/0+$/, '')} MHz, ${d.lsb ? 'LSB' : 'USB'}: ${d.who}`} onClick={() => go('packet', d.hz)}>
                {d.name}
              </button>
            ))}
          </div>
          {spec && (
            <div className="dec-menu-row">
              <button
                className="btn"
                role="menuitem"
                title={`Stop ${D.label(spec)} on ${which} (and close its window)`}
                onClick={() => {
                  setMenu(false);
                  decwin.detach(rx);
                }}
              >
                Stop {D.label(spec)}
              </button>
            </div>
          )}
        </div>
      )}
    </span>
  );
}

/** A main-window pane's decode buttons, beside its band: each receiver in view that's decoding (lit: its window), and
 * the pane's own receiver (the active one if it's here, else the one nearest the middle) if it isn't. Lettered when
 * the pane shows more than one receiver. */
export function PaneDecode({ view, paneKey }: { view: { center: number; span: number }; paneKey: number }) {
  const receivers = useStore((s) => s.receivers);
  const decoders = useStore((s) => s.decoders);
  const sel = useStore((s) => s.selectedRx);
  // (the pane's own receivers: those on the spectrum it draws, the radio's, an UberSDR receiver's or a KiwiSDR
  // (Offload) box's)
  const src = useStore((s) => s.paneSources[paneKey] ?? 0);
  const ids = Object.keys(receivers).map(Number).sort((a, b) => a - b);
  const list = ids.filter((id) => panes.sourceOf(id, receivers) === src).map((id) => ({ id, freq: Number(receivers[id]!.params?.freqMhz ?? 0n) / 1000 }));
  const inView = list.filter((x) => Math.abs(x.freq - view.center) <= view.span / 2).map((x) => x.id);
  if (!inView.length) return null;
  const own = panes.paneReceiver(list, sel, view);
  const show = inView.filter((id) => decoders[id] || id === own);
  const letter = (id: number) => (inView.length > 1 ? V.letter(ids, id) : undefined);
  return (
    <>
      {show.map((id) => (
        <DecodeButton key={id} rx={id} letter={letter(id)} />
      ))}
    </>
  );
}
