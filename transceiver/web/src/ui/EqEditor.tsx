import { winOf } from './winof';
import { useEffect, useRef, useState } from 'react';
import * as eq from '../engine/eq';
import { spectra, type SpecSource } from './spectra';
import { forget, sizeOf } from '../engine/elsize';
import { themeNow } from '../engine/theme';

const F_MIN = 20;
const fmtHz = (f: number) => (f >= 1000 ? `${+(f / 1000).toFixed(f >= 10000 ? 1 : 2)} k` : `${Math.round(f)}`);
const KIND_NAMES: Record<eq.Kind, string> = { lowShelf: 'Low shelf', peak: 'Peak', highShelf: 'High shelf' };

export interface EqChange {
  on?: boolean;
  graphic?: boolean;
  bands?: eq.Band[];
}

/**
 * The EQ, receive or transmit: the curve over the live audio spectrum, with the passband marked. Parametric: drag a
 * band's node (frequency and gain), the wheel over it sets Q, double-click flattens it, and every value is in the
 * table below. Graphic: ten faders, solved for a true response (the curve reads each fader at its centre).
 */
export function EqEditor({
  on,
  graphic,
  bands,
  fs = 48000,
  maxHz,
  passband,
  sources,
  onChange,
}: {
  on: boolean;
  graphic: boolean;
  bands: eq.Band[];
  fs?: number;
  maxHz: number;
  passband?: [number, number];
  sources: SpecSource[];
  onChange: (c: EqChange) => void;
}) {
  const ref = useRef<HTMLCanvasElement>(null);
  // The plot reaches past every band (and the passband's top), within what the audio can carry.
  const top = Math.min(0.49 * fs, 12000, Math.max(maxHz, ...bands.map((b) => Math.ceil((b.freq * 1.3) / 500) * 500)));
  const state = useRef({ bands, graphic, on, passband, maxHz: top, fs, sources, sel: -1, hover: -1 });
  state.current = { ...state.current, bands, graphic, on, passband, maxHz: top, fs, sources };
  const [sel, setSel] = useState(-1);
  const drag = useRef<{ i: number; id: number } | null>(null);
  const pending = useRef<eq.Band[] | null>(null);

  // Throttle drags to one change a frame.
  const send = (b: eq.Band[]) => {
    if (pending.current === null)
      winOf(ref.current).requestAnimationFrame(() => {
        const p = pending.current;
        pending.current = null;
        if (p) onChange({ bands: p });
      });
    pending.current = b;
  };

  const geom = (c: HTMLCanvasElement) => {
    const { w, h } = sizeOf(c);
    const top = state.current.maxHz;
    const x = (f: number) => (Math.log(Math.max(f, F_MIN) / F_MIN) / Math.log(top / F_MIN)) * w;
    const f = (px: number) => F_MIN * (top / F_MIN) ** (px / w);
    const y = (db: number) => h / 2 - (db / (eq.MAX_GAIN + 2)) * (h / 2);
    const g = (py: number) => ((h / 2 - py) / (h / 2)) * (eq.MAX_GAIN + 2);
    return { w, h, x, f, y, g };
  };

  useEffect(() => {
    const win = winOf(ref.current);
    let raf = 0;
    const spec = spectra();
    // (drawn only when something changes (a font loading too): its settings, the pointer on a node, its size, or live audio; the curve
    // worked out again only when the bands or the scale change)
    let was = '';
    let curveKey = '';
    let curve = new Float32Array(0);
    const draw = () => {
      raf = win.requestAnimationFrame(draw);
      const c = ref.current;
      if (!c) return;
      const dpr = win.devicePixelRatio;
      const s = state.current;
      const size = sizeOf(c);
      const key = `${size.w}|${size.h}|${dpr}|${c.ownerDocument.fonts?.status}|${themeNow()}|${JSON.stringify([s.bands, s.graphic, s.on, s.passband, s.maxHz, s.fs, s.sel, s.hover, s.sources])}`;
      if (!spec.poll(s.sources) && key === was) return;
      was = key;
      if (c.width !== Math.round(size.w * dpr) || c.height !== Math.round(size.h * dpr)) {
        c.width = Math.round(size.w * dpr);
        c.height = Math.round(size.h * dpr);
      }
      const ctx = c.getContext('2d')!;
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      const G = geom(c);
      const { w, h, x, y } = G;
      const cs = getComputedStyle(document.documentElement);
      const css = (v: string) => cs.getPropertyValue(v).trim();
      ctx.clearRect(0, 0, w, h);
      // Outside the passband: shaded, so the bandwidth reads at a glance.
      if (s.passband) {
        ctx.fillStyle = css('--bg-0');
        ctx.globalAlpha = 0.65;
        const a = x(Math.max(F_MIN, s.passband[0]));
        const b = x(Math.min(s.maxHz, s.passband[1]));
        ctx.fillRect(0, 0, a, h);
        ctx.fillRect(b, 0, w - b, h);
        ctx.globalAlpha = 1;
        ctx.fillStyle = css('--accent');
        ctx.fillRect(a, h - 2, b - a, 2);
      }
      // Grid: decades and their 2 and 5, every 6 dB.
      ctx.font = `500 10px "IBM Plex Mono", ui-monospace, monospace`;
      ctx.lineWidth = 1;
      for (const f of [20, 50, 100, 200, 500, 1000, 2000, 5000, 10000]) {
        if (f > s.maxHz) break;
        const xx = Math.round(x(f)) + 0.5;
        ctx.strokeStyle = css('--line-1');
        ctx.beginPath();
        ctx.moveTo(xx, 0);
        ctx.lineTo(xx, h);
        ctx.stroke();
        ctx.fillStyle = css('--text-3');
        ctx.textBaseline = 'bottom';
        if (f > 20) ctx.fillText(fmtHz(f), xx + 3, h - 3);
      }
      for (let d = -18; d <= 18; d += 6) {
        const yy = Math.round(y(d)) + 0.5;
        ctx.strokeStyle = d === 0 ? css('--line-2') : css('--line-1');
        ctx.beginPath();
        ctx.moveTo(0, yy);
        ctx.lineTo(w, yy);
        ctx.stroke();
        ctx.fillStyle = css('--text-3');
        ctx.textBaseline = 'middle';
        if (d !== 18 && d !== -18) ctx.fillText(`${d > 0 ? '+' : ''}${d}`, 3, yy - 6);
      }
      // The audio.
      spec(ctx, s.sources, w, h, G.f);
      // The curve that runs.
      const ck = `${w}|${JSON.stringify([s.bands, s.graphic, s.maxHz, s.fs])}`;
      if (ck !== curveKey) {
        curveKey = ck;
        const run = eq.running(s.bands, s.graphic);
        curve = new Float32Array(Math.floor(w) + 1);
        for (let px = 0; px < curve.length; px++) curve[px] = eq.response(run, Math.min(G.f(px), 0.49 * s.fs), s.fs);
      }
      ctx.beginPath();
      for (let px = 0; px < curve.length; px++) {
        if (px === 0) ctx.moveTo(px, y(curve[px]!));
        else ctx.lineTo(px, y(curve[px]!));
      }
      ctx.strokeStyle = s.on ? css('--accent') : css('--text-3');
      ctx.lineWidth = 2;
      ctx.setLineDash(s.on ? [] : [5, 4]);
      ctx.stroke();
      ctx.setLineDash([]);
      // The nodes.
      s.bands.forEach((b, i) => {
        const nx = x(b.freq);
        const ny = y(b.gain);
        const hot = i === s.sel || i === s.hover;
        ctx.beginPath();
        ctx.arc(nx, ny, hot ? 7 : 5.5, 0, 2 * Math.PI);
        ctx.fillStyle = hot ? css('--accent') : css('--bg-2');
        ctx.fill();
        ctx.strokeStyle = s.on ? css('--accent') : css('--text-3');
        ctx.lineWidth = 1.5;
        ctx.stroke();
        if (!s.graphic) {
          ctx.fillStyle = hot ? css('--bg-0') : css('--text-1');
          ctx.textAlign = 'center';
          ctx.textBaseline = 'middle';
          ctx.font = `600 9px "IBM Plex Mono", ui-monospace, monospace`;
          ctx.fillText(String(i + 1), nx, ny + 0.5);
          ctx.textAlign = 'left';
        }
      });
      // A legend for the spectra.
      ctx.textBaseline = 'top';
      ctx.font = `500 10px "IBM Plex Sans", system-ui, sans-serif`;
      let lx = w - 6;
      for (const src of [...s.sources].reverse()) {
        const tw = ctx.measureText(src.label).width;
        lx -= tw;
        ctx.fillStyle = css(src.color);
        ctx.fillText(src.label, lx, 5);
        lx -= 14;
      }
    };
    raf = win.requestAnimationFrame(draw);
    const el = ref.current;
    return () => {
      win.cancelAnimationFrame(raf);
      if (el) forget(el);
    };
    // The loop reads the latest props through `state`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const nodeAt = (e: { clientX: number; clientY: number }): number => {
    const c = ref.current!;
    const r = c.getBoundingClientRect();
    const { x, y } = geom(c);
    let best = -1;
    let d = 14;
    state.current.bands.forEach((b, i) => {
      const dd = Math.hypot(x(b.freq) - (e.clientX - r.left), y(b.gain) - (e.clientY - r.top));
      if (dd < d) {
        d = dd;
        best = i;
      }
    });
    return best;
  };

  const select = (i: number) => {
    state.current.sel = i;
    setSel(i);
  };

  const move = (e: React.PointerEvent) => {
    const c = ref.current!;
    if (!drag.current) {
      state.current.hover = nodeAt(e);
      c.style.cursor = state.current.hover >= 0 ? (graphic ? 'ns-resize' : 'grab') : 'default';
      return;
    }
    const r = c.getBoundingClientRect();
    const { f, g } = geom(c);
    const i = drag.current.i;
    const next = state.current.bands.map((b, j) => {
      if (j !== i) return b;
      const gain = Math.round(Math.max(-eq.MAX_GAIN, Math.min(eq.MAX_GAIN, g(e.clientY - r.top))) * 2) / 2;
      if (graphic) return { ...b, gain };
      const freq = Math.max(20, Math.min(12000, f(e.clientX - r.left)));
      return { ...b, freq: freq < 1000 ? Math.round(freq) : Math.round(freq / 10) * 10, gain };
    });
    state.current.bands = next;
    send(next);
  };

  const setBand = (i: number, p: Partial<eq.Band>) => onChange({ bands: bands.map((b, j) => (j === i ? { ...b, ...p } : b)) });
  const b = sel >= 0 ? bands[sel] : undefined;

  return (
    <div className={`eqed ${on ? '' : 'off'}`}>
      <div className="eqed-head">
        <button className={`btn ${on ? 'on' : ''}`} aria-pressed={on} onClick={() => onChange({ on: !on })}>
          EQ
        </button>
        <span className="seg" role="radiogroup" aria-label="EQ mode">
          <button role="radio" aria-checked={!graphic} className={!graphic ? 'on' : ''} onClick={() => graphic && onChange({ graphic: false, bands: eq.parametricFlat() })}>
            Parametric
          </button>
          <button
            role="radio"
            aria-checked={graphic}
            className={graphic ? 'on' : ''}
            title="Ten faders: the curve keeps the parametric EQ's sound"
            onClick={() => !graphic && onChange({ graphic: true, bands: eq.toGraphic(bands) })}
          >
            Graphic
          </button>
        </span>
        <button className="btn" disabled={bands.every((x) => x.gain === 0)} onClick={() => onChange({ bands: bands.map((x) => ({ ...x, gain: 0 })) })}>
          Flat
        </button>
        <span className="eqed-read">
          {b
            ? graphic
              ? `${fmtHz(b.freq)}Hz ${b.gain > 0 ? '+' : ''}${b.gain.toFixed(1)} dB`
              : `${sel + 1} ${KIND_NAMES[b.kind]} ${fmtHz(b.freq)}Hz ${b.gain > 0 ? '+' : ''}${b.gain.toFixed(1)} dB Q ${b.q.toFixed(2)}`
            : graphic
              ? 'Drag a fader or a node'
              : 'Drag a node: frequency and gain · wheel: Q · double-click: flat'}
        </span>
      </div>
      <canvas
        ref={ref}
        className="eqplot"
        aria-label="EQ curve over the audio spectrum"
        onPointerDown={(e) => {
          const i = nodeAt(e);
          select(i);
          if (i < 0) return;
          (e.target as HTMLElement).setPointerCapture(e.pointerId);
          drag.current = { i, id: e.pointerId };
        }}
        onPointerMove={move}
        onPointerUp={() => (drag.current = null)}
        onPointerCancel={() => (drag.current = null)}
        onDoubleClick={(e) => {
          const i = nodeAt(e);
          if (i >= 0) setBand(i, { gain: 0 });
        }}
        onWheel={(e) => {
          const i = nodeAt(e);
          if (i < 0 || graphic) return;
          const q = Math.max(0.3, Math.min(8, bands[i]!.q * Math.exp(-e.deltaY * 0.002)));
          select(i);
          send(bands.map((x, j) => (j === i ? { ...x, q: Math.round(q * 100) / 100 } : x)));
        }}
      />
      {graphic ? (
        <div className="eqfaders">
          {bands.map((x, i) => (
            <label key={i} className={i === sel ? 'sel' : ''}>
              <span className="st-v">{`${x.gain > 0 ? '+' : ''}${x.gain.toFixed(1)}`}</span>
              <input
                type="range"
                min={-eq.MAX_GAIN}
                max={eq.MAX_GAIN}
                step={0.5}
                value={x.gain}
                aria-label={`${fmtHz(x.freq)}Hz`}
                onFocus={() => select(i)}
                onDoubleClick={() => setBand(i, { gain: 0 })}
                onChange={(e) => setBand(i, { gain: Number(e.target.value) })}
              />
              <span className="st-l">{fmtHz(x.freq)}</span>
            </label>
          ))}
        </div>
      ) : (
        <div className="eqtable" role="table" aria-label="EQ bands">
          <span className="st-l">#</span>
          <span className="st-l">Type</span>
          <span className="st-l">Freq Hz</span>
          <span className="st-l">Gain dB</span>
          <span className="st-l">Q</span>
          <span />
          {bands.map((x, i) => (
            <BandRow key={i} i={i} b={x} sel={i === sel} onSelect={() => select(i)} onSet={(p) => setBand(i, p)} onRemove={bands.length > 1 ? () => onChange({ bands: bands.filter((_, j) => j !== i) }) : undefined} />
          ))}
          {bands.length < eq.MAX_BANDS && (
            <button className="btn eqadd" onClick={() => onChange({ bands: [...bands, { kind: 'peak', freq: 1000, gain: 0, q: 1 }] })}>
              Add band
            </button>
          )}
        </div>
      )}
    </div>
  );
}

/** A number field that edits on Enter or leaving it (not every keystroke), clamped. */
function Field({ value, min, max, step, onSet, label }: { value: number; min: number; max: number; step: number; onSet: (v: number) => void; label: string }) {
  const [text, setText] = useState<string | null>(null);
  const commit = () => {
    if (text === null) return;
    const v = Number(text);
    if (Number.isFinite(v)) onSet(Math.max(min, Math.min(max, v)));
    setText(null);
  };
  return (
    <input
      className="numin"
      inputMode="decimal"
      aria-label={label}
      value={text ?? String(+value.toFixed(step < 1 ? 2 : 0))}
      onChange={(e) => setText(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => {
        if (e.key === 'Enter') commit();
        if (e.key === 'Escape') setText(null);
        if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
          e.preventDefault();
          onSet(Math.max(min, Math.min(max, value + (e.key === 'ArrowUp' ? step : -step))));
        }
      }}
    />
  );
}

function BandRow({ i, b, sel, onSelect, onSet, onRemove }: { i: number; b: eq.Band; sel: boolean; onSelect: () => void; onSet: (p: Partial<eq.Band>) => void; onRemove?: () => void }) {
  return (
    <>
      <span className={`st-v ${sel ? 'sel' : ''}`} onClick={onSelect}>
        {i + 1}
      </span>
      <select value={b.kind} aria-label={`Band ${i + 1} type`} onFocus={onSelect} onChange={(e) => onSet({ kind: e.target.value as eq.Kind })}>
        <option value="lowShelf">Low shelf</option>
        <option value="peak">Peak</option>
        <option value="highShelf">High shelf</option>
      </select>
      <Field label={`Band ${i + 1} frequency`} value={b.freq} min={20} max={12000} step={b.freq < 1000 ? 10 : 100} onSet={(v) => onSet({ freq: v })} />
      <Field label={`Band ${i + 1} gain`} value={b.gain} min={-eq.MAX_GAIN} max={eq.MAX_GAIN} step={0.5} onSet={(v) => onSet({ gain: v })} />
      <Field label={`Band ${i + 1} Q`} value={b.q} min={0.3} max={8} step={0.1} onSet={(v) => onSet({ q: v })} />
      {onRemove ? (
        <button className="btn" aria-label={`Remove band ${i + 1}`} onClick={onRemove}>
          ✕
        </button>
      ) : (
        <span />
      )}
    </>
  );
}
