// The Spectrogram panel: the radio's last hour of the full band (engine/spectrogram.ts, ui/sgctl.ts), UTC down the
// side and MHz along the top, labelled as the spectrum panes are (the band plan's strip, band names, the same ticks).
//
// Docked in a side it's a preview: the hour as it grows a minute at a time and then rolls, the statistic to show,
// and a click opening it large in a dialog to zoom and read. Floating, or in a window of its own, the panel itself is
// that full viewer. Zoom about the pointer (the wheel: frequency; with shift: time; a pinch), drag to pan, shift-drag
// a box, double-click for the whole again, right-click or Backspace to step back; a click tunes the selected receiver.

import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent as RKeyboardEvent, type PointerEvent as RPointerEvent } from 'react';
import { createPortal } from 'react-dom';
import { useStore } from '../store';
import * as S from '../engine/spectrogram';
import * as Sc from '../engine/scale';
import * as P from '../engine/prefs';
import { at as bandAt } from '../engine/bandplan';
import { SgRender } from '../engine/sgrender';
import { useLut } from './Colours';
import { darkVar } from '../engine/theme';
import * as sgctl from './sgctl';
import * as spotsctl from './spotsctl';
import { Confirm } from './Confirm';

/** (the drawing stays dark in the light theme) */
const css = darkVar;
const HOME: [number, number] = [0, 30e6];

let prefs: S.Kept = P.get('spectrogram');
const prefListeners = new Set<() => void>();
function setPrefs(p: Partial<S.Kept>): void {
  prefs = { ...prefs, ...p };
  P.put('spectrogram', prefs);
  for (const f of prefListeners) f();
}
function usePrefs(): S.Kept {
  const [, tick] = useState(0); // (a redraw when the settings change)
  useEffect(() => {
    const f = () => tick((n) => n + 1);
    prefListeners.add(f);
    return () => void prefListeners.delete(f);
  }, []);
  return prefs;
}

/** The radio's state, re-read when it changes. */
function useSgState(): S.State | null {
  const [st, set] = useState(sgctl.getState());
  useEffect(() => sgctl.onChange(() => set(sgctl.getState())), []);
  return st;
}

let nextViewer = 1;

/** "14.0742 MHz" to the precision a column allows. */
function mhzText(hz: number, res: number): string {
  const d = res >= 100e3 ? 2 : res >= 10e3 ? 3 : 4;
  return `${(hz / 1e6).toFixed(d)} MHz`;
}

function flagText(f: number): string {
  return [f & S.FLAG_KEYED ? 'transmitting' : '', f & S.FLAG_CLIPPED ? 'ADC clipped' : '', f & S.FLAG_GAIN ? 'gain changed' : ''].filter(Boolean).join(', ');
}

interface Hover {
  x: number;
  y: number;
}

interface Box {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

/** One viewer: the heat map with its scales. `full`: the roomy layout (floating, a window, the dialog); else the
 * docked preview, whose click calls `onOpen`. `active`: it drives what's asked of the server. */
function Viewer({ full, active, onOpen }: { full: boolean; active: boolean; onOpen?: () => void }) {
  const p = usePrefs();
  const st = useSgState();
  const lut = useLut();
  useStore((s) => s.theme); // (redrawn in another's colours)
  const bound = useStore((s) => s.bound);
  const plan = useStore((s) => s.bandPlan);
  const selected = useStore((s) => s.selectedRx);
  const selHz = useStore((s) => (s.selectedRx !== null ? Number(s.receivers[s.selectedRx]?.params?.freqMhz ?? 0n) / 1000 : null));
  const radio = useStore((s) => s.radios.find((r) => r.radioId === s.bound));
  const txBands = useMemo(() => (radio && radio.capabilities & 1 ? radio.txBands.map((b) => [b.lowHz, b.highHz] as [number, number]) : []), [radio]);
  const segments = useMemo(() => plan.bands.flatMap((b) => b.segments), [plan]);
  const id = useRef(nextViewer++).current;

  const mapRef = useRef<HTMLDivElement>(null);
  const glRef = useRef<HTMLCanvasElement>(null);
  const ovRef = useRef<HTMLCanvasElement>(null);
  const scaleRef = useRef<HTMLCanvasElement>(null);
  const timeRef = useRef<HTMLCanvasElement>(null);
  const barRef = useRef<HTMLCanvasElement>(null);
  const render = useRef<SgRender | null>(null);
  const [size, setSize] = useState({ w: 0, h: 0 });
  const [glError, setGlError] = useState('');

  // The view: null follows now (the growing, then rolling, hour over the home span); else where the operator put it.
  const [view, setViewRaw] = useState<(S.View & { live: boolean }) | null>(null);
  const history = useRef<S.View[]>([]);
  // A click's tune, held until it's clear it isn't the first of a double-click (which goes home instead).
  const pendingTune = useRef<number | null>(null);
  const cancelTune = () => {
    if (pendingTune.current !== null) clearTimeout(pendingTune.current);
    pendingTune.current = null;
  };
  useEffect(() => cancelTune, []);
  const [hover, setHover] = useState<Hover | null>(null);
  const [box, setBox] = useState<Box | null>(null);
  const [clearing, setClearing] = useState(false);
  const [, setTick] = useState(0);
  const autoLv = useRef<[number, number]>([-125, -60]);
  const eased = useRef<{ from: number; to: number; at: number } | null>(null);

  // The home span: the whole band, or (the preview, if asked) the selected receiver's band with a margin.
  const home = useMemo<[number, number]>(() => {
    if (!full && p.band && selHz !== null) {
      const b = bandAt(plan, selHz).band;
      if (b) {
        const m = Math.max(50e3, (b.hi - b.lo) * 0.15);
        return [Math.max(0, b.lo - m), Math.min(S.TOP_HZ, b.hi + m)];
      }
    }
    return HOME;
  }, [full, p.band, selHz, plan]);

  const ring = sgctl.ring();
  const tMax = (st?.newest ?? Math.floor(Date.now() / 1000)) + 1;
  const bounds: S.Bounds = { tMax };
  // (a view at now keeps following it, its span as it is: a zoom in frequency doesn't stop the rows coming in)
  const setV = (v: S.View | null) => setViewRaw(v ? { ...v, live: S.following(v, bounds) } : null);
  const span = S.spanFor(st && st.newest ? { oldest: st.oldest, newest: st.newest } : null);
  const followed: S.View = { t0: tMax - span, t1: tMax, f0: home[0], f1: home[1] };
  // (the minute's step out eases over a quarter of a second rather than jumping)
  if (!view) {
    const e = eased.current;
    if (!e || e.to !== followed.t0) eased.current = { from: e ? e.to : followed.t0, to: followed.t0, at: performance.now() };
  }
  const shown: S.View = !view ? followed : view.live ? { ...view, t1: tMax, t0: tMax - (view.t1 - view.t0) } : view;
  const following = !view || view.live;

  // Sizes.
  useEffect(() => {
    const el = mapRef.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setSize({ w: Math.round(el.clientWidth), h: Math.round(el.clientHeight) }));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // The renderer.
  useEffect(() => {
    const c = glRef.current;
    if (!c) return;
    try {
      const r = new SgRender(c);
      r.setPalette(lut);
      render.current = r;
    } catch (e) {
      setGlError(String((e as Error).message));
    }
    return () => {
      render.current?.dispose();
      render.current = null;
    };
  }, []);
  useEffect(() => render.current?.setPalette(lut), [lut]);

  // Redrawn on anything new from the server.
  useEffect(() => sgctl.onChange(() => setTick((n) => n + 1)), []);

  // What's asked of the server: the columns for the frequencies in view (the home span's ring while it's fine
  // enough; else a ring of the view with a quarter more each side, at one and a half times the pixels), the seconds
  // in view at the map's height.
  const lastWant = useRef<sgctl.Want | null>(null);
  useEffect(() => {
    if (!active || bound === null || size.w < 16 || size.h < 16) return;
    const w = size.w;
    const homeRes = (home[1] - home[0]) / w;
    const viewRes = (shown.f1 - shown.f0) / w;
    let f0 = home[0];
    let f1 = home[1];
    let width = w;
    if (homeRes > 1.5 * viewRes && homeRes > S.BIN_HZ) {
      const lw = lastWant.current;
      const lres = lw ? (lw.f1 - lw.f0) / lw.width : 0;
      // (a zoom ring that still covers the view at about its resolution: kept)
      if (lw && lw.f0 <= shown.f0 && lw.f1 >= shown.f1 && lres <= 1.5 * viewRes && lres >= viewRes / 1.5 && lw.f0 !== home[0]) {
        f0 = lw.f0;
        f1 = lw.f1;
        width = lw.width;
      } else {
        const df = shown.f1 - shown.f0;
        f0 = Math.max(0, shown.f0 - df / 4);
        f1 = Math.min(S.TOP_HZ, shown.f1 + df / 4);
        width = Math.min(4096, Math.round(w * 1.5));
      }
    }
    const want: sgctl.Want = { f0, f1, width, height: size.h, t0: Math.floor(shown.t0), t1: Math.ceil(shown.t1), stat: p.stat };
    lastWant.current = want;
    sgctl.show(id, want);
  }, [active, bound, size.w, size.h, home[0], home[1], shown.f0, shown.f1, Math.floor(shown.t0), Math.ceil(shown.t1), p.stat, id]);
  useEffect(() => () => sgctl.hide(id), [id]);
  useEffect(() => {
    if (!active) sgctl.hide(id);
  }, [active, id]);

  // Levels: automatic from what's in view (a coarse sample, eased), or the operator's.
  const levels: [number, number] = p.levels ?? autoLv.current;
  useEffect(() => {
    if (p.levels || !ring || ring.newest === null) return;
    const g = ring.geo;
    const codes: number[] = [];
    const c0 = Math.max(0, Math.floor(S.colAt(g, shown.f0)));
    const c1 = Math.min(g.cols, Math.ceil(S.colAt(g, shown.f1)));
    const s0 = Math.floor(shown.t0);
    const s1 = Math.ceil(shown.t1);
    const ds = Math.max(1, Math.floor((s1 - s0) / 80));
    const dc = Math.max(1, Math.floor((c1 - c0) / 200));
    for (let s = s0; s < s1; s += ds) for (let c = c0; c < c1; c += dc) codes.push(ring.at(s, c));
    const a = S.autoLevels(codes, g);
    if (!a) return;
    const [lo, hi] = autoLv.current;
    // (eased, so the colours don't jump with each second)
    autoLv.current = Math.abs(a[0] - lo) > 15 || Math.abs(a[1] - hi) > 15 ? a : [lo + (a[0] - lo) * 0.3, hi + (a[1] - hi) * 0.3];
  });

  // The frame: the heat map and every scale, at the device's pixels.
  const draw = () => {
    const dpr = (mapRef.current?.ownerDocument.defaultView ?? window).devicePixelRatio || 1;
    const { w, h } = size;
    if (w < 2 || h < 2) return;
    let v = shown;
    const e = eased.current;
    if (!view && e) {
      const k = Math.min(1, (performance.now() - e.at) / 250);
      const t0 = e.from + (e.to - e.from) * (1 - (1 - k) ** 3);
      v = { ...v, t0 };
    }
    const bg = css('--wf-nodata') || '#15181b';
    const n = parseInt(bg.replace('#', ''), 16);
    render.current?.draw({ view: v, ring, lo: levels[0], hi: levels[1], w: Math.round(w * dpr), h: Math.round(h * dpr), dpr, bg: [((n >> 16) & 255) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255] });
    drawOverlay(ovRef.current, v, w, h, dpr);
    drawScale(scaleRef.current, v, w, dpr);
    drawTime(timeRef.current, v, h, dpr);
    if (full) drawBar(barRef.current, h, dpr);
  };

  const raf = useRef(0);
  useEffect(() => {
    const win = mapRef.current?.ownerDocument.defaultView ?? window;
    win.cancelAnimationFrame(raf.current);
    raf.current = win.requestAnimationFrame(() => {
      draw();
      // (while the step out eases)
      const e = eased.current;
      if (!view && e && performance.now() - e.at < 260) raf.current = win.requestAnimationFrame(function again() {
        draw();
        if (performance.now() - e.at < 260) raf.current = win.requestAnimationFrame(again);
      });
    });
  });

  function fit(c: HTMLCanvasElement | null, w: number, h: number, dpr: number): CanvasRenderingContext2D | null {
    if (!c) return null;
    const W = Math.round(w * dpr);
    const H = Math.round(h * dpr);
    if (c.width !== W || c.height !== H) {
      c.width = W;
      c.height = H;
    }
    const ctx = c.getContext('2d')!;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);
    return ctx;
  }

  const fx = (v: S.View, w: number, hz: number) => ((hz - v.f0) / (v.f1 - v.f0)) * w;
  const ty = (v: S.View, h: number, t: number) => ((v.t1 - t) / (v.t1 - v.t0)) * h;

  function drawOverlay(c: HTMLCanvasElement | null, v: S.View, w: number, h: number, dpr: number) {
    const ctx = fit(c, w, h, dpr);
    if (!ctx) return;
    // Minute lines (the time scale's majors), faint.
    const { ticks } = Sc.timeTicks(v.t0, v.t1, h / (v.t1 - v.t0), full ? 56 : 40);
    ctx.strokeStyle = 'rgba(255,255,255,0.07)';
    ctx.lineWidth = 1;
    for (const t of ticks) {
      if (!t.major) continue;
      const y = Math.round(ty(v, h, t.t)) + 0.5;
      ctx.beginPath();
      ctx.moveTo(0, y);
      ctx.lineTo(w, y);
      ctx.stroke();
    }
    // The selected receiver's dial.
    if (selHz !== null && selHz > v.f0 && selHz < v.f1) {
      const x = Math.round(fx(v, w, selHz)) + 0.5;
      ctx.strokeStyle = css('--accent');
      ctx.globalAlpha = 0.55;
      ctx.setLineDash([3, 4]);
      ctx.beginPath();
      ctx.moveTo(x, 0);
      ctx.lineTo(x, h);
      ctx.stroke();
      ctx.setLineDash([]);
      ctx.globalAlpha = 1;
    }
    // The crosshair.
    if (hover && !box) {
      ctx.strokeStyle = 'rgba(255,255,255,0.35)';
      ctx.beginPath();
      ctx.moveTo(Math.round(hover.x) + 0.5, 0);
      ctx.lineTo(Math.round(hover.x) + 0.5, h);
      ctx.moveTo(0, Math.round(hover.y) + 0.5);
      ctx.lineTo(w, Math.round(hover.y) + 0.5);
      ctx.stroke();
    }
    if (box) {
      ctx.fillStyle = `${css('--accent')}1f`;
      ctx.strokeStyle = css('--accent');
      const x = Math.min(box.x0, box.x1);
      const y = Math.min(box.y0, box.y1);
      ctx.fillRect(x, y, Math.abs(box.x1 - box.x0), Math.abs(box.y1 - box.y0));
      ctx.strokeRect(x + 0.5, y + 0.5, Math.abs(box.x1 - box.x0), Math.abs(box.y1 - box.y0));
    }
  }

  const scaleH = full ? 46 : 32;
  function drawScale(c: HTMLCanvasElement | null, v: S.View, w: number, dpr: number) {
    const ctx = fit(c, w, scaleH, dpr);
    if (!ctx) return;
    const hzpp = (v.f1 - v.f0) / w;
    const grid = css('--line-1');
    // Band names on the first row, a bracket under each over its span.
    ctx.font = `600 11px "IBM Plex Sans Condensed", "IBM Plex Sans", sans-serif`;
    const labels = Sc.bandLabels(plan.bands, v.f0, hzpp, w, (s) => ctx.measureText(s).width);
    for (const l of labels) {
      const a = Math.max(0, l.a);
      const b = Math.min(w, l.b);
      ctx.fillStyle = css('--text-1');
      ctx.globalAlpha = 0.9;
      ctx.textAlign = 'left';
      ctx.textBaseline = 'top';
      ctx.fillText(l.text, l.x + 3, 2);
      ctx.globalAlpha = 0.5;
      ctx.fillStyle = css('--accent');
      ctx.fillRect(a, 14, Math.max(1, b - a), 1);
    }
    ctx.globalAlpha = 1;
    if (full) Sc.drawFreqTicks(ctx, v.f0, hzpp, w, grid, undefined, 16, true);
    else {
      // (the preview: the majors' labels only, small)
      const { ticks, step } = Sc.freqTicks(v.f0, hzpp * 1.4, Math.round(w / 1.4));
      ctx.fillStyle = css('--text-3');
      ctx.font = `500 10px "IBM Plex Mono", ui-monospace, monospace`;
      ctx.textAlign = 'center';
      ctx.textBaseline = 'top';
      for (const t of ticks) {
        if (!t.major) continue;
        const text = Sc.formatHz(t.hz, step);
        const half = ctx.measureText(text).width / 2 + 2;
        ctx.fillText(text, Math.max(half, Math.min(w - half, t.x * 1.4)), 15);
      }
    }
    Sc.drawStrip(ctx, Sc.segmentStrip(segments, txBands, v.f0, hzpp, w), scaleH - 1);
  }

  const timeW = full ? 70 : 46;
  function drawTime(c: HTMLCanvasElement | null, v: S.View, h: number, dpr: number) {
    const ctx = fit(c, timeW, h, dpr);
    if (!ctx) return;
    // Seconds flagged: a mark at the axis's edge (red transmitting, amber clipped).
    if (ring) {
      const pps = h / (v.t1 - v.t0);
      for (let s = Math.floor(v.t0); s < v.t1; s++) {
        const slot = S.Ring.slot(s);
        if (ring.sec[slot] !== s) continue;
        const f = ring.flags[slot]!;
        if (!f) continue;
        const y = ty(v, h, s + 1);
        ctx.fillStyle = f & S.FLAG_KEYED ? css('--tx') : css('--warn');
        ctx.fillRect(0, y, 3, Math.max(1, pps));
      }
    }
    const { ticks } = Sc.timeTicks(v.t0, v.t1, h / (v.t1 - v.t0), full ? 56 : 40);
    ctx.strokeStyle = css('--line-2');
    ctx.fillStyle = css('--text-2');
    ctx.font = `500 ${full ? 11 : 10}px "IBM Plex Mono", ui-monospace, monospace`;
    ctx.textAlign = 'left';
    ctx.textBaseline = 'middle';
    for (const t of ticks) {
      const y = Math.round(ty(v, h, t.t)) + 0.5;
      ctx.beginPath();
      ctx.moveTo(4, y);
      ctx.lineTo(t.major ? 10 : 7, y);
      ctx.stroke();
      if (!t.major) continue;
      // (the preview's axis is narrow: seconds as ":30", whole minutes as "10:48")
      const label = full || t.t % 60 === 0 ? t.label.slice(0, full ? undefined : 5) : `:${String(((t.t % 60) + 60) % 60).padStart(2, '0')}`;
      ctx.fillText(label, 13, Math.max(6, Math.min(h - 6, y)));
    }
  }

  function drawBar(c: HTMLCanvasElement | null, h: number, dpr: number) {
    const ctx = fit(c, 44, h, dpr);
    if (!ctx) return;
    const pal = lut;
    for (let y = 0; y < h - 24; y++) {
      const i = Math.round((1 - y / (h - 24)) * 255) * 4;
      ctx.fillStyle = `rgb(${pal[i]},${pal[i + 1]},${pal[i + 2]})`;
      ctx.fillRect(4, y + 12, 10, 1);
    }
    ctx.fillStyle = css('--text-2');
    ctx.font = `500 10px "IBM Plex Mono", ui-monospace, monospace`;
    ctx.textAlign = 'left';
    ctx.textBaseline = 'middle';
    ctx.fillText(String(Math.round(levels[1])), 16, 12);
    ctx.fillText(String(Math.round(levels[0])), 16, h - 12);
  }

  // Where the pointer is: its second, frequency, column and level.
  const readout = useMemo(() => {
    if (!hover || !ring || size.w < 2) return null;
    const t = shown.t1 - (hover.y / size.h) * (shown.t1 - shown.t0);
    const hz = shown.f0 + (hover.x / size.w) * (shown.f1 - shown.f0);
    const s = Math.floor(t);
    const g = ring.geo;
    const c = Math.floor(S.colAt(g, hz));
    const code = ring.at(s, c);
    const slot = S.Ring.slot(s);
    const held = ring.sec[slot] === s;
    const peakAt = S.peakHz(g, (k) => ring.at(s, k), c);
    const res = g.bpc * g.binHz;
    return {
      s,
      hz: code ? peakAt : hz,
      res,
      dbm: S.dbmOf(g, code),
      count: held ? ring.count[slot]! : 0,
      flags: held ? ring.flags[slot]! : 0,
    };
  }, [hover, ring, shown.t0, shown.t1, shown.f0, shown.f1, size.w, size.h, st?.newest]);

  // Interaction.
  const go = useCallback(
    (v: S.View | null) => {
      if (v && view) history.current.push(shown);
      else if (v && !view) history.current.push(followed);
      if (history.current.length > 50) history.current.shift();
      setV(v);
    },
    [view, followed, shown],
  );
  const back = () => {
    const v = history.current.pop();
    setV(v && !(v.t1 >= tMax - 0.5 && v.f0 === home[0] && v.f1 === home[1]) ? v : null);
  };

  useEffect(() => {
    const el = mapRef.current;
    if (!el || !full) return;
    const wheel = (e: WheelEvent) => {
      e.preventDefault();
      const r = el.getBoundingClientRect();
      const fxAt = (e.clientX - r.left) / r.width;
      const tyAt = 1 - (e.clientY - r.top) / r.height;
      const cur = shown;
      // (a trackpad's sideways swipe pans; a pinch is a wheel with ctrl)
      if (!e.ctrlKey && Math.abs(e.deltaX) > Math.abs(e.deltaY)) {
        setV(S.pan(cur, (e.deltaX / r.width) * (cur.f1 - cur.f0), 0, bounds));
        return;
      }
      const k = Math.exp(Math.max(-1, Math.min(1, e.deltaY * (e.deltaMode === 1 ? 0.05 : 0.0025))));
      const next = e.shiftKey ? S.zoom(cur, 't', k, tyAt, bounds) : S.zoom(cur, 'f', k, fxAt, bounds);
      if (!view) history.current.push(followed);
      setV(next);
    };
    el.addEventListener('wheel', wheel, { passive: false });
    return () => el.removeEventListener('wheel', wheel);
  });

  const drag = useRef<{ x: number; y: number; v: S.View; box: boolean; moved: boolean } | null>(null);
  const onDown = (e: RPointerEvent) => {
    if (e.button !== 0) return;
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    const r = e.currentTarget.getBoundingClientRect();
    drag.current = { x: e.clientX - r.left, y: e.clientY - r.top, v: shown, box: e.shiftKey && full, moved: false };
  };
  const onMove = (e: RPointerEvent) => {
    const r = e.currentTarget.getBoundingClientRect();
    const x = e.clientX - r.left;
    const y = e.clientY - r.top;
    setHover({ x, y });
    const d = drag.current;
    if (!d) return;
    if (Math.abs(x - d.x) + Math.abs(y - d.y) > 4) d.moved = true;
    if (!d.moved || !full) return;
    if (d.box) setBox({ x0: d.x, y0: d.y, x1: x, y1: y });
    else {
      const df = -((x - d.x) / r.width) * (d.v.f1 - d.v.f0);
      const dt = ((y - d.y) / r.height) * (d.v.t1 - d.v.t0);
      if (!view) history.current.push(followed);
      setV(S.pan(d.v, df, dt, bounds));
    }
  };
  const onUp = (e: RPointerEvent) => {
    const d = drag.current;
    drag.current = null;
    if (!d) return;
    const r = e.currentTarget.getBoundingClientRect();
    if (!full) {
      if (!d.moved) onOpen?.();
      return;
    }
    if (d.box && box) {
      setBox(null);
      const v = d.v;
      const [xa, xb] = [Math.min(box.x0, box.x1) / r.width, Math.max(box.x0, box.x1) / r.width];
      const [ya, yb] = [Math.min(box.y0, box.y1) / r.height, Math.max(box.y0, box.y1) / r.height];
      if (xb - xa > 0.01 && yb - ya > 0.01) {
        go(S.clampView({ f0: v.f0 + xa * (v.f1 - v.f0), f1: v.f0 + xb * (v.f1 - v.f0), t1: v.t1 - ya * (v.t1 - v.t0), t0: v.t1 - yb * (v.t1 - v.t0) }, bounds));
      }
      return;
    }
    if (d.moved || !readout || selected === null || e.detail > 1) return;
    const hz = Math.round(readout.hz / 100) * 100;
    cancelTune();
    pendingTune.current = window.setTimeout(() => {
      pendingTune.current = null;
      spotsctl.tuneSelected(hz, '');
    }, 300);
  };

  const onKey = (e: RKeyboardEvent) => {
    if (!full) return;
    const cur = shown;
    const df = (cur.f1 - cur.f0) * 0.1;
    const dt = (cur.t1 - cur.t0) * 0.1;
    const k: Record<string, () => void> = {
      '+': () => go(S.zoom(cur, e.shiftKey ? 't' : 'f', 0.7, 0.5, bounds)),
      '=': () => go(S.zoom(cur, 'f', 0.7, 0.5, bounds)),
      '-': () => go(S.zoom(cur, e.shiftKey ? 't' : 'f', 1 / 0.7, 0.5, bounds)),
      ArrowLeft: () => setV(S.pan(cur, -df, 0, bounds)),
      ArrowRight: () => setV(S.pan(cur, df, 0, bounds)),
      ArrowUp: () => setV(S.pan(cur, 0, dt, bounds)),
      ArrowDown: () => setV(S.pan(cur, 0, -dt, bounds)),
      Backspace: back,
      Home: () => go(null),
      '0': () => go(null),
    };
    const f = k[e.key];
    if (f) {
      e.preventDefault();
      f();
    }
  };

  const bandPresets = useMemo(() => plan.bands.filter((b) => b.hi <= S.TOP_HZ), [plan]);
  const goBand = (name: string) => {
    if (name === '') return go({ ...shown, f0: HOME[0], f1: HOME[1] });
    const b = plan.bands.find((x) => x.name === name);
    if (!b) return;
    const m = Math.max(20e3, (b.hi - b.lo) * 0.1);
    go(S.clampView({ ...shown, f0: b.lo - m, f1: b.hi + m }, bounds));
  };

  const png = () => {
    const dpr = (mapRef.current?.ownerDocument.defaultView ?? window).devicePixelRatio || 1;
    const sc = scaleRef.current!;
    const gl = glRef.current!;
    const ov = ovRef.current!;
    const tm = timeRef.current!;
    const out = document.createElement('canvas');
    out.width = gl.width + tm.width;
    out.height = sc.height + gl.height;
    const ctx = out.getContext('2d')!;
    ctx.fillStyle = css('--bg-1');
    ctx.fillRect(0, 0, out.width, out.height);
    ctx.drawImage(sc, 0, 0);
    ctx.drawImage(gl, 0, sc.height);
    ctx.drawImage(ov, 0, sc.height);
    ctx.drawImage(tm, gl.width, sc.height);
    ctx.fillStyle = css('--text-2');
    ctx.font = `${11 * dpr}px "IBM Plex Mono", monospace`;
    ctx.fillText('UTC', gl.width + 6 * dpr, 14 * dpr);
    out.toBlob((b) => {
      if (!b) return;
      const a = document.createElement('a');
      const d = new Date(shown.t1 * 1000).toISOString().replace(/[-:]/g, '').replace(/\..*/, 'Z');
      a.href = URL.createObjectURL(b);
      a.download = `spectrogram-${d}.png`;
      a.click();
      setTimeout(() => URL.revokeObjectURL(a.href), 1000);
    });
  };

  // The colour bar's drag: its upper half moves the top, its lower half the bottom (a pixel a quarter of a dB).
  const barDrag = useRef<{ y: number; lv: [number, number]; top: boolean } | null>(null);

  const status =
    bound === null
      ? 'No radio taken'
      : st && !st.kept
        ? 'This server keeps no spectrogram (started with --no-spectrogram)'
        : !ring || ring.newest === null
          ? 'Waiting for the first second…'
          : '';

  const stats = (
    <span className="seg" role="radiogroup" aria-label="Statistic">
      {(
        [
          [0, 'Mean', 'The average power each second: steady signals and the noise as they are'],
          [1, 'Peak', "The strongest snapshot each second: bursts a snapshot caught (the noise reads high)"],
          [2, 'Floor', 'The 20th percentile each second: impulses and anything on for less than about four fifths of the second left out'],
        ] as [number, string, string][]
      ).map(([k, n, t]) => (
        <button key={k} role="radio" aria-checked={p.stat === k} className={p.stat === k ? 'on' : ''} title={t} onClick={() => setPrefs({ stat: k })}>
          {n}
        </button>
      ))}
    </span>
  );

  const cursor = full ? (box ? 'crosshair' : drag.current?.moved ? 'grabbing' : 'crosshair') : 'zoom-in';

  return (
    <div className={`sg-viewer ${full ? 'full' : 'compact'}`} style={{ '--sg-scale': `${scaleH}px`, '--sg-time': `${timeW}px` } as CSSProperties}>
      <div className="sg-bar">
        {stats}
        {!full && (
          <button className={`btn sg-mini ${p.band ? 'on' : ''}`} aria-pressed={p.band} title="Show the selected receiver's band rather than the whole 0–30 MHz" onClick={() => setPrefs({ band: !p.band })}>
            Band
          </button>
        )}
        {full && (
          <>
            <span className="seg" aria-label="Zoom">
              <button title="Zoom in (+; with shift: time)" onClick={() => go(S.zoom(shown, 'f', 0.6, 0.5, bounds))}>
                +
              </button>
              <button title="Zoom out (−)" onClick={() => go(S.zoom(shown, 'f', 1 / 0.6, 0.5, bounds))}>
                −
              </button>
              <button title="Back to the previous view (Backspace, or right-click)" disabled={!history.current.length} onClick={back}>
                ↶
              </button>
              <button title="The whole: the full band, following now (double-click, Home)" onClick={() => go(null)}>
                ⤢
              </button>
            </span>
            <select className="sg-bands" aria-label="Band" title="Zoom to a band (the band plan's)" value="" onChange={(e) => goBand(e.target.value)}>
              <option value="" disabled hidden>
                Band…
              </option>
              <option value="">0–30 MHz</option>
              {bandPresets.map((b) => (
                <option key={b.name} value={b.name}>
                  {b.name} m
                </option>
              ))}
            </select>
            <button className={`btn sg-mini ${p.levels ? '' : 'on'}`} aria-pressed={!p.levels} title="Colours from what's in view (on), or as set by dragging the colour bar (off)" onClick={() => setPrefs({ levels: p.levels ? null : [Math.round(levels[0]), Math.round(levels[1])] })}>
              Auto
            </button>
          </>
        )}
        <span className="sg-gap" />
        {following ? (
          <span className="sg-live" title="Following now: a new row each second">
            ● Live
          </span>
        ) : (
          <button className="btn sg-mini sg-back" title="Back to now, keeping the zoom in frequency" onClick={() => setV(view ? S.clampView({ ...view, t0: tMax - (view.t1 - view.t0), t1: tMax }, bounds) : null)}>
            Back to live
          </button>
        )}
        {full && (
          <button className="btn sg-mini" title="Save what's shown as a PNG" onClick={png} disabled={!ring}>
            PNG
          </button>
        )}
        <button className="btn sg-mini" title="Empty the radio's hour and start again from now (for every page on this radio)" disabled={bound === null || !st?.kept} onClick={() => setClearing(true)}>
          Clear
        </button>
        {!full && (
          <button className="btn sg-mini" title="Open large, to zoom and read" onClick={onOpen}>
            ⤢
          </button>
        )}
      </div>
      <div className="sg-grid">
        <canvas className="sg-scale" ref={scaleRef} />
        <span className="sg-corner">UTC</span>
        <div
          className="sg-map"
          ref={mapRef}
          tabIndex={full ? 0 : -1}
          style={{ cursor }}
          onPointerDown={onDown}
          onPointerMove={onMove}
          onPointerUp={onUp}
          onPointerLeave={() => setHover(null)}
          onDoubleClick={() => {
            cancelTune();
            if (full) go(null);
          }}
          onContextMenu={(e) => {
            if (!full) return;
            e.preventDefault();
            back();
          }}
          onKeyDown={onKey}
          role="img"
          aria-label="Spectrogram: frequency across, time down, newest at the top"
        >
          <canvas ref={glRef} />
          <canvas ref={ovRef} />
          {(status || glError) && <div className="sg-status">{glError ? `Can't draw: ${glError}` : status}</div>}
          {!full && readout && (
            <div className="sg-tip" style={{ left: Math.min(size.w - 150, hover!.x + 12), top: Math.max(0, hover!.y - 34) }}>
              {Sc.utcLabel(readout.s, 1)} · {mhzText(readout.hz, readout.res)}
              {readout.dbm !== null ? ` · ${readout.dbm.toFixed(1)} dBm` : ''}
            </div>
          )}
        </div>
        <canvas className="sg-time" ref={timeRef} />
        {full && (
          <canvas
            className="sg-colour"
            ref={barRef}
            title="The colours' range, dBm: drag the top or bottom half to move that end; double-click for automatic"
            onPointerDown={(e) => {
              (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
              const r = e.currentTarget.getBoundingClientRect();
              barDrag.current = { y: e.clientY, lv: [levels[0], levels[1]], top: e.clientY - r.top < r.height / 2 };
            }}
            onPointerMove={(e) => {
              const d = barDrag.current;
              if (!d) return;
              const dy = (d.y - e.clientY) * 0.25;
              const lv: [number, number] = d.top ? [d.lv[0], Math.max(d.lv[0] + 10, d.lv[1] + dy)] : [Math.min(d.lv[1] - 10, d.lv[0] + dy), d.lv[1]];
              setPrefs({ levels: [Math.round(lv[0]), Math.round(lv[1])] });
            }}
            onPointerUp={() => (barDrag.current = null)}
            onDoubleClick={() => setPrefs({ levels: null })}
          />
        )}
      </div>
      {full && (
        <div className="sg-readout" aria-live="off">
          {readout ? (
            <>
              <span>{Sc.utcLabel(readout.s, 1)} UTC</span>
              <span>{mhzText(readout.hz, readout.res)}</span>
              <span>{readout.dbm !== null ? `${readout.dbm.toFixed(1)} dBm` : 'no data'}</span>
              <span className="dim">
                {readout.count ? `${readout.count} snapshots` : ''}
                {readout.flags ? ` · ${flagText(readout.flags)}` : ''}
              </span>
              <span className="dim sg-res">{`${(readout.res / 1e3).toFixed(readout.res < 10e3 ? 1 : 0)} kHz a column`}</span>
            </>
          ) : (
            <span className="dim">
              {st && st.newest ? `Held: ${Sc.utcLabel(st.oldest, 1)} to ${Sc.utcLabel(st.newest, 1)} UTC · ` : ''}Wheel: zoom (shift: time) · drag: pan · shift-drag: box · double-click: the whole · click: tune
            </span>
          )}
        </div>
      )}
      {clearing && (
        <Confirm
          title="Clear the spectrogram?"
          yes="Clear it"
          danger
          onYes={() => {
            setClearing(false);
            setV(null);
            history.current = [];
            sgctl.clear();
          }}
          onNo={() => setClearing(false)}
        >
          The radio's last hour is emptied for every page on it, and it starts again from now.
        </Confirm>
      )}
    </div>
  );
}

/** The large viewer over the page (the docked preview's click), in the window the panel is in. */
function Dialog({ doc, onClose }: { doc: Document; onClose: () => void }) {
  useEffect(() => {
    const win = doc.defaultView ?? window;
    const esc = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.stopPropagation();
        onClose();
      }
    };
    win.addEventListener('keydown', esc, true);
    return () => win.removeEventListener('keydown', esc, true);
  }, [doc, onClose]);
  return createPortal(
    <div className="picker-wrap sg-dialog-wrap" onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
      <section className="picker sg-dialog" role="dialog" aria-modal="true" aria-label="Spectrogram">
        <header>
          <h2>Spectrogram</h2>
          <button className="btn sg-mini" title="Close (Esc)" onClick={onClose}>
            ✕
          </button>
        </header>
        <Viewer full active />
      </section>
    </div>,
    doc.body,
  );
}

export function SpectrogramPanel() {
  const root = useRef<HTMLElement>(null);
  const p = usePrefs();
  const [roomy, setRoomy] = useState(false);
  const [docked, setDocked] = useState(true);
  const [open, setOpen] = useState(false);
  useEffect(() => {
    const el = root.current;
    if (!el) return;
    const check = () => {
      const d = !!el.closest('.dock-side');
      setDocked(d);
      setRoomy(!d && el.clientWidth >= 640 && el.clientHeight >= 360);
    };
    check();
    const ro = new ResizeObserver(check);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  // (the preview's height: dragged at its foot)
  const grip = useRef<{ y: number; h: number } | null>(null);
  return (
    <section ref={root} className={`rxp sg ${docked ? 'docked' : 'filled'}`} aria-label="Spectrogram" style={docked ? { height: p.h } : undefined}>
      <Viewer full={roomy} active={!open} onOpen={() => setOpen(true)} />
      {docked && (
        <div
          className="sg-grip"
          role="separator"
          aria-orientation="horizontal"
          title="Drag to change the height"
          onPointerDown={(e) => {
            (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
            grip.current = { y: e.clientY, h: p.h };
          }}
          onPointerMove={(e) => {
            const g = grip.current;
            if (g) setPrefs({ h: Math.max(160, Math.min(900, Math.round(g.h + e.clientY - g.y))) });
          }}
          onPointerUp={() => (grip.current = null)}
        />
      )}
      {open && root.current && <Dialog doc={root.current.ownerDocument} onClose={() => setOpen(false)} />}
    </section>
  );
}
