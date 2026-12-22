// The parts of a phone's pad: a control that turns on a barrel (its button in the row, the barrel over the row while it's
// out), a choice in a few pixels, the signal's reading, and the pages of buttons a swipe turns.

import { useEffect, useRef, useState, type ReactNode } from 'react';
import * as cal from '../engine/calib';
import * as Pad from '../engine/pad';
import * as panes from '../engine/panes';
import * as bandplan from '../engine/bandplan';
import * as P from '../engine/prefs';
import * as SM from '../engine/smeter';
import { useStore } from '../store';
import { Barrel } from './Barrel';
import { usePanel } from './Dock';
import { padOpen, usePad, type PadBarrel } from './padctl';
import * as tune from './tunectl';

/** A value as it was last set, for as long as its echo takes: a turned barrel builds on where it is, not on what the
 * server has got to. */
function useHeld(value: number, apply: (v: number) => void): [() => number, (v: number) => void] {
  const held = useRef({ v: value, until: 0 });
  const [, redraw] = useState(0);
  const t = useRef(0);
  useEffect(() => () => window.clearTimeout(t.current), []);
  const now = () => (performance.now() < held.current.until ? held.current.v : value);
  return [
    now,
    (v) => {
      held.current = { v, until: performance.now() + 900 };
      window.clearTimeout(t.current);
      t.current = window.setTimeout(() => redraw((n) => n + 1), 920);
      redraw((n) => n + 1);
      apply(v);
    },
  ];
}

/** A pad button that has a barrel: its name and value. */
export function Opener({ id, name, value, on = false }: { id: PadBarrel; name: string; value: string; on?: boolean }) {
  return (
    <button type="button" className={`btn pad-open ${on ? 'on' : ''}`} aria-label={`${name}, ${value}`} aria-expanded={false} onClick={() => padOpen(id)}>
      <span>{name}</span>
      <b>{value}</b>
    </button>
  );
}

/** The barrel itself, over the row: its button (puts it away), the barrel, and what else there is to do with it. */
export function Turn({
  name,
  list,
  value,
  text,
  apply,
  every = 1,
  notch = 52,
  off,
  children,
}: {
  name: string;
  /** Its values, ascending. */
  list: readonly number[];
  value: number;
  text: (v: number) => string;
  apply: (v: number) => void;
  /** A figure on every so many. */
  every?: number;
  notch?: number;
  /** What its button says instead, while it's off. */
  off?: string;
  children?: ReactNode;
}) {
  const [now, put] = useHeld(value, apply);
  const v = now();
  const at = Pad.placeOf(list, v);
  return (
    <div className="pad-turn">
      <button type="button" className="btn pad-open on" aria-label={`${name}, ${off ?? text(v)}: put away`} aria-expanded onClick={() => padOpen(null)}>
        <span>{name} ▾</span>
        <b>{off ?? text(v)}</b>
      </button>
      <Barrel
        label={name}
        now={v}
        text={text(v)}
        notch={notch}
        side={7}
        tick={(i) => {
          const x = list[at + i];
          if (x === undefined) return null;
          const major = (at + i) % every === 0;
          return { major, text: major ? text(x) : undefined };
        }}
        step={(n) => {
          const was = now();
          const next = Pad.stepIn(list, was, n);
          if (next !== was) put(next);
          return next !== was;
        }}
      />
      {children}
    </div>
  );
}

/** A choice from a list in as little room as its text: the phone's own picker, over a label. */
export function Pick<T extends string | number>({ label, text, value, options, onChange }: { label: string; text: string; value: T; options: { v: T; text: string; off?: boolean }[]; onChange: (v: string) => void }) {
  return (
    <label className="pad-pick">
      <span aria-hidden="true">{text}</span>
      <select aria-label={label} value={value} onChange={(e) => onChange(e.target.value)}>
        {options.map((o) => (
          <option key={o.v} value={o.v} disabled={o.off}>
            {o.text}
          </option>
        ))}
      </select>
    </label>
  );
}

/** The signal in two small lines (S-units, and the SNR); transmitting, the power and the SWR. A tap opens the meter. */
export function PadSignal({ id, hz, remote }: { id: number; hz: number; remote: boolean }) {
  const db = useStore((s) => s.signal[id]);
  const snr = useStore((s) => s.snr[id]?.db);
  const tx = SM.useTxNow((x) => x.st);
  const [, open] = usePanel('meter');
  const keyed = !!tx?.keyed;
  const has = db !== undefined && Number.isFinite(db);
  const pwr = keyed ? SM.txScale('pwr', tx, true) : null;
  const swr = keyed ? SM.txScale('swr', tx, true) : null;
  const top = pwr ? pwr.text : !has ? '--' : remote ? `${db.toFixed(0)} dB` : cal.sUnits(db, hz).label;
  const under = swr ? `SWR ${swr.short}` : snr !== undefined && Number.isFinite(snr) ? `${Math.max(-20, snr).toFixed(0)} dB` : '';
  return (
    <button
      type="button"
      className={`pad-sig ${keyed ? 'tx' : ''} ${pwr && swr ? SM.levelOf(swr) || SM.levelOf(pwr) : ''}`}
      aria-label={keyed ? `Power ${top}, ${under}` : `Signal ${top}, over the noise ${under}`}
      onClick={() => open(true)}
    >
      <b>{top}</b>
      <span>{under}</span>
    </button>
  );
}

/** How wide the spectrum is, in the focused pane. */
export function useSpan(): number {
  return useStore((s) => (s.layout.panes.find((p) => p.key === s.layout.focus) ?? s.layout.panes[0])?.span ?? 0);
}
function setView(g: { center: number; span: number }): void {
  const st = useStore.getState();
  const next = panes.setPaneGeometry(st.layout, st.layout.focus, g);
  panes.saveLayout(next);
  st.set({ layout: next });
}
export function ZoomTurn({ rx }: { rx: number }) {
  const span = useSpan();
  const dial = () => tune.dialOf(rx);
  return (
    <Turn
      name="Zoom"
      list={Pad.ZOOMS}
      value={-span}
      text={(v) => Pad.spanText(-v)}
      apply={(v) => {
        const l = useStore.getState().layout;
        const p = l.panes.find((x) => x.key === l.focus) ?? l.panes[0];
        if (p) setView(Pad.zoomTo(p, dial(), -v));
      }}
    >
      <button
        type="button"
        className="btn"
        title="The whole band"
        onClick={() => {
          const b = bandplan.at(useStore.getState().bandPlan, dial()).band;
          if (b) setView({ center: (b.lo + b.hi) / 2, span: Math.max(b.hi - b.lo, 50e3) * 1.1 });
        }}
      >
        Band
      </button>
    </Turn>
  );
}

/** The pages of buttons, turned by a swipe; the dots say which this is. The page is kept. */
export function Pages({ names, children }: { names: string[]; children: ReactNode[] }) {
  const ref = useRef<HTMLDivElement>(null);
  const [page, setPage] = useState(() => P.get('padPage'));
  useEffect(() => {
    const el = ref.current;
    if (el) el.scrollLeft = page * el.clientWidth;
    // (once: from then on it's where it was swiped to)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const go = (i: number) => ref.current?.scrollTo({ left: i * ref.current.clientWidth, behavior: 'smooth' });
  return (
    <>
      <div
        className="pad-pages"
        ref={ref}
        onScroll={(e) => {
          const i = Pad.pageAt(e.currentTarget.scrollLeft, e.currentTarget.clientWidth);
          if (i === page) return;
          setPage(i);
          P.put('padPage', i as 0 | 1 | 2);
        }}
      >
        {children.map((c, i) => (
          <div key={names[i]} className="pad-page" role="group" aria-label={names[i]}>
            {c}
          </div>
        ))}
      </div>
      <div className="pad-dots">
        {names.map((n, i) => (
          <button key={n} type="button" className={i === page ? 'on' : ''} aria-label={`${n} buttons`} aria-pressed={i === page} onClick={() => go(i)}>
            {n}
          </button>
        ))}
      </div>
    </>
  );
}

/** Whether `id`'s barrel is out. */
export const useTurn = (): PadBarrel | null => usePad((s) => s.open);
