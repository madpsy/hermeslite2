// The FT window's small waterfall (0–3200 Hz of the decoder's audio, newest at the top, a rule where each period
// starts) with the Rx (green) and Tx (red) frequencies marked as WSJT-X marks them: from the frequency up by the
// signal's width. Click: Rx there; Shift+click: Tx; Ctrl/Cmd+click: both; drag a marker to move it.

import { useMemo, useRef, useState } from 'react';
import type { FtInstance } from '../engine/decoders/ft';
import * as D from '../engine/decoders/spec';
import type { FtQso } from '../engine/ftqso';
import { FtWfLines, TOP_HZ } from '../engine/ftwf';
import { palette } from '../engine/palette';
import { useWaterfall } from './wfcanvas';

const HEIGHT = 96;
/** The signal's width, Hz (8 tones of 6.25 Hz; 4 of 20.8). */
const WIDTH_HZ: Record<D.FtMode, number> = { ft8: 50, ft4: 83.3 };
const TICKS = [500, 1000, 1500, 2000, 2500, 3000];
const LUT = palette('inferno');

type Target = 'rx' | 'tx' | 'both';

export function FtWaterfall({ inst, q, mode }: { inst: FtInstance | undefined; q: FtQso; mode: D.FtMode }) {
  const lines = useMemo(() => () => new FtWfLines(D.PERIOD_MS[mode]), [mode]);
  const { wrapRef, cvRef } = useWaterfall(inst, lines, HEIGHT, LUT);
  const [hover, setHover] = useState<number | null>(null);
  const drag = useRef<{ target: Target; grab: number } | null>(null);

  const s = q.seq;
  const bw = WIDTH_HZ[mode];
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
    <div className={`ftwf-mark ${cls}`} style={{ left: pct(hz), width: pct(bw) }} title={`${label} ${hz} Hz`} />
  );

  return (
    <div
      className="ftwf"
      ref={wrapRef}
      title="Click: Rx frequency · Shift+click: Tx · Ctrl+click: both · drag a marker to move it"
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        const hz = hzAt(e.clientX);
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
        setHover(Math.round(hz));
        const d = drag.current;
        if (d) setTo(d.target, hz - d.grab);
      }}
      onPointerUp={() => (drag.current = null)}
      onPointerCancel={() => (drag.current = null)}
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
        {marker(s.txFreq, 'ftwf-tx', 'Tx')}
      </div>
    </div>
  );
}
