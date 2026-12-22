// The RX filters panel: the filter board's receive filters, as the operator chooses them (automatic, the band's,
// or by hand: the high-pass and one low-pass), what they let through, and the receivers they cut. Transmit always
// has the band's own low-pass: nothing here touches it.

import { useEffect, useRef, useState } from 'react';
import { FilterGraph } from './FilterGraph';
import { gainDb, gainOver, WHOLE_DB } from '../engine/n2adr';
import * as bandplan from '../engine/bandplan';
import * as P from '../engine/prefs';
import { notify, useStore } from '../store';
import * as oc from '../engine/oc';
import * as vfo from '../engine/vfo';
import * as V from '../engine/vfos';

const MODES: [string, string, string][] = [
  ['auto', 'Auto', 'The filters that pass every receiver: the high-pass unless one is below 3 MHz, and the lowest low-pass above the highest'],
  ['band', 'Band', 'The operating band’s own: its low-pass, and the high-pass above 160 m (sharpest; receivers on other bands are cut)'],
  ['manual', 'Manual', 'As chosen here: the high-pass or not, and one low-pass or none'],
];

const mhz = (hz: number) => (hz / 1e6).toFixed(3).replace(/\.?0+$/, '');

/** What the filters do to a band, in words (its chart has their curve only where they cut it). */
function filtersOver(code: number, b: { lo: number; hi: number }): string {
  const { min, max } = gainOver(code, b.lo, b.hi);
  if (min > -WHOLE_DB) return 'filters pass it all';
  const [a, z] = [Math.round(-max), Math.round(-min)];
  return `filters cut ${a === z ? a : `${a}–${z}`} dB`;
}

export function RxFilterPanel() {
  const bound = useStore((s) => s.bound);
  const r = useStore((s) => s.radios.find((x) => x.radioId === s.bound));
  const status = useStore((s) => s.status);
  const receivers = useStore((s) => s.receivers);
  const send = useStore((s) => s.send);
  // (what a filter button would switch in, while the pointer is on it: drawn dashed)
  const [preview, setPreview] = useState<number | null>(null);
  // The chart: the whole range, or the band the selected receiver is on (outside one, the whole range again).
  const [view, setView] = useState(() => P.get('rxFilterView'));
  const putView = (v: 'wide' | 'band') => (P.put('rxFilterView', v), setView(v));
  const dial = useStore((s) => (s.selectedRx !== null ? vfo.rxHz(s.receivers[s.selectedRx]?.params) : 0));
  const plan = useStore((s) => s.bandPlan);
  const here = bandplan.at(plan, dial).band;
  const board = r?.filterBoard || 'none';
  const code = status?.rxOc ?? 0;
  const lo = status?.rxPassLoHz ?? 0;
  const hi = status?.rxPassHiHz ?? 0;
  const ids = Object.keys(receivers).map(Number);
  const cut = oc.cutBy(
    ids.map((id) => ({ id, hz: vfo.rxHz(receivers[id]?.params) })),
    lo,
    hi,
  );

  // A change that cuts a receiver it didn't: said once.
  // (not for what was cut already when the panel came up; only when the cut set changes)
  const was = useRef<string | null>(null);
  const key = cut.map((c) => `${c.id}${c.side}`).join(',');
  useEffect(() => {
    const before = was.current;
    was.current = key;
    if (before === null || board !== 'n2adr') return;
    const had = new Set(before.split(',').filter(Boolean));
    const fresh = cut.filter((c) => !had.has(`${c.id}${c.side}`));
    if (fresh.length)
      notify(`RX filters: ${fresh.map((c) => `${V.letter(ids, c.id)} (${mhz(c.hz)} MHz)`).join(', ')} now outside them, attenuated`);
  }, [key]);

  if (bound === null || !r) return null;
  if (board !== 'n2adr')
    return (
      <section className="rxstrip rxp rxfilt" aria-label="RX filters">
        <div className="dim">No filter board on this radio (Radios › OC pins sets one): nothing filters the receivers.</div>
      </section>
    );

  const mode = r.ocRxFilter || 'manual';
  const manual = mode === 'manual' || mode === 'off';
  // What's switched in now: by hand, as set; else as the server worked it out.
  const hpf = manual ? mode !== 'off' && r.ocRxHpf : !!(code & oc.N2ADR_HPF);
  const lpf = manual ? (mode === 'off' ? 0 : r.ocRxLpf) : (oc.LPFS.find((l) => code & l.code)?.code ?? 0);
  const set = (f: string, h: boolean, l: number) => send({ case: 'rxFilterSet', value: { rxFilter: f, hpf: h, lpf: l } } as never);
  const shown = manual ? 'manual' : mode;
  const codeOf = (h: boolean, l: number) => (h ? oc.N2ADR_HPF : 0) | l;
  const hover = (c: number) => ({ onPointerEnter: () => setPreview(c), onPointerLeave: () => setPreview(null), onFocus: () => setPreview(c), onBlur: () => setPreview(null) });

  return (
    <section className="rxstrip rxp rxfilt" aria-label="RX filters">
      <div className="rxfilt-row">
        <span className="seg" role="radiogroup" aria-label="Receive filters">
          {MODES.map(([m, name, title]) => (
            <button
              key={m}
              role="radio"
              aria-checked={shown === m}
              className={shown === m ? 'on' : ''}
              title={title}
              // (by hand: from what's switched in now, so nothing changes until a filter is picked)
              onClick={() => set(m, hpf, lpf)}
            >
              {name}
            </button>
          ))}
        </span>
      </div>
      <div className="rxfilt-row">
        <button
          className={`btn rxfilt-f ${hpf ? 'on' : ''} ${manual ? '' : 'auto'}`}
          aria-pressed={hpf}
          {...hover(codeOf(!hpf, lpf))}
          title="The high-pass: 3 dB down at 2.5 MHz, keeping medium-wave broadcast out of the ADC; it costs 160 m 15–18 dB (flat from 3 MHz)"
          onClick={() => set('manual', !hpf, lpf)}
        >
          HPF
        </button>
        <span className="seg rxfilt-lpf" role="radiogroup" aria-label="Receive low-pass">
          <button role="radio" aria-checked={lpf === 0} className={lpf === 0 ? `on ${manual ? '' : 'auto'}` : ''} title="No low-pass" {...hover(codeOf(hpf, 0))} onClick={() => set('manual', hpf, 0)}>
            none
          </button>
          {oc.LPFS.map((l) => (
            <button
              key={l.code}
              role="radio"
              aria-checked={lpf === l.code}
              className={lpf === l.code ? `on ${manual ? '' : 'auto'}` : ''}
              title={`The ${l.name} m low-pass: passes up to ${mhz(l.top)} MHz`}
              {...hover(codeOf(hpf, l.code))}
              onClick={() => set('manual', hpf, l.code)}
            >
              {l.name}
            </button>
          ))}
        </span>
      </div>
      <div className="rxfilt-now dim" role="status">
        {oc.rxFilterText(board, code)} · {hi > 0 && lo >= hi ? 'passes nothing (the high-pass is above the low-pass)' : `passes ${lo > 0 ? mhz(lo) : '0'}–${hi > 0 ? mhz(hi) : '38.4'} MHz`}
        {!manual && ' (worked out)'}
      </div>
      <FilterGraph code={code} preview={preview} band={view === 'band' && here ? here : null} rx={ids.map((id) => ({ label: V.letter(ids, id), hz: vfo.rxHz(receivers[id]?.params) })).filter((x) => x.hz > 0)} />
      <div className="rxfilt-row">
        <span className="seg" role="radiogroup" aria-label="The chart shows">
          <button role="radio" aria-checked={view === 'wide'} className={view === 'wide' ? 'on' : ''} title="The chart: 1.5–40 MHz" onClick={() => putView('wide')}>
            Wide
          </button>
          <button
            role="radio"
            aria-checked={view === 'band'}
            className={view === 'band' ? 'on' : ''}
            title="The chart: the selected receiver’s band only (4.7 kHz steps: it’s always the wideband data); with the receiver outside a band, the whole range"
            onClick={() => putView('band')}
          >
            Per Band
          </button>
        </span>
        {view === 'band' && <span className="dim rxfilt-now">{here ? `${here.name} m · ${filtersOver(code, here)}` : 'not in a band: all shown'}</span>}
      </div>
      {cut.length > 0 && (
        <ul className="rxfilt-cut" role="alert">
          {cut.map((c) => (
            <li key={c.id}>
              {V.letter(ids, c.id)} {mhz(c.hz)} MHz is {c.side === 'below' ? 'below the high-pass' : `above the ${oc.LPFS.find((l) => lpf === l.code || code & l.code)?.name ?? ''} m low-pass`}: {Math.round(-gainDb(code, c.hz))} dB down
            </li>
          ))}
        </ul>
      )}
      <div className="rxfilt-note dim">Transmit always uses the band’s own low-pass.</div>
    </section>
  );
}
