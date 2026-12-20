// The diversity wiring dialog: the partner radio (when there are more than two), how the two share one clock (each
// way drawn), the clock settings that wiring needs set (offered, ticked), a warning when the radio that transmits
// would take its clock from one that only receives, and Pair (DivPairSet) or Unpair. Drawn in the document it's
// rendered into (the main page, or the Diversity window's own window), never with the browser's dialogs.

import { useEffect, useId, useRef, useState } from 'react';
import { useStore } from '../store';
import * as W from '../engine/divpair';
import * as divctl from './divctl';
import { winOf } from './winof';

const short = (s: string, n = 14) => (s.length > n ? `${s.slice(0, n - 1)}…` : s);

/** One wiring drawn: the radio giving the clock on the left (its name, A or B, whether it transmits), its CL2's
 * cable to the other's CL1; a GPSDO's into one CL1 or both; or the two on their own crystals. */
export function WiringDiagram({ w, a, b }: { w: W.Wiring; a: W.RadioLike; b: W.RadioLike }) {
  const id = useId().replace(/:/g, '');
  const src = W.sourceOf(w);
  const [left, right] = src === b.radioId ? [b, a] : [a, b];
  const tag = (r: W.RadioLike) => `${r.radioId === a.radioId ? 'A' : 'B'} · ${W.canTx(r) ? 'transmits' : 'receive only'}`;
  const box = (r: W.RadioLike, x: number) => (
    <g className="divw-radio">
      <rect x={x} y={46} width={90} height={46} rx={3} />
      <text x={x + 45} y={73} textAnchor="middle" className="divw-name">
        {short(r.name)}
      </text>
      <text x={x + 45} y={86} textAnchor="middle" className="divw-tag">
        {tag(r)}
      </text>
      <rect x={x + 10} y={46} width={24} height={11} className="divw-port" />
      <text x={x + 22} y={54.5} textAnchor="middle" className="divw-portl">
        CL1
      </text>
      <rect x={x + 56} y={46} width={24} height={11} className="divw-port" />
      <text x={x + 68} y={54.5} textAnchor="middle" className="divw-portl">
        CL2
      </text>
    </g>
  );
  const arrow = `url(#${id}a)`;
  // (the ports: the left radio's CL1 at 32, CL2 at 78; the right's CL1 at 162)
  const link = (
    <>
      <path className="divw-cable" d="M78 46 C78 20, 162 20, 162 44" markerEnd={arrow} />
      <text x={120} y={24} textAnchor="middle" className="divw-note">
        76.8 MHz
      </text>
    </>
  );
  const gpsdo = (x: number, wdt: number) => (
    <g className="divw-gpsdo">
      <rect x={x} y={2} width={wdt} height={20} rx={3} />
      <text x={x + wdt / 2} y={15.5} textAnchor="middle" className="divw-name">
        GPSDO 10 MHz
      </text>
    </g>
  );
  return (
    <svg className="divw-svg" viewBox="0 0 240 96" role="img" aria-label={W.wiringTitle(w, a, b)}>
      <defs>
        <marker id={`${id}a`} viewBox="0 0 8 8" refX="7" refY="4" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
          <path d="M0 0 L8 4 L0 8 z" className="divw-head" />
        </marker>
      </defs>
      {w.kind === 'hl2' && link}
      {w.kind === 'gpsdo' && (
        <>
          {gpsdo(80, 80)}
          <path className="divw-cable" d="M100 22 C100 34, 32 30, 32 44" markerEnd={arrow} />
          <path className="divw-cable" d="M140 22 C140 34, 162 30, 162 44" markerEnd={arrow} />
        </>
      )}
      {w.kind === 'gpsdo-via' && (
        <>
          {gpsdo(2, 70)}
          <path className="divw-cable" d="M32 22 L32 44" markerEnd={arrow} />
          {link}
        </>
      )}
      {w.kind === 'none' && (
        <>
          <line className="divw-none" x1={104} y1={69} x2={136} y2={69} />
          <path className="divw-x" d="M114 63 L126 75 M126 63 L114 75" />
          <text x={120} y={36} textAnchor="middle" className="divw-note">
            each on its own crystal
          </text>
        </>
      )}
      {box(left, 10)}
      {box(right, 140)}
    </svg>
  );
}

/** What each wiring means, in a sentence. */
function wiringNote(w: W.Wiring): string {
  switch (w.kind) {
    case 'hl2':
      return 'One HL2 clocks the other: a cable from its CL2 (76.8 MHz out) to the other’s CL1 (76.8 MHz in).';
    case 'gpsdo':
      return 'A GPSDO, or any 10 MHz reference, into both radios’ CL1.';
    case 'gpsdo-via':
      return 'A GPSDO, or any 10 MHz reference, into one radio’s CL1; its CL2 (76.8 MHz out) into the other’s CL1.';
    case 'none':
      return 'Each radio on its own crystal. Combining needs one clock, so Combined won’t combine (you hear the reference); A, B, Highest SNR and Stereo still work.';
  }
}

export function WiringDialog() {
  const req = divctl.useDiv((s) => s.wiring);
  if (!req) return null;
  return <Wiring enable={req.enable} rx={req.rx} />;
}

function Wiring({ enable, rx }: { enable: boolean; rx: number | null }) {
  const radios = useStore((s) => s.radios);
  // (the receiver's radio: the one held, or another HL2 it's on beside it)
  const bound = useStore((s) => (rx !== null ? s.receivers[rx]?.radioRx?.radioId : undefined) || s.bound);
  const pairs = useStore((s) => s.divPairs);
  const full = useStore((s) => s.access) === 'full';
  const a = radios.find((r) => r.radioId === bound);
  const pair = W.pairOf(pairs, radios, bound);
  const cands = W.candidates(radios, bound);
  const [partner, setPartner] = useState<number | null>(() => pair?.partner ?? cands[0]?.radioId ?? null);
  const [choice, setChoice] = useState<W.Wiring | null>(null);
  const [setClocks, setSetClocks] = useState(true);
  const ref = useRef<HTMLElement>(null);
  const b = radios.find((r) => r.radioId === partner);
  const pre = a && b ? W.preselect(a, b, pair?.partner === b.radioId ? pair.wiring : '') : null;
  // (what the clock settings say now, if they say it without doubt)
  const asSet = a && b ? W.preselect(a, b) : null;
  const w = choice ?? pre;
  const changes = w && a && b ? W.clockChanges(w, a, b) : [];
  const warn = w && a && b ? W.txWarning(w, a, b) : null;
  const rev = warn && w && a && b ? W.reversed(w, a, b) : null;
  const savedHere = !!pair && pair.partner === partner;
  const name = useId();

  useEffect(() => {
    const win = winOf(ref.current);
    (ref.current?.querySelector<HTMLInputElement>('input[type=radio]:checked') ?? ref.current?.querySelector<HTMLInputElement>('input[type=radio], select'))?.focus();
    const esc = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.stopPropagation();
        divctl.closeWiring();
      }
    };
    win.addEventListener('keydown', esc, true);
    return () => win.removeEventListener('keydown', esc, true);
  }, []);

  const doPair = () => {
    if (!a || !b || !w) return;
    divctl.confirmPair(a.radioId, b.radioId, W.wiringString(w, radios), setClocks ? changes : []);
  };

  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && divctl.closeWiring()}>
      <section className="picker divw" role="dialog" aria-modal="true" aria-label="Diversity wiring" ref={ref}>
        <header>
          <h2>Diversity: the second radio and its clock</h2>
          <button className="btn" aria-label="Close" onClick={() => divctl.closeWiring()}>
            ✕
          </button>
        </header>
        <div className="divw-body">
          <p className="divw-intro">
            Combining two radios needs them on one clock. Choose how yours are wired: the radios’ clock settings are checked against it, and set to it if you want. A radio may itself be
            fed from elsewhere (a chain is fine), as long as both end up on the same clock.
          </p>
          {!a && <p className="warn-text">Take a radio first: diversity pairs the radio you hold with another.</p>}
          {a && cands.length === 0 && <p className="warn-text">Only one radio is known: add a second HL2 (Radios) to pair it.</p>}
          {a && cands.length > 1 && (
            <label className="divw-partner">
              <span className="st-l">Second radio (B)</span>
              <select
                value={partner ?? ''}
                onChange={(e) => {
                  setPartner(Number(e.target.value));
                  setChoice(null);
                }}
              >
                {cands.map((r) => (
                  <option key={r.radioId} value={r.radioId}>
                    {r.name}
                    {W.canTx(r) ? '' : ' (receive only)'}
                  </option>
                ))}
              </select>
            </label>
          )}
          {a && b && (
            <p className="divw-radios">
              <span>
                <b>A</b> {a.name}: {W.clockText(W.clockOf(a))} · {W.canTx(a) ? 'transmits' : 'receive only'}
              </span>
              <span>
                <b>B</b> {b.name}: {W.clockText(W.clockOf(b))} · {W.canTx(b) ? 'transmits' : 'receive only'}
              </span>
            </p>
          )}
          {a && b && (
            <fieldset className="divw-choices">
              <legend className="st-l">Wiring</legend>
              {W.wirings(a, b).map((x, i) => {
                const on = W.sameWiring(x, w);
                const fits = W.sameWiring(x, asSet);
                return (
                  <label key={i} className={`divw-choice ${on ? 'on' : ''}`}>
                    <input type="radio" name={name} checked={on} onChange={() => setChoice(x)} />
                    <WiringDiagram w={x} a={a} b={b} />
                    <span className="divw-title">
                      {W.wiringTitle(x, a, b)}
                      {fits && <span className="divw-fits"> · as set now</span>}
                    </span>
                  </label>
                );
              })}
            </fieldset>
          )}
          {a && b && !w && <p className="divw-note-text">The clock settings don’t say how these two are wired: choose the way they are.</p>}
          {w && <p className="divw-note-text">{wiringNote(w)}</p>}
          {warn && (
            <div className="div-alert warn" role="alert">
              <p>
                {warn.tx.name} transmits, and with this wiring it takes its clock from {warn.source.name}, which only receives. Restarting, flashing or unplugging {warn.source.name} takes{' '}
                {warn.tx.name}’s clock away, transmitting included.
              </p>
              {rev && (
                <button className="btn" onClick={() => setChoice(rev)}>
                  Turn it round ({warn.tx.name} gives the clock)
                </button>
              )}
            </div>
          )}
          {changes.length > 0 && (
            <div className="div-alert">
              <p>The radios’ clock settings don’t match this wiring:</p>
              <ul>
                {changes.map((c) => (
                  <li key={c.radioId}>
                    {c.name}: {W.clockText(c.was)} → <b>{W.clockText(c)}</b>
                  </li>
                ))}
              </ul>
              <label className="dec-check">
                <input type="checkbox" checked={setClocks} onChange={(e) => setSetClocks(e.target.checked)} />
                Set them as I pair the radios
              </label>
            </div>
          )}
          {!full && <p className="warn-text">Pairing radios is a radio setting: sign in, or use the computer the server runs on.</p>}
        </div>
        <div className="confirm-foot">
          {savedHere && a && b && (
            <button className="btn danger divw-unpair" disabled={!full} onClick={() => divctl.unpair(a.radioId, b.radioId)} title={`Unpair ${a.name} and ${b.name} (diversity on them stops)`}>
              Unpair
            </button>
          )}
          <button className="btn" onClick={() => divctl.closeWiring()}>
            Cancel
          </button>
          <button className="btn primary" disabled={!full || !a || !b || !w} onClick={doPair}>
            {savedHere ? 'Save' : 'Pair'}
            {setClocks && changes.length ? ', set the clocks' : ''}
            {enable ? ' and turn on' : ''}
          </button>
        </div>
      </section>
    </div>
  );
}
