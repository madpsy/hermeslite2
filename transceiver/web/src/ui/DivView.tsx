// The Diversity panel, for the selected receiver: whatever the dock gives it (narrow in a side, wide floating or in a
// window of its own, the phone's whole screen), chosen by its own width. Narrow: the status, the two figures that say
// whether it works, the weight pad with its readout, Null/Peak/Reset and what's heard, the meters; the charts, the
// slice, the profile, the advanced settings and the log folded away. Wide: the pad with the phase chart beside the
// figures and meters, the controls in a column of their own, the charts across, the slice, the profile, the log.
//
// The pad: B's weight against A as a point (out: more of B, linear in dB from −60 at the centre to +40 at the edge;
// round: the phase), the disc shaded by what each weight would let through against A (the null a bright teal well,
// red louder than A), a ring where Null would put the point and a cross where Peak would, the null's last ten seconds
// as a fading trail. Dragging the point (or the arrow keys) sets a weight by hand. The server does all of it: this
// shows what it sends and sends what's set.

import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent as RKeyboardEvent, type PointerEvent as RPointerEvent, type ReactNode } from 'react';
import { useStore } from '../store';
import { GainControl } from './Gain';
import * as D from '../engine/diversity';
import * as H from '../engine/divhist';
import * as W from '../engine/divpair';
import * as V from '../engine/vfos';
import * as P from '../engine/prefs';
import { DivActionKind, DivAuto, DivRef, DivSource, type DiversityState, type ReceiverState } from '../wire/gen/control_pb';
import * as divctl from './divctl';
import { RxTuning } from './PopoutBar';
import { WiringDialog } from './DivWiring';
import { winOf } from './winof';

/** The colours' roles (style.css has them too, as --div-*): A, B, what's heard, the null, the peak, the weight. */
export const COL = { a: '#5aa8ff', b: '#ff9a3c', out: '#f0f0f0', null: '#40e0b8', peak: '#8ab8ff', w: '#ffc83c', ok: '#4cb860', warn: '#e8a317', ground: '#080a12', weak: '#7d868f', label: 'rgba(255,255,255,0.45)' };

/** The body's padding (8 px a side) and a card's border and padding (1 + 10 px a side): a card's contents are this
 * much narrower than the body inside its scrollbar. */
export const CARD_INSET = 2 * 8 + 2 * (1 + 10);

/** Under this width (px) the panel is narrow. */
const WIDE_PX = 720;

const fin = Number.isFinite;
const fmt = (v: number, dp = 1) => (fin(v) ? v.toFixed(dp) : '–');
const signed = (v: number, dp = 1) => (fin(v) ? `${v > 0 ? '+' : v < 0 ? '−' : '±'}${Math.abs(v).toFixed(dp)}` : '–');
const hhmmss = (ms: number) => new Date(ms).toISOString().slice(11, 19);

/** An element's width as it changes (its own window's ResizeObserver). */
function useWidth<T extends HTMLElement>(): [React.RefObject<T | null>, number] {
  const ref = useRef<T>(null);
  const [w, setW] = useState(0);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    setW(el.clientWidth);
    const RO = winOf(el).ResizeObserver;
    if (!RO) return;
    const ro = new RO(() => setW(el.clientWidth));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  return [ref, w];
}

/** A canvas w×h (CSS px) drawn by `draw` whenever `deps` change, sharp at its window's pixel ratio. */
function useCanvas(w: number, h: number, draw: (g: CanvasRenderingContext2D, w: number, h: number) => void, deps: unknown[]) {
  const ref = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const c = ref.current;
    if (!c || w <= 0 || h <= 0) return;
    const dpr = winOf(c).devicePixelRatio || 1;
    c.width = Math.round(w * dpr);
    c.height = Math.round(h * dpr);
    const g = c.getContext('2d');
    if (!g) return;
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    g.clearRect(0, 0, w, h);
    draw(g, w, h);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [w, h, ...deps]);
  return ref;
}

/** A segmented choice (the app's .seg), the arrow keys moving along it. */
function Seg<T extends number | string>({ label, value, options, onChange }: { label: string; value: T; options: [T, string, string?][]; onChange: (v: T) => void }) {
  const key = (e: RKeyboardEvent<HTMLElement>) => {
    const i = options.findIndex(([v]) => v === value);
    const step = e.key === 'ArrowRight' || e.key === 'ArrowDown' ? 1 : e.key === 'ArrowLeft' || e.key === 'ArrowUp' ? -1 : 0;
    if (!step) return;
    e.preventDefault();
    const k = (i + step + options.length) % options.length;
    onChange(options[k]![0]);
    (e.currentTarget.querySelectorAll('button')[k] as HTMLButtonElement | undefined)?.focus();
  };
  return (
    <span className="seg div-seg" role="radiogroup" aria-label={label} onKeyDown={key}>
      {options.map(([v, n, t]) => (
        <button key={String(v)} role="radio" aria-checked={v === value} tabIndex={v === value ? 0 : -1} className={v === value ? 'on' : ''} title={t} onClick={() => onChange(v)}>
          {n}
        </button>
      ))}
    </span>
  );
}

/** A labelled slider with a number box (sent as it moves, or when a typed number settles). */
function Dial({ label, value, min, max, step, unit, onChange, title, dp = 1 }: { label: string; value: number; min: number; max: number; step: number; unit: string; onChange: (v: number) => void; title?: string; dp?: number }) {
  const [text, setText] = useState<string | null>(null);
  const settle = () => {
    if (text === null) return;
    const v = Number(text);
    if (text.trim() !== '' && fin(v)) onChange(Math.min(max, Math.max(min, v)));
    setText(null);
  };
  return (
    <label className="txn div-dial" title={title}>
      <span className="st-l">{label}</span>
      <input type="range" min={min} max={max} step={step} value={fin(value) ? value : 0} onChange={(e) => onChange(Number(e.target.value))} aria-label={label} />
      <input
        className="numin div-num"
        aria-label={`${label}, ${unit}`}
        value={text ?? (fin(value) ? value.toFixed(dp) : '')}
        onChange={(e) => setText(e.target.value)}
        onBlur={settle}
        onKeyDown={(e) => {
          if (e.key === 'Enter') settle();
          if (e.key === 'Escape') setText(null);
        }}
      />
      <span className="st-l">{unit}</span>
    </label>
  );
}

/** A section that folds (narrow), or always open (wide). */
function Section({ id, title, wide, open, setOpen, children, className = '' }: { id: string; title: string; wide: boolean; open: string[]; setOpen: (v: string[]) => void; children: ReactNode; className?: string }) {
  if (wide)
    return (
      <section className={`div-card ${className}`} aria-label={title}>
        <h3>{title}</h3>
        {children}
      </section>
    );
  const on = open.includes(id);
  return (
    <section className={`div-card div-fold ${className}`} aria-label={title}>
      <h3>
        <button className="div-foldbtn" aria-expanded={on} onClick={() => setOpen(on ? open.filter((x) => x !== id) : [...open, id])}>
          <span aria-hidden>{on ? '▾' : '▸'}</span> {title}
        </button>
      </h3>
      {on && children}
    </section>
  );
}

/** The panel: for the selected receiver (one of the radio's own). */
export function DivView({ sheet = false }: { sheet?: boolean }) {
  const sel = useStore((s) => s.selectedRx);
  const r = useStore((s) => (s.selectedRx !== null ? s.receivers[s.selectedRx] : undefined));
  if (!r || sel === null) return <div className="divv divv-empty">Select a receiver: diversity is set for each.</div>;
  return <DivBody key={sel} r={r} sheet={sheet} />;
}

function DivBody({ r, sheet }: { r: ReceiverState; sheet: boolean }) {
  const rx = r.receiverId;
  const ids = useStore((s) => Object.keys(s.receivers).map(Number).join(','));
  const radios = useStore((s) => s.radios);
  const bound = useStore((s) => s.bound);
  const pairs = useStore((s) => s.divPairs);
  const full = useStore((s) => s.access) === 'full';
  const st0 = divctl.useDiv((s) => s.states[rx]);
  const wiringReq = divctl.useDiv((s) => s.wiring);
  const [open, setOpen0] = useState(() => P.get('divOpen'));
  const [rootRef, width] = useWidth<HTMLDivElement>();
  // (what a card's contents have: the body's width inside its scrollbar, less its padding and a card's border and
  // padding; the panel's own width, used before, left every chart 14 px too wide: a horizontal scrollbar at any width)
  const [bodyRef, bodyW] = useWidth<HTMLDivElement>();
  const inner = Math.max(0, (bodyW || width) - CARD_INSET);
  const setOpen = (v: string[]) => {
    setOpen0(v);
    P.put('divOpen', v);
  };
  const d = D.settingsOf(r.params?.diversity);
  const st = d.on ? st0 : undefined;
  const wide = width >= WIDE_PX;
  const L = V.letter(ids.split(',').map(Number), rx);
  // (the receiver's radio: the one held, or another HL2 it's on beside it)
  const own = r.radioRx?.radioId || bound;
  const a = radios.find((x) => x.radioId === own);
  const pair = W.pairOf(pairs, radios, own);
  const pb = radios.find((x) => x.radioId === (st?.partnerRadioId || pair?.partner));
  // (an RSPduo's tuner: the other tuner is B, on its one clock; nothing to pair or wire)
  const usb = D.usbPairable(r.usbRx?.key);
  const names = usb
    ? { a: r.usbRx?.label || 'This tuner', b: st?.partnerName || 'the RSPduo’s other tuner' }
    : { a: a?.name ?? 'This radio', b: st?.partnerName || pb?.name || '', wired: pair?.wiring };
  const lines = D.statusLines(st, d, names);
  const problems = lines.filter((l) => l.tone === 'bad');
  const rest = lines.filter((l) => l.tone !== 'bad');
  const set = (p: Partial<D.DivSettings>) => divctl.setDiv(rx, p);
  const ring = divctl.historyOf(rx);
  // (the wiring dialog asked for from here, in a window of its own: shown here; else the main page shows it)
  const inOwnWindow = !!rootRef.current && winOf(rootRef.current) !== window;
  const from = inOwnWindow ? 'view' : 'main';

  const header = (
    <div className="decbar divv-bar" role="group" aria-label={`Diversity on ${L}`}>
      <span className="popbar-id on" title={`Receiver ${L}`}>
        {L}
      </span>
      {wide && <RxTuning rx={rx} />}
      <button
        className={`btn ${d.on ? 'on' : ''}`}
        aria-pressed={d.on}
        title={d.on ? 'Turn diversity off (you hear this radio alone)' : 'Turn diversity on'}
        onClick={() => (d.on ? set({ on: false }) : divctl.turnOn(rx, from))}
      >
        Diversity {d.on ? 'on' : 'off'}
      </button>
      <span className="div-pairname" title={usb ? 'The RSPduo’s two tuners: A (this one) and B' : 'The two radios: A (this one) and B'}>
        A {names.a} · B {names.b || 'none paired'}
      </span>
      {usb ? (
        <span className="div-oneclock" title="Both tuners run from the RSPduo’s one clock, their samples numbered in one count: nothing to wire or pair">
          One RSPduo: one clock
        </span>
      ) : (
        <button className="btn" disabled={!full} title={full ? 'The second radio, and how the two share a clock' : 'Pairing radios needs a signed-in page (or this computer)'} onClick={() => divctl.openWiring(rx, from)}>
          Wiring…
        </button>
      )}
      {sheet && (
        <button className="btn dec-stop" onClick={() => divctl.closeSheet()}>
          Close
        </button>
      )}
    </div>
  );
  const status = (
    <>
      {problems.map((l, i) => (
        <div key={i} className="div-problem" role="alert">
          {l.text}
        </div>
      ))}
      <ul className="div-status" aria-label="Status" aria-live="polite">
        {rest.map((l, i) => (
          <li key={i} className={`div-line div-${l.tone || 'plain'}`}>
            {l.text}
            {l.detail && <span className="div-detail">{l.detail}</span>}
          </li>
        ))}
      </ul>
    </>
  );
  // (each radio's RF gain, here as well as in the bar: B, diversity's partner, has no receiver of its own to select.
  // A gain step on either is allowed for in the clock check and the weight; Manual on both keeps the null steadiest)
  const bId = st?.partnerRadioId || 0;
  const gains = d.on && bId ? (
    <div className="div-row div-gains" role="group" aria-label="Each radio's RF gain">
      <GainControl radioId={own ?? 0} label={`A ${names.a}`} />
      <GainControl radioId={bId} label={`B ${names.b || 'the second radio'}`} />
    </div>
  ) : null;
  const padSize = wide ? 300 : Math.max(160, Math.min(340, inner));
  const pad = (
    <div className="div-padcol">
      <WeightPad s={st} d={d} ring={ring} size={padSize} onSet={(m) => set({ auto: DivAuto.DIV_OFF, manual: true, hold: false, ...m })} />
      <PadReadout s={st} d={d} />
      {wide && <PhaseChart ring={ring} w={padSize} />}
    </div>
  );
  const listen = (
    <div className="div-row">
      <span className="st-l">Listen to</span>
      <Seg
        label="Listen to"
        value={d.source}
        options={[
          [DivSource.DIV_A, 'A', 'This radio only'],
          [DivSource.DIV_B, 'B', 'The second radio only (lined up with A)'],
          [DivSource.DIV_COMBINED, 'A + B', 'The two combined: Null and Peak set B’s gain and phase'],
          [DivSource.DIV_STEREO, 'A left · B right', 'Each radio in one ear: your brain does the diversity'],
          [DivSource.DIV_SELECT, 'Highest SNR', 'The better of A and B, switched as they fade (never flapping)'],
        ]}
        onChange={(v) => set({ source: v })}
      />
    </div>
  );
  const buttons = <Combining d={d} st={st} rx={rx} set={set} />;
  const select = d.source === DivSource.DIV_SELECT && <SelectBox d={d} st={st} set={set} />;
  const meters = <Meters s={st} d={d} wide={wide} />;
  const charts = (
    <>
      {!wide && <PhaseChart ring={ring} w={Math.max(160, inner)} />}
      <GainChart ring={ring} w={Math.max(200, inner)} combined={d.source === DivSource.DIV_COMBINED} />
      <LevelChart ring={ring} w={Math.max(200, inner)} />
    </>
  );
  const slice = <SliceSpectrum s={st} d={d} w={Math.max(200, inner)} pbLo={r.params?.lowHz ?? 0} pbHi={r.params?.highHz ?? 0} set={set} />;
  const profile = <Profile s={st} w={Math.max(200, inner)} />;
  const advanced = <Advanced d={d} st={st} ring={ring} r={r} set={set} />;
  const log = <DivLog rx={rx} />;
  const fold = { wide, open, setOpen };

  return (
    <div className={`divv ${wide ? 'divv-wide' : 'divv-narrow'} ${sheet ? 'div-in-sheet' : ''}`} ref={rootRef}>
      {header}
      <div className="divv-body" ref={bodyRef}>
        {status}
        {gains}
        {width > 0 &&
          (wide ? (
            <>
              <div className="divv-grid">
                {pad}
                <div className="divv-mid">
                  <Figures s={st} d={d} />
                  {buttons}
                  {meters}
                </div>
                <div className="divv-side">
                  {listen}
                  {select}
                  <section className="div-card" aria-label="Advanced">
                    <h3>Advanced</h3>
                    {advanced}
                  </section>
                </div>
              </div>
              <section className="div-card" aria-label="The last minute">
                {charts}
              </section>
              <Section id="slice" title="Slice" {...fold}>
                {slice}
              </Section>
              <Section id="profile" title="Across the passband" {...fold}>
                {profile}
              </Section>
              <Section id="log" title="Messages" {...fold}>
                {log}
              </Section>
            </>
          ) : (
            <>
              <Figures s={st} d={d} />
              {pad}
              {buttons}
              {listen}
              {select}
              {meters}
              <Section id="charts" title="The last minute" {...fold}>
                {charts}
              </Section>
              <Section id="slice" title="Slice" {...fold}>
                {slice}
              </Section>
              <Section id="profile" title="Across the passband" {...fold}>
                {profile}
              </Section>
              <Section id="advanced" title="Advanced" {...fold}>
                {advanced}
              </Section>
              <Section id="log" title="Messages" {...fold}>
                {log}
              </Section>
            </>
          ))}
      </div>
      {wiringReq && wiringReq.from === 'view' && inOwnWindow && <WiringDialog />}
    </div>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// Combining: Null, Peak, Reset; keep adjusting; B's gain and phase by hand

function Combining({ d, st, rx, set }: { d: D.DivSettings; st: DiversityState | undefined; rx: number; set: (p: Partial<D.DivSettings>) => void }) {
  // (the gain and phase shown: the weight in use, B against A; what's being set while it's moved)
  const [edit, setEdit] = useState<{ g: number; p: number; at: number } | null>(null);
  useEffect(() => {
    if (!edit) return;
    const t = setTimeout(() => setEdit(null), 800);
    return () => clearTimeout(t);
  }, [edit]);
  const inUse = D.polarOf(st?.weight);
  const shown = edit ? { gainDb: edit.g, phaseDeg: edit.p } : d.auto === DivAuto.DIV_OFF && d.manual ? { gainDb: d.manualGainDb, phaseDeg: d.manualPhaseDeg } : inUse ? D.swapFrame(inUse, d.reference) : { gainDb: d.manualGainDb, phaseDeg: d.manualPhaseDeg };
  const setW = (g: number, p: number) => {
    setEdit({ g, p, at: Date.now() });
    set({ auto: DivAuto.DIV_OFF, manual: true, hold: false, manualGainDb: Math.round(g * 10) / 10, manualPhaseDeg: D.wrapDeg(Math.round(p * 10) / 10) });
  };
  const idle = d.source !== DivSource.DIV_COMBINED;
  // (paused: the buttons say they wait, and a press now is said to be done when A + B starts)
  const [pressed, setPressed] = useState<string | null>(null);
  const waiting = !idle && D.waitingText(st, pressed);
  useEffect(() => {
    if (st?.combining) setPressed(null);
  }, [st?.combining]);
  const act = (what: string, a: DivActionKind) => {
    if (waiting) setPressed(what);
    divctl.act(rx, a);
  };
  return (
    <div className={`div-comb ${idle ? 'div-idle' : ''}`} title={idle ? 'Used while listening to A + B' : undefined}>
      <div className="div-row">
        <button className={`btn div-big-btn ${waiting ? 'div-waiting' : ''}`} title="Cancel what both antennas hear in the passband (a local noise, an interfering station): the gain and phase that leave the least there" onClick={() => act('Null', DivActionKind.DIV_NULL_NOW)}>
          Null
        </button>
        <button className={`btn div-big-btn ${waiting ? 'div-waiting' : ''}`} title="Add B in phase with A: the signal adds up, unrelated noise less (up to 3 dB better; more against fading)" onClick={() => act('Peak', DivActionKind.DIV_PEAK_NOW)}>
          Peak
        </button>
        <button className="btn" title="B at A’s level in the passband (as measured: two radios can differ in scale), phase 0°" onClick={() => act('Reset', DivActionKind.DIV_RESET)}>
          Reset
        </button>
        <span className="st-l">Keep adjusting</span>
        <Seg
          label="Keep adjusting"
          value={d.auto}
          options={[
            [DivAuto.DIV_OFF, 'off', 'The weight stays where it was set'],
            [DivAuto.DIV_NULL, 'null', 'Null again and again: follows a noise that changes, and retunes'],
            [DivAuto.DIV_PEAK, 'peak', 'Peak again and again: follows fading on the wanted signal'],
          ]}
          onChange={(v) => set(v === DivAuto.DIV_OFF ? { auto: v, manual: false } : { auto: v, manual: false })}
        />
        {d.hold && d.auto !== DivAuto.DIV_OFF && <span className="div-held">held</span>}
      </div>
      {waiting && (
        <p className="div-hint div-wait" role="status">
          {waiting}
        </p>
      )}
      <div className="div-row">
        <Dial label="B gain" value={shown.gainDb} min={-60} max={40} step={0.1} unit="dB" title="B against A: sets the weight by hand (Keep adjusting goes off)" onChange={(g) => setW(g, shown.phaseDeg)} />
        <Dial label="Phase" value={shown.phaseDeg} min={-180} max={180} step={0.5} unit="°" title="B against A: sets the weight by hand (Keep adjusting goes off)" onChange={(p) => setW(shown.gainDb, D.wrapDeg(p))} />
      </div>
      <p className="div-hint">Fine: type the numbers; or drag the point in the circle (out = more of B, round = phase).</p>
    </div>
  );
}

function SelectBox({ d, st, set }: { d: D.DivSettings; st: DiversityState | undefined; set: (p: Partial<D.DivSettings>) => void }) {
  return (
    <div className="div-select">
      <div className="div-heard" aria-live="polite">
        <span className={`div-bigl ${st && !st.selectedB ? 'on' : ''}`}>A</span>
        <span className={`div-bigl ${st?.selectedB ? 'on' : ''}`}>B</span>
        <span className="st-v dim">{st ? D.selectText(st) : 'Not running'}</span>
      </div>
      <Dial label="Margin" value={d.selectMarginDb} min={0.5} max={10} step={0.5} unit="dB" onChange={(v) => set({ selectMarginDb: v })} title="Switch only when the other's SNR leads by this much" />
      <Dial label="Hold" value={d.selectHoldS} min={0.1} max={5} step={0.1} unit="s" onChange={(v) => set({ selectHoldS: v })} title="...steadily for this long" />
      <Dial label="Dwell" value={d.selectDwellS} min={0} max={10} step={0.5} unit="s" onChange={(v) => set({ selectDwellS: v })} title="...and no sooner than this after the last switch (unless the one heard drops out)" />
    </div>
  );
}

function Advanced({ d, st, ring, r, set }: { d: D.DivSettings; st: DiversityState | undefined; ring: readonly H.Sample[]; r: ReceiverState; set: (p: Partial<D.DivSettings>) => void }) {
  const late = H.lateRecently(ring);
  const gaps = st ? Number(st.bGaps) : 0;
  return (
    <div className="div-adv">
      <label className="dec-check" title="Freeze the weight as it is (Keep adjusting resumes when this is off)">
        <input type="checkbox" checked={d.hold} onChange={(e) => set({ hold: e.target.checked })} />
        hold the weight
      </label>
      <div className="div-row">
        <span className="st-l">Reference</span>
        <Seg
          label="Reference"
          value={d.reference}
          options={[
            [DivRef.A, 'A', 'A is heard while not combining, and kept by Null'],
            [DivRef.B, 'B', 'B is heard while not combining, and kept by Null'],
          ]}
          onChange={(v) => set({ reference: v })}
        />
      </div>
      <Dial label="Averaging" value={d.averagingS} min={0.1} max={2} step={0.1} unit="s" onChange={(v) => set({ averagingS: v })} title="What Null, Peak and the meters average over: how fast they follow" />
      <div className="div-row">
        <span className="st-l">Works over</span>
        <Seg
          label="Works over"
          value={d.targetOn ? 'target' : 'passband'}
          options={[
            ['passband', 'the passband', 'Null and Peak work over the receiver’s passband'],
            ['target', 'a band of its own', 'Null and Peak work over a band you set (drag across the slice)'],
          ]}
          onChange={(v) => {
            if (v === 'passband') return set({ targetOn: false });
            const has = d.targetHighHz - d.targetLowHz >= D.TARGET_MIN_HZ;
            set({ targetOn: true, ...(has ? {} : { targetLowHz: r.params?.lowHz ?? 0, targetHighHz: r.params?.highHz ?? 0 }) });
          }}
        />
      </div>
      {d.targetOn && (
        <div className="div-row">
          <Dial label="From" value={d.targetLowHz} min={-24000} max={24000} step={10} unit="Hz" dp={0} onChange={(v) => set({ targetLowHz: Math.min(Math.round(v), d.targetHighHz - D.TARGET_MIN_HZ) })} />
          <Dial label="To" value={d.targetHighHz} min={-24000} max={24000} step={10} unit="Hz" dp={0} onChange={(v) => set({ targetHighHz: Math.max(Math.round(v), d.targetLowHz + D.TARGET_MIN_HZ) })} />
        </div>
      )}
      {st && (
        <p className="div-hint" title="The server measures the delay between A and B and corrects only a steady shift. A scatter of a microsecond or two is normal when the antennas or front ends differ: within a passband the per-bin weights take it up.">
          alignment: {st.align === 2 ? `lined up; residual ${fmt(st.residualUs, 2)} µs, scatter ±${fmt(st.sdUs, 2)} µs` : 'lining up…'}
        </p>
      )}
      {late > 0 && <p className="div-hint warn-text">B late: {late} blocks played as A alone in the last 10 s</p>}
      {gaps > 0 && <p className="div-hint">B’s gaps since it started: {gaps}</p>}
    </div>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// The pad

const PAD_N = 160;

function WeightPad({ s, d, ring, size, onSet }: { s: DiversityState | undefined; d: D.DivSettings; ring: readonly H.Sample[]; size: number; onSet: (m: { manualGainDb: number; manualPhaseDeg: number }) => void }) {
  const [drag, setDrag] = useState<D.Polar | null>(null);
  const last = useRef(0);
  const pd = D.padOf(s);
  const shading = useMemo(() => (pd ? D.shade(pd, PAD_N) : null), [pd?.aa, pd?.bb, pd?.abRe, pd?.abIm]); // eslint-disable-line react-hooks/exhaustive-deps
  const manual = d.auto === DivAuto.DIV_OFF && d.manual ? D.swapFrame({ gainDb: d.manualGainDb, phaseDeg: d.manualPhaseDeg }, d.reference) : null;
  const weight = drag ?? manual ?? D.polarOf(s?.weight);
  const nul = D.polarOf(s?.nullPoint);
  const peak = D.polarOf(s?.peakPoint);
  const tr = H.trail(ring);
  const ref = d.reference === DivRef.B ? 'B' : 'A';
  const nonRef = ref === 'A' ? 'B' : 'A';
  const c = size / 2;
  const rmax = size / 2 - 6;
  const canvas = useCanvas(
    size,
    size,
    (g) => {
      const xy = (p: D.Polar) => {
        const u = D.plotXY(p);
        return [c + u.x * rmax, c + u.y * rmax] as const;
      };
      if (shading) {
        const off = g.canvas.ownerDocument.createElement('canvas');
        off.width = PAD_N;
        off.height = PAD_N;
        off.getContext('2d')?.putImageData(new ImageData(shading, PAD_N, PAD_N), 0, 0);
        g.save();
        g.beginPath();
        g.arc(c, c, rmax, 0, Math.PI * 2);
        g.clip();
        g.imageSmoothingEnabled = true;
        g.drawImage(off, c - rmax, c - rmax, rmax * 2, rmax * 2);
        g.restore();
      } else {
        g.fillStyle = COL.ground;
        g.beginPath();
        g.arc(c, c, rmax, 0, Math.PI * 2);
        g.fill();
      }
      const ring_ = (db: number, col: string) => {
        g.strokeStyle = col;
        g.lineWidth = 1;
        g.beginPath();
        g.arc(c, c, D.radiusOf(db) * rmax, 0, Math.PI * 2);
        g.stroke();
      };
      ring_(40, COL.weak);
      ring_(0, 'rgba(255,255,255,0.24)');
      ring_(-20, 'rgba(255,255,255,0.1)');
      g.strokeStyle = 'rgba(255,255,255,0.1)';
      g.beginPath();
      g.moveTo(c - rmax, c);
      g.lineTo(c + rmax, c);
      g.moveTo(c, c - rmax);
      g.lineTo(c, c + rmax);
      g.stroke();
      // (text and marks over the shading: each with a dark outline, readable over the bright well as over the dark)
      g.font = '600 11px "IBM Plex Sans", sans-serif';
      g.lineJoin = 'round';
      const label = (t: string, x: number, y: number, col: string) => {
        g.strokeStyle = 'rgba(0,0,0,0.8)';
        g.lineWidth = 3;
        g.strokeText(t, x, y);
        g.fillStyle = col;
        g.fillText(t, x, y);
      };
      const halo = (path: () => void, col: string, width: number) => {
        g.strokeStyle = 'rgba(0,0,0,0.75)';
        g.lineWidth = width + 2.5;
        g.beginPath();
        path();
        g.stroke();
        g.strokeStyle = col;
        g.lineWidth = width;
        g.beginPath();
        path();
        g.stroke();
      };
      const axis = 'rgba(255,255,255,0.88)';
      const r0 = D.radiusOf(0) * rmax;
      g.textBaseline = 'bottom';
      g.textAlign = 'left';
      label('0 dB', c + r0 * 0.7071 + 2, c - r0 * 0.7071 - 1, axis);
      g.textAlign = 'right';
      label('0°', c + rmax - 3, c - 2, axis);
      g.textAlign = 'left';
      label('180°', c - rmax + 3, c - 2, axis);
      g.textBaseline = 'top';
      label('90°', c + 3, c - rmax + 3, axis);
      g.textBaseline = 'bottom';
      label('−90°', c + 3, c + rmax - 3, axis);
      // the null's last ten seconds, fading
      for (let i = 1; i < tr.length; i++) {
        const [x0, y0] = xy(tr[i - 1]!.p);
        const [x1, y1] = xy(tr[i]!.p);
        g.strokeStyle = COL.null;
        g.globalAlpha = tr[i]!.alpha;
        g.lineWidth = 1.6;
        g.beginPath();
        g.moveTo(x0, y0);
        g.lineTo(x1, y1);
        g.stroke();
      }
      g.globalAlpha = 1;
      if (peak) {
        const [x, y] = xy(peak);
        halo(
          () => {
            g.moveTo(x - 5, y);
            g.lineTo(x + 5, y);
            g.moveTo(x, y - 5);
            g.lineTo(x, y + 5);
          },
          COL.peak,
          1.8,
        );
        g.textBaseline = 'bottom';
        label('peak', x + 6, y - 5, COL.peak);
      }
      if (nul) {
        const [x, y] = xy(nul);
        halo(() => g.arc(x, y, 6.5, 0, Math.PI * 2), COL.null, 1.8);
        g.textBaseline = 'top';
        label('null', x + 8, y + 6, COL.null);
      }
      if (weight) {
        const [x, y] = xy(weight);
        g.strokeStyle = COL.w;
        g.lineWidth = 1.5;
        g.beginPath();
        g.moveTo(c, c);
        g.lineTo(x, y);
        g.stroke();
        g.fillStyle = drag ? '#ffffff' : COL.w;
        g.beginPath();
        g.arc(x, y, 4.5, 0, Math.PI * 2);
        g.fill();
        g.strokeStyle = 'rgba(0,0,0,0.63)';
        g.lineWidth = 1;
        g.stroke();
      }
    },
    [shading, weight?.gainDb, weight?.phaseDeg, nul?.gainDb, nul?.phaseDeg, peak?.gainDb, peak?.phaseDeg, ring.length ? ring.at(-1)!.t : 0, !!drag],
  );
  const at = (e: RPointerEvent<HTMLCanvasElement>): D.Polar => {
    const b = e.currentTarget.getBoundingClientRect();
    return D.plotPolar((e.clientX - b.left - c) / rmax, (e.clientY - b.top - c) / rmax);
  };
  const send = (p: D.Polar, force: boolean) => {
    const now = performance.now();
    if (!force && now - last.current < 80) return;
    last.current = now;
    const u = D.plotXY(p);
    onSet(D.dragToManual(u.x, u.y, d.reference));
  };
  const text = weight ? `${nonRef} against ${ref}: ${signed(weight.gainDb)} dB, ${Math.round(weight.phaseDeg)}°` : 'No weight yet';
  return (
    <canvas
      ref={canvas}
      className="div-pad"
      style={{ width: size, height: size }}
      tabIndex={0}
      role="slider"
      aria-roledescription="weight pad"
      aria-label={`${nonRef}'s gain and phase against ${ref}: drag the point, or use the arrow keys (up and down the gain, left and right the phase; Shift for bigger steps). Setting it turns Keep adjusting off`}
      aria-valuetext={text}
      aria-valuenow={weight && fin(weight.gainDb) ? Math.round(weight.gainDb * 10) / 10 : 0}
      aria-valuemin={-60}
      aria-valuemax={40}
      title={
        'B’s gain and phase: drag the point. Centre −60 dB; the marked ring 0 dB; the faint one −20 dB; the edge +40 dB.\n\n' +
        'The shading is the passband now: what each setting would let through against A. The bright well is the null (the brighter, the deeper); red is louder than A. ' +
        'The ring is where Null would put the point, the cross where Peak would; the ring’s trail is its last ten seconds (still on a local noise, wandering with a fading signal).\n\n' +
        'Null and Peak shape the weight across the passband, so they reach deeper than any one point here.'
      }
      onPointerDown={(e) => {
        e.currentTarget.setPointerCapture(e.pointerId);
        const p = at(e);
        setDrag(p);
        send(p, true);
      }}
      onPointerMove={(e) => {
        if (!drag) return;
        const p = at(e);
        setDrag(p);
        send(p, false);
      }}
      onPointerUp={(e) => {
        if (!drag) return;
        send(at(e), true);
        setDrag(null);
      }}
      onPointerCancel={() => setDrag(null)}
      onKeyDown={(e) => {
        const n = D.nudge(weight && fin(weight.gainDb) ? weight : { gainDb: 0, phaseDeg: 0 }, e.key, e.shiftKey);
        if (!n) return;
        e.preventDefault();
        const u = D.plotXY(n);
        onSet(D.dragToManual(u.x, u.y, d.reference));
      }}
    />
  );
}

/** Under the pad: how far the point is from the null, and how deep one weight could go. */
function PadReadout({ s, d }: { s: DiversityState | undefined; d: D.DivSettings }) {
  const pd = D.padOf(s);
  const nul = D.polarOf(s?.nullPoint);
  const w = D.polarOf(s?.weight);
  const ref = d.reference === DivRef.B ? 'B' : 'A';
  if (!pd || !nul || !w)
    return (
      <div className="div-readout">
        <span className="dim">to the null – </span>
        <span className="dim">here – · well –</span>
        {s?.stale && <span className="div-stale">set before a retune: Null or Peak again</span>}
      </div>
    );
  const t = D.toNull(nul, w);
  const here = D.againstA(pd, D.toCx(w));
  return (
    <div className="div-readout">
      <span className="div-tonull" title="How far B’s gain and phase are from where the passband’s null is now">
        to the null {signed(t.gainDb)} dB {signed(t.phaseDeg, 0)}°
      </span>
      <span className="dim" title={`What one weight gives against ${ref} in the passband: at the point as set, and at the bottom of the well (as deep as A and B are alike). Null's own per-frequency weights go deeper: see "level: out vs A".`}>
        here {signed(here)} · well {signed(D.wellDb(pd))} dB
      </span>
      {s?.stale && <span className="div-stale">set before a retune: Null or Peak again</span>}
    </div>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// The figures and the meters

function Figures({ s, d }: { s: DiversityState | undefined; d: D.DivSettings }) {
  if (d.source !== DivSource.DIV_COMBINED) return <p className="div-hint div-figs">Listening to one receiver at a time: A + B to combine.</p>;
  if (!s) return <p className="div-hint div-figs">The figures show while diversity runs.</p>;
  const g = H.snrGain(s, d.auto);
  const l = H.levelVsA(s);
  return (
    <div className="div-figs">
      <div className="div-fig" title="Peak’s job: what you hear cleaner than either radio alone. Up to +3 dB when the two hear the same signal with different noise; more while one of them fades; about 0 when they hear the same noise too (one antenna, or a noise both share).">
        <span className={`div-figv ${g.tone}`}>{fin(g.db) ? `${signed(g.db)} dB` : 'measuring…'}</span>
        <span className="div-figl">SNR: out vs the better of A and B</span>
      </div>
      <div className="div-fig" title="Null’s job: what you hear far below A (−20 dB is a strong null). With Peak the level goes up (up to +6 dB), which says only that A and B added in phase: the SNR figure says whether it’s cleaner.">
        <span className={`div-figv ${l.tone}`}>{fin(l.db) ? `${signed(l.db)} dB` : '–'}</span>
        <span className="div-figl">level: out vs A</span>
      </div>
      <span className="div-snrline">
        SNR A {fmt(s.snrADb)} · B {fmt(s.snrBDb)} · out {fmt(s.snrOutDb)} dB
      </span>
    </div>
  );
}

function Meters({ s, d, wide }: { s: DiversityState | undefined; d: D.DivSettings; wide: boolean }) {
  if (!s) return <p className="div-hint">In the passband: shown while diversity runs.</p>;
  const sc = H.barScale([s.levelADbm, s.levelBDbm, s.levelOutDbm]);
  const coh = fin(s.coherence) ? Math.min(1, Math.max(0, s.coherence)) : NaN;
  const out = d.source === DivSource.DIV_COMBINED ? 'out' : 'heard';
  return (
    <div className={`div-meters ${wide ? 'wide' : ''}`}>
      <span className="st-l">In the passband</span>
      {(
        [
          ['A', s.levelADbm, 'a'],
          ['B', s.levelBDbm, 'b'],
          [out, s.levelOutDbm, 'out'],
        ] as const
      ).map(([n, v, k]) => (
        <div key={k} className={`div-mrow div-m-${k}`}>
          <span className="div-mname">{n}</span>
          <span className="div-mbar" role="meter" aria-label={`${n} level`} aria-valuemin={sc.lo} aria-valuemax={sc.hi} aria-valuenow={fin(v) ? v : sc.lo}>
            <i style={{ width: `${H.barFill(v, sc) * 100}%` }} />
          </span>
          <span className="div-mval">{fmt(v)} dBm</span>
        </div>
      ))}
      <span className="div-hint">
        bars: {sc.lo} to {sc.hi} dBm
      </span>
      <div
        className="div-mrow div-alike"
        title={`How much of the passband is the same signal at both radios (coherence). A null can only remove what is alike: 90 % allows about 10 dB, 99 % 20 dB, 99.9 % 30 dB${fin(coh) ? ` (now about ${Math.round(-H.nullFromCoherence(coh))} dB)` : ''}.`}
      >
        <span className="div-mname">alike</span>
        <span className={`div-mbar ${fin(coh) ? H.alikeTone(coh) : ''}`} role="meter" aria-label="How alike A and B are" aria-valuemin={0} aria-valuemax={100} aria-valuenow={fin(coh) ? coh * 100 : 0}>
          <i style={{ width: `${fin(coh) ? coh * 100 : 0}%` }} />
        </span>
        <span className="div-mval">{fin(coh) ? `${(coh * 100).toFixed(1)} %` : '–'}</span>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------------------------------------------
// The last minute

function chartGround(g: CanvasRenderingContext2D, w: number, h: number) {
  g.fillStyle = COL.ground;
  g.beginPath();
  g.roundRect(0, 0, w, h, 3);
  g.fill();
  g.font = '9.5px "IBM Plex Sans", sans-serif';
}

function PhaseChart({ ring, w }: { ring: readonly H.Sample[]; w: number }) {
  const h = 78;
  const end = ring.at(-1)?.t ?? 0;
  const ref = useCanvas(
    w,
    h,
    (g) => {
      chartGround(g, w, h);
      const y = (deg: number) => h / 2 - (deg / 180) * (h / 2 - 3);
      for (const [deg, name] of [
        [90, '90°'],
        [0, '0°'],
        [-90, '−90°'],
      ] as const) {
        g.strokeStyle = `rgba(255,255,255,${deg === 0 ? 0.12 : 0.06})`;
        g.beginPath();
        g.moveTo(0, y(deg));
        g.lineTo(w, y(deg));
        g.stroke();
        g.fillStyle = COL.weak;
        g.textAlign = 'left';
        g.textBaseline = 'bottom';
        g.fillText(name, 3, y(deg) - 1);
      }
      g.textAlign = 'right';
      g.textBaseline = 'top';
      g.fillText('phase · last minute', w - 3, 2);
      if (!ring.length) return;
      const ps = H.phaseSeries(ring);
      g.fillStyle = COL.null;
      for (const [t, deg, a] of ps.dots) {
        g.globalAlpha = a;
        g.beginPath();
        g.arc(H.timeX(t, end, w), y(deg), 1.3, 0, Math.PI * 2);
        g.fill();
      }
      g.globalAlpha = 1;
      g.strokeStyle = COL.w;
      g.lineWidth = 1.4;
      for (const run of ps.runs) {
        g.beginPath();
        run.forEach(([t, deg], i) => (i ? g.lineTo(H.timeX(t, end, w), y(deg)) : g.moveTo(H.timeX(t, end, w), y(deg))));
        g.stroke();
      }
    },
    [end, ring.length],
  );
  return (
    <canvas
      ref={ref}
      className="div-chart"
      style={{ width: w, height: h }}
      role="img"
      aria-label="B's phase over the last minute: where the null is, and the phase in use"
      title={"B’s phase over the last minute. Dots: where the passband’s null is (the brighter, the deeper it could be). Line: the phase in use.\n\nA local noise holds one phase. A station by skywave wanders, and turns right round as it fades: that is why Keep adjusting is needed for it."}
    />
  );
}

function GainChart({ ring, w, combined }: { ring: readonly H.Sample[]; w: number; combined: boolean }) {
  const h = 70;
  const end = ring.at(-1)?.t ?? 0;
  const ref = useCanvas(
    w,
    h,
    (g) => {
      chartGround(g, w, h);
      const s = H.gainSeries(ring);
      if (s.length < 2) {
        g.fillStyle = COL.weak;
        g.textAlign = 'center';
        g.textBaseline = 'middle';
        g.fillText('SNR gain: measuring…', w / 2, h / 2);
        return;
      }
      const hv = H.gainHalves(s.map(([, v]) => v));
      const mid = h / 2;
      const yy = (v: number) => mid - H.gainY(v, hv) * (h / 2);
      for (let i = 1; i < s.length; i++) {
        const [t1, v1] = s[i - 1]!;
        const [t2, v2] = s[i]!;
        g.fillStyle = (v1 + v2) / 2 >= 0 ? 'rgba(80,200,110,0.28)' : 'rgba(230,160,50,0.28)';
        g.beginPath();
        g.moveTo(H.timeX(t1, end, w), mid);
        g.lineTo(H.timeX(t1, end, w), yy(v1));
        g.lineTo(H.timeX(t2, end, w), yy(v2));
        g.lineTo(H.timeX(t2, end, w), mid);
        g.fill();
      }
      g.strokeStyle = 'rgba(255,255,255,0.32)';
      g.lineWidth = 1;
      g.beginPath();
      g.moveTo(0, mid);
      g.lineTo(w, mid);
      g.stroke();
      g.strokeStyle = COL.out;
      g.lineWidth = 1.6;
      g.beginPath();
      s.forEach(([t, v], i) => (i ? g.lineTo(H.timeX(t, end, w), yy(v)) : g.moveTo(H.timeX(t, end, w), yy(v))));
      g.stroke();
      g.fillStyle = COL.weak;
      g.textAlign = 'left';
      g.textBaseline = 'bottom';
      g.fillText('0 = the better of A, B', 3, mid - 1);
      g.textBaseline = 'top';
      g.fillText('SNR: out vs the better of A and B', 3, 2);
      g.textAlign = 'right';
      g.fillText(`+${hv.hi} dB`, w - 4, 2);
      g.textBaseline = 'bottom';
      g.fillText(`${hv.lo} dB`, w - 4, h - 2);
    },
    [end, ring.length],
  );
  if (!combined) return null;
  return (
    <canvas
      ref={ref}
      className="div-chart"
      style={{ width: w, height: h }}
      role="img"
      aria-label="The SNR gain over the last minute"
      title="Above the line (green): what you hear is cleaner than either radio alone; Peak should keep it there, most of all while one of them fades. Below (amber): worse than the better one alone. The halves have scales of their own (the figures at the right)."
    />
  );
}

function LevelChart({ ring, w }: { ring: readonly H.Sample[]; w: number }) {
  const h = 96;
  const end = ring.at(-1)?.t ?? 0;
  const ref = useCanvas(
    w,
    h,
    (g) => {
      chartGround(g, w, h);
      const sc = H.levelScale(ring);
      if (!sc) {
        g.fillStyle = COL.weak;
        g.textAlign = 'center';
        g.textBaseline = 'middle';
        g.fillText('levels over the last minute: waiting for both radios', w / 2, h / 2);
        return;
      }
      const y = (v: number) => h - Math.min(1, Math.max(0, (v - sc.lo) / (sc.hi - sc.lo))) * h;
      g.textAlign = 'left';
      g.textBaseline = 'bottom';
      for (let db = sc.hi - 10; db > sc.lo; db -= 10) {
        g.strokeStyle = 'rgba(255,255,255,0.07)';
        g.beginPath();
        g.moveTo(0, y(db));
        g.lineTo(w, y(db));
        g.stroke();
        g.fillStyle = COL.weak;
        g.fillText(String(db), 3, y(db) - 1);
      }
      for (const [k, col, lw] of [
        ['a', COL.a, 1.2],
        ['b', COL.b, 1.2],
        ['out', COL.out, 1.8],
      ] as const) {
        g.strokeStyle = col;
        g.lineWidth = lw;
        g.beginPath();
        let first = true;
        for (const s of ring) {
          const v = s[k];
          if (!fin(v)) {
            first = true;
            continue;
          }
          if (first) g.moveTo(H.timeX(s.t, end, w), y(v));
          else g.lineTo(H.timeX(s.t, end, w), y(v));
          first = false;
        }
        g.stroke();
      }
      g.textAlign = 'right';
      g.textBaseline = 'top';
      g.fillStyle = COL.a;
      g.fillText('A', w - 4, 2);
      g.fillStyle = COL.b;
      g.fillText('B', w - 16, 2);
      g.fillStyle = COL.out;
      g.fillText('out', w - 28, 2);
      g.fillStyle = COL.weak;
      g.textBaseline = 'bottom';
      g.fillText('now', w - 3, h - 2);
      g.textAlign = 'left';
      g.fillText('−60 s', 3, h - 2);
    },
    [end, ring.length],
  );
  return (
    <canvas
      ref={ref}
      className="div-chart"
      style={{ width: w, height: h }}
      role="img"
      aria-label="A, B and out levels over the last minute"
      title="The passband’s levels over the last minute (dBm): A (blue), B (orange) and what you hear (white). With Peak on a fading station, the white line should ride above the other two, without their dips."
    />
  );
}

// ---------------------------------------------------------------------------------------------------------------
// The slice and the profile

function SliceSpectrum({ s, d, w, pbLo, pbHi, set }: { s: DiversityState | undefined; d: D.DivSettings; w: number; pbLo: number; pbHi: number; set: (p: Partial<D.DivSettings>) => void }) {
  const h = 150;
  const [wideView, setWideView] = useState(() => P.get('divSliceWide'));
  const [sel, setSel] = useState<[number, number] | null>(null);
  const slice = D.sliceOf(s);
  const plo = Math.min(pbLo, pbHi);
  const phi = Math.max(pbLo, pbHi);
  const span0 = slice ? [slice.lo, slice.hi] : [-24000, 24000];
  const margin = Math.max(1000, (phi - plo) * 1.5);
  const lo = wideView ? span0[0]! : Math.max(span0[0]!, plo - margin);
  const hi = wideView ? span0[1]! : Math.min(span0[1]!, phi + margin);
  const tLo = s && s.targetHighHz > s.targetLowHz ? s.targetLowHz : d.targetOn ? d.targetLowHz : null;
  const tHi = s && s.targetHighHz > s.targetLowHz ? s.targetHighHz : d.targetOn ? d.targetHighHz : null;
  const ref = useCanvas(
    w,
    h,
    (g) => {
      chartGround(g, w, h);
      const bot = h - 14;
      const x = (hz: number) => D.hzToX(hz, w, lo, hi);
      let mn = Infinity;
      let mx = -Infinity;
      if (slice)
        for (const v of [slice.a, slice.b, slice.out])
          for (let i = 0; i < v.length; i++) {
            const f = D.binHz(i, v.length, slice.lo, slice.hi);
            if (f >= lo && f <= hi) {
              mn = Math.min(mn, v[i]!);
              mx = Math.max(mx, v[i]!);
            }
          }
      const top = fin(mx) ? Math.ceil(mx / 10) * 10 : -40;
      const bottom = fin(mn) ? Math.min(Math.floor(mn / 10) * 10, top - 40) : -140;
      const y = (db: number) => 4 + ((top - db) / (top - bottom)) * (bot - 4);
      g.fillStyle = 'rgba(255,255,255,0.07)';
      g.fillRect(x(plo), 4, Math.max(1, x(phi) - x(plo)), bot - 4);
      if (tLo !== null && tHi !== null) {
        g.fillStyle = 'rgba(64,224,184,0.13)';
        g.fillRect(x(tLo), 4, Math.max(1, x(tHi) - x(tLo)), bot - 4);
        g.strokeStyle = COL.null;
        g.setLineDash([4, 3]);
        g.strokeRect(x(tLo) + 0.5, 4.5, Math.max(1, x(tHi) - x(tLo)) - 1, bot - 5);
        g.setLineDash([]);
      }
      g.textAlign = 'left';
      g.textBaseline = 'bottom';
      for (let i = 0; i <= 4; i++) {
        const db = top - ((top - bottom) * i) / 4;
        g.strokeStyle = 'rgba(255,255,255,0.06)';
        g.beginPath();
        g.moveTo(0, y(db));
        g.lineTo(w, y(db));
        g.stroke();
        g.fillStyle = COL.weak;
        g.fillText(`${db.toFixed(0)} dB`, 3, y(db) - 1);
      }
      if (slice)
        for (const [k, col, lw] of [
          ['a', COL.a, 1],
          ['b', COL.b, 1],
          ['out', COL.out, 1.5],
        ] as const) {
          const v = slice[k];
          g.strokeStyle = col;
          g.lineWidth = lw;
          g.globalAlpha = k === 'out' ? 1 : 0.85;
          g.beginPath();
          let first = true;
          for (let i = 0; i < v.length; i++) {
            const f = D.binHz(i, v.length, slice.lo, slice.hi);
            if (f < lo || f > hi) continue;
            if (first) g.moveTo(x(f), y(v[i]!));
            else g.lineTo(x(f), y(v[i]!));
            first = false;
          }
          g.stroke();
          g.globalAlpha = 1;
        }
      if (sel && Math.abs(sel[1] - sel[0]) > 1) {
        g.fillStyle = 'rgba(92,200,224,0.2)';
        g.fillRect(Math.min(...sel), 4, Math.abs(sel[1] - sel[0]), bot - 4);
      }
      const step = [50, 100, 200, 250, 500, 1000, 2000, 2500, 5000, 10000, 20000].find((st) => (hi - lo) / st <= Math.max(3, w / 80)) ?? 20000;
      g.fillStyle = COL.weak;
      g.textAlign = 'center';
      g.textBaseline = 'bottom';
      for (let f = Math.ceil(lo / step) * step; f <= hi; f += step) g.fillText(f === 0 ? '0' : `${f > 0 ? '+' : '−'}${Math.abs(f) >= 1000 ? `${Math.abs(f) / 1000}k` : Math.abs(f)}`, x(f), h - 2);
      if (!slice) {
        g.textBaseline = 'middle';
        g.fillText(s ? 'No spectrum from the server yet' : 'Shown while diversity runs', w / 2, h / 2);
      }
    },
    [s, lo, hi, tLo, tHi, sel?.[0], sel?.[1], plo, phi],
  );
  const px = (e: RPointerEvent<HTMLCanvasElement>) => e.clientX - e.currentTarget.getBoundingClientRect().left;
  return (
    <div className="div-slice">
      <div className="div-row">
        <span className="div-key a">A</span>
        <span className="div-key b">B</span>
        <span className="div-key out">out</span>
        <span className="div-key pb">passband</span>
        <span className="div-key tg">Null and Peak work over</span>
        <span className="grow" />
        <button
          className={`btn ${wideView ? 'on' : ''}`}
          aria-pressed={wideView}
          title="The whole slice, or the passband and a little either side"
          onClick={() => {
            setWideView(!wideView);
            P.put('divSliceWide', !wideView);
          }}
        >
          Whole slice
        </button>
        {d.targetOn && (
          <button className="btn" title="Null and Peak work over the passband again" onClick={() => set({ targetOn: false })}>
            Use the passband
          </button>
        )}
      </div>
      <canvas
        ref={ref}
        className="div-chart div-slicec"
        style={{ width: w, height: h }}
        role="img"
        aria-label="The slice's spectrum: A, B and what's heard. Drag across it to set the band Null and Peak work over (Advanced has the same in numbers)"
        onPointerDown={(e) => {
          e.currentTarget.setPointerCapture(e.pointerId);
          const v = px(e);
          setSel([v, v]);
        }}
        onPointerMove={(e) => sel && setSel([sel[0], px(e)])}
        onPointerUp={(e) => {
          if (!sel) return;
          const t = D.dragTarget(sel[0], px(e), w, lo, hi);
          setSel(null);
          if (t) set({ targetOn: true, ...t });
        }}
        onPointerCancel={() => setSel(null)}
      />
      <p className="div-hint">Drag across it to set the band Null and Peak work over (an interferer, or the signal you want); Hz from the receiver’s frequency.</p>
    </div>
  );
}

function Profile({ s, w }: { s: DiversityState | undefined; w: number }) {
  const h = 110;
  const ref = useCanvas(
    w,
    h,
    (g) => {
      chartGround(g, w, h);
      const hz = s?.profileHz ?? [];
      const db = s?.profileDb ?? [];
      const coh = s?.profileCoh ?? [];
      const n = Math.min(hz.length, Math.max(db.length, coh.length));
      if (!s || n < 2) {
        g.fillStyle = COL.weak;
        g.textAlign = 'center';
        g.textBaseline = 'middle';
        g.fillText(s ? 'No profile from the server yet' : 'Shown while diversity runs', w / 2, h / 2);
        return;
      }
      const lo = hz[0]!;
      const hi = hz[n - 1]!;
      let m = 6;
      for (let i = 0; i < Math.min(n, db.length); i++) if (fin(db[i]!)) m = Math.max(m, Math.abs(db[i]!));
      m = Math.ceil(m / 3) * 3;
      const x = (f: number) => (hi > lo ? 30 + ((f - lo) / (hi - lo)) * (w - 40) : 30);
      const yd = (v: number) => 8 + ((m - v) / (2 * m)) * (h - 26);
      const yc = (v: number) => 8 + (1 - Math.min(1, Math.max(0, v))) * (h - 26);
      if (coh.length >= n) {
        g.fillStyle = 'rgba(255,154,60,0.18)';
        g.beginPath();
        g.moveTo(x(lo), yc(0));
        for (let i = 0; i < n; i++) g.lineTo(x(hz[i]!), yc(coh[i]!));
        g.lineTo(x(hi), yc(0));
        g.fill();
      }
      g.strokeStyle = 'rgba(255,255,255,0.3)';
      g.setLineDash([2, 3]);
      g.beginPath();
      g.moveTo(30, yd(0));
      g.lineTo(w - 10, yd(0));
      g.stroke();
      g.setLineDash([]);
      g.strokeStyle = COL.out;
      g.lineWidth = 1.5;
      g.beginPath();
      for (let i = 0; i < Math.min(n, db.length); i++) (i ? g.lineTo : g.moveTo).call(g, x(hz[i]!), yd(db[i]!));
      g.stroke();
      g.fillStyle = COL.weak;
      g.textAlign = 'left';
      g.textBaseline = 'middle';
      g.fillText(`+${m}`, 2, yd(m));
      g.fillText(`−${m}`, 2, yd(-m));
      g.fillText('0', 2, yd(0));
      g.textBaseline = 'bottom';
      g.fillText(`${Math.round(lo)} Hz`, x(lo), h - 2);
      g.textAlign = 'right';
      g.fillText(`${Math.round(hi)} Hz`, x(hi), h - 2);
      g.textBaseline = 'top';
      g.fillText('out against A (line, dB) · alike (shaded, 0 to 1)', w - 4, 2);
    },
    [s],
  );
  return <canvas ref={ref} className="div-chart" style={{ width: w, height: h }} role="img" aria-label="Across the passband: what's heard against A, and how alike A and B are" />;
}

// ---------------------------------------------------------------------------------------------------------------
// The messages

function DivLog({ rx }: { rx: number }) {
  const log = divctl.useDiv((s) => s.logs[rx]);
  const box = useRef<HTMLOListElement>(null);
  useEffect(() => {
    const el = box.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [log?.length]);
  return (
    <div className="div-log">
      <ol ref={box} className="div-loglist" aria-live="polite">
        {(log ?? []).map((l, i) => (
          <li key={i}>
            <span className="cw-at">{hhmmss(l.at)}</span> {l.text}
          </li>
        ))}
        {!log?.length && <li className="dim">Nothing yet.</li>}
      </ol>
      <button className="btn" disabled={!log?.length} onClick={() => divctl.clearLog(rx)}>
        Clear
      </button>
    </div>
  );
}
