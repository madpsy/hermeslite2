// The FT window's small waterfall (0–3200 Hz of the decoder's audio, newest at the top, a rule where each period
// starts) with the Rx (green) and Tx (red) frequencies marked as WSJT-X marks them: from the frequency up by the
// signal's width. Click: Rx there; Shift+click: Tx; Ctrl/Cmd+click: both; drag a marker to move it. Along the top,
// the last cycle's calls at their frequencies (up to three rows, the weakest left out), changed at each cycle's
// decode: a click on one answers it, as a double-click on its decode does.

import { useMemo, useRef, useState, useSyncExternalStore } from 'react';
import type { FtState } from '../engine/decoders/ft';
import type { FtLike } from '../engine/decoders/host';
import { SIGNAL_HZ } from '../engine/ftclear';
import * as ftcalls from '../engine/ftcalls';
import * as ftfilter from '../engine/ftfilter';
import { modsOf } from '../engine/ftseq';
import { useStation } from '../engine/station';
import * as D from '../engine/decoders/spec';
import { grabbed } from '../engine/digi';
import type { FtQso } from '../engine/ftqso';
import { ftLines, TOP_HZ } from '../engine/ftwf';
import { useLut } from './Colours';
import { useWaterfall } from './wfcanvas';

const HEIGHT = 96;
const TICKS = [500, 1000, 1500, 2000, 2500, 3000];

type Target = 'rx' | 'tx' | 'both';
const noSub = () => () => {};
const noState = (): FtState | null => null;

/** The calls shown on the decoder windows' waterfalls (switched in any of them). */
export function useCallsShown(where: ftcalls.Where): boolean {
  return useSyncExternalStore(ftcalls.onShown, () => ftcalls.shownOn(where));
}

export function FtWaterfall({ rx, inst, q, mode, tap }: { rx: number; inst: FtLike | undefined; q: FtQso; mode: D.FtMode; /** For a finger: what a tap sets (a drag from by a marker moves that one), and no calls over it (too small to touch). */ tap?: 'rx' | 'tx' }) {
  const lines = useMemo(() => () => ftLines(D.PERIOD_MS[mode]), [mode]);
  const { wrapRef, cvRef, width } = useWaterfall(inst, lines, HEIGHT, useLut());
  const st = useSyncExternalStore(inst?.subscribe ?? noSub, inst?.get ?? noState);
  const shown = useCallsShown('wf') && !tap;
  const flt = useSyncExternalStore(ftfilter.onFilter, () => ftfilter.filterOf(rx));
  const me = useStation().call;
  // (the last cycle's: laid out again only when a cycle is decoded, or the width changes)
  const labels = useMemo(() => {
    if (!shown || !st || width <= 0) return [];
    const cycle = ftcalls.lastCycle(st.decodes, st.last?.periodMs);
    const calls = ftfilter.callsPassing(ftcalls.callsOf(rx, cycle, me, Date.now(), Infinity), flt);
    return ftcalls.layoutSlot(calls, (c) => (c.decode.freq / TOP_HZ) * width, (c) => ftcalls.labelWidth(c.call), 1, ftcalls.LAYERS, width);
  }, [shown, flt, st?.decodes, st?.last?.periodMs, width, rx, me]);
  const [hover, setHover] = useState<number | null>(null);
  const drag = useRef<{ target: Target; grab: number } | null>(null);
  const touch = useRef<{ x: number; on: 'rx' | 'tx' | null; moved: boolean } | null>(null);

  const s = q.seq;
  const bw = SIGNAL_HZ[mode];
  const hzAt = (clientX: number) => {
    const r = wrapRef.current!.getBoundingClientRect();
    return Math.max(0, Math.min(TOP_HZ, ((clientX - r.left) / r.width) * TOP_HZ));
  };
  const setTo = (t: Target, hz: number) => {
    const f = Math.round(Math.max(100, Math.min(3200, hz)));
    if (t !== 'rx') q.setTxFreq(f);
    if (t !== 'tx') q.act((x) => (x.rxFreq = f));
  };
  const pct = (hz: number) => `${(hz / TOP_HZ) * 100}%`;
  const marker = (hz: number, cls: string, label: string) => (
    <div className={`ftwf-mark ${cls}`} style={{ left: pct(hz), width: `max(2px, ${pct(bw)})` }} title={`${label} ${hz} Hz`} />
  );

  return (
    <div
      className="ftwf"
      ref={wrapRef}
      title="Click: Rx frequency · Shift+click: Tx · Ctrl+click: both · drag a marker to move it"
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        const hz = hzAt(e.clientX);
        if (tap) {
          const w = wrapRef.current!.getBoundingClientRect();
          const px = (f: number) => ((f + bw / 2) / TOP_HZ) * w.width;
          touch.current = { x: e.clientX, on: grabbed(e.clientX - w.left, px(s.rxFreq), px(s.txFreq)), moved: false };
          e.currentTarget.setPointerCapture(e.pointerId);
          return;
        }
        let target: Target;
        let grab = 0;
        if (e.ctrlKey || e.metaKey) target = 'both';
        else if (e.shiftKey) target = 'tx';
        else if (hz >= s.txFreq - 4 && hz <= s.txFreq + bw + 4) {
          // (on the Tx marker: it moves with the pointer, held where it was grabbed)
          target = 'tx';
          grab = hz - s.txFreq;
        } else if (hz >= s.rxFreq - 4 && hz <= s.rxFreq + bw + 4) {
          target = 'rx';
          grab = hz - s.rxFreq;
        } else target = 'rx';
        drag.current = { target, grab };
        e.currentTarget.setPointerCapture(e.pointerId);
        setTo(target, hz - grab);
      }}
      onPointerMove={(e) => {
        const hz = hzAt(e.clientX);
        const t = touch.current;
        if (t && !t.moved && Math.abs(e.clientX - t.x) > 6) {
          t.moved = true;
          const target = t.on ?? tap!;
          drag.current = { target, grab: t.on ? hzAt(t.x) - (t.on === 'tx' ? s.txFreq : s.rxFreq) : bw / 2 };
        }
        if (!tap || t?.moved) setHover(Math.round(hz));
        const d = drag.current;
        if (d) setTo(d.target, hz - d.grab);
      }}
      onPointerUp={(e) => {
        if (tap && touch.current && !touch.current.moved) setTo(tap, hzAt(e.clientX) - bw / 2);
        drag.current = touch.current = null;
        if (tap) setHover(null);
      }}
      onPointerCancel={() => (drag.current = touch.current = null)}
      onPointerLeave={() => setHover(null)}
    >
      <div className="ftwf-scale">
        {TICKS.map((t) => (
          <span key={t} style={{ left: pct(t) }}>
            {t}
          </span>
        ))}
        {hover !== null && (
          <span className="ftwf-hover" style={{ left: pct(hover) }}>
            {hover}
          </span>
        )}
      </div>
      <div className="ftwf-body">
        <canvas ref={cvRef} />
        {marker(s.rxFreq, 'ftwf-rx', 'Rx')}
        {q.lowestTx > 100 && <div className="ftwf-fox" style={{ width: pct(q.lowestTx) }} />}
        {marker(s.txFreq, 'ftwf-tx', 'Tx')}
        {labels.map((p) => (
          <button
            key={`${p.c.call}|${p.c.decode.id}`}
            type="button"
            className={`ftwf-call ftwf-call-${p.c.kind}`}
            style={{ left: p.x, top: p.y, width: p.w, height: p.h }}
            title={`${p.c.decode.message} · ${p.c.snr} dB · ${Math.round(p.c.decode.freq)} Hz. Click: answer (Shift: Tx frequency too, Ctrl: both, Alt: without Enable Tx)`}
            onPointerDown={(e) => e.stopPropagation()}
            onClick={(e) => void q.doubleClick(p.c.decode, modsOf(e))}
          >
            {p.c.call}
          </button>
        ))}
      </div>
    </div>
  );
}
