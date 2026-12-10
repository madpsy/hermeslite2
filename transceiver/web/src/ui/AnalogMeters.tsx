// The analog meter styles: a needle S-meter and a cross-needle power/SWR meter. The needles move by CSS transitions
// (a meter movement's ballistics); the faces are drawn once from engine/analog.ts.

import { useMemo } from 'react';
import * as A from '../engine/analog';
import { niceStep } from '../engine/meters';

const pts = (p: A.Pt[]) => p.map((q) => `${q.x.toFixed(1)},${q.y.toFixed(1)}`).join(' ');

/** An arc of radius `r` about `c` from `d0`° to `d1`° as a polyline. */
function arc(c: A.Pt, r: number, d0: number, d1: number, n = 32): A.Pt[] {
  return Array.from({ length: n + 1 }, (_, i) => A.along(c, d0 + ((d1 - d0) * i) / n, r));
}

/** S-units on the needle scale: S1–S9 every 6 dB, then +20, +40, +60. */
const S_TICKS: { db: number; label: string; major: boolean }[] = [
  ...[1, 2, 3, 4, 5, 6, 7, 8, 9].map((s) => ({ db: s * 6, label: s % 2 ? String(s) : '', major: s % 2 === 1 })),
  ...[10, 20, 30, 40, 50, 60].map((o) => ({ db: 54 + o, label: o % 20 === 0 ? `+${o}` : '', major: o % 20 === 0 })),
];

/** The S-meter as a needle: S0–S9 white, S9 to +60 red; the S reading and dBm under it. */
export function SMeterAnalog({ frac, label, dbm }: { frac: number; label: string; dbm: string }) {
  const face = useMemo(() => {
    const p = A.sPivot;
    const r = A.SM.R;
    const s9 = 54 / 114;
    return (
      <>
        <polyline className="am-scale" points={pts(arc(p, r, A.sAngle(0), A.sAngle(s9)))} />
        <polyline className="am-scale over" points={pts(arc(p, r, A.sAngle(s9), A.sAngle(1)))} />
        {S_TICKS.map((t) => {
          const f = t.db / 114;
          const a = A.sAngle(f);
          const o = A.along(p, a, r);
          const i = A.along(p, a, r + (t.major ? 7 : 4));
          const l = A.along(p, a, r + 15);
          return (
            <g key={t.db} className={t.db > 54 ? 'over' : ''}>
              <line className="am-tick" x1={o.x} y1={o.y} x2={i.x} y2={i.y} />
              {t.label && (
                <text className="am-num" x={l.x} y={l.y} textAnchor="middle" dominantBaseline="middle">
                  {t.label}
                </text>
              )}
            </g>
          );
        })}
        <text className="am-unit" x={A.SM.W / 2 - 46} y={A.SM.H - 8} textAnchor="middle">
          S
        </text>
      </>
    );
  }, []);
  const rot = 90 - A.sAngle(frac);
  return (
    <svg className="am am-s" viewBox={`0 0 ${A.SM.W} ${A.SM.H}`} aria-hidden>
      {face}
      <g className="am-needle" style={{ transform: `rotate(${rot}deg)`, transformOrigin: `${A.sPivot.x}px ${A.sPivot.y}px` }}>
        <line x1={A.sPivot.x} y1={A.sPivot.y - 40} x2={A.sPivot.x} y2={A.sPivot.y - A.SM.R - 10} />
      </g>
      <text className="am-read" x={A.SM.W / 2} y={A.SM.H - 6} textAnchor="middle">
        {label}
      </text>
      <text className="am-read dim" x={A.SM.W / 2 + 62} y={A.SM.H - 6} textAnchor="middle">
        {dbm}
      </text>
    </svg>
  );
}

const fmt = (w: number) => (w >= 10 ? w.toFixed(0) : +w.toFixed(2) + '');

/** Forward and reflected power on two needles; their crossing reads the SWR on the curves (1.5, 2, 3). The forward
 * scale is `full` W, the reflected a quarter of it. */
export function CrossNeedle({ fwd, rev, full, ticks, keyed }: { fwd: number; rev: number; full: number; ticks: number[]; keyed: boolean }) {
  const revFull = full / A.CN.REV;
  const face = useMemo(() => {
    const R = A.CN.R;
    const rstep = niceStep(revFull / 3);
    const rticks: number[] = [];
    for (let t = 0; t <= revFull + 1e-9; t += rstep) rticks.push(+t.toFixed(6));
    const scale = (pivot: A.Pt, angle: (f: number) => number, vals: number[], fs: number, inward: number) => (
      <>
        <polyline className="am-scale" points={pts(arc(pivot, R, angle(0), angle(1)))} />
        {vals.map((v) => {
          const a = angle(A.deflection(v, fs));
          const o = A.along(pivot, a, R);
          const i = A.along(pivot, a, R + (inward > 0 ? 5 : -5));
          const l = A.along(pivot, a, R + inward);
          return (
            <g key={v}>
              <line className="am-tick" x1={o.x} y1={o.y} x2={i.x} y2={i.y} />
              <text className="am-num" x={l.x} y={l.y} textAnchor="middle" dominantBaseline="middle">
                {fmt(v)}
              </text>
            </g>
          );
        })}
      </>
    );
    const curves: [number, string][] = [
      [1.5, ''],
      [2, 'warn'],
      [3, 'alarm'],
    ];
    return (
      <>
        {scale(A.leftPivot, A.fwdAngle, ticks, full, 12)}
        {scale(A.rightPivot, A.revAngle, rticks, revFull, -10)}
        {curves.map(([s, c]) => {
          const p = A.swrCurve(s);
          const end = p.at(-1);
          return (
            <g key={s} className={`am-swr ${c}`}>
              <polyline points={pts(p)} />
              {end && (
                <text className="am-num" x={end.x - 4} y={end.y + 1} textAnchor="end" dominantBaseline="middle">
                  {s}
                </text>
              )}
            </g>
          );
        })}
        {/* (each needle reads on the scale across from its pivot) */}
        <text className="am-unit" x={6} y={12}>
          REF W
        </text>
        <text className="am-unit" x={A.CN.W - 6} y={12} textAnchor="end">
          FWD W
        </text>
        <text className="am-unit" x={A.CN.W - 6} y={A.CN.H - 6} textAnchor="end">
          SWR
        </text>
      </>
    );
  }, [full, revFull, ticks]);
  const ff = keyed ? A.deflection(fwd, full) : 0;
  const fr = keyed ? A.deflection(rev, revFull) : 0;
  const len = A.CN.R + 8;
  return (
    <svg className={`am am-cn ${keyed ? 'live' : ''}`} viewBox={`0 0 ${A.CN.W} ${A.CN.H}`} aria-hidden>
      {face}
      <g className="am-needle" style={{ transform: `rotate(${-A.fwdAngle(ff)}deg)`, transformOrigin: `${A.leftPivot.x}px ${A.leftPivot.y}px` }}>
        <line x1={A.leftPivot.x} y1={A.leftPivot.y} x2={A.leftPivot.x + len} y2={A.leftPivot.y} />
      </g>
      <g className="am-needle rev" style={{ transform: `rotate(${-A.revAngle(fr)}deg)`, transformOrigin: `${A.rightPivot.x}px ${A.rightPivot.y}px` }}>
        <line x1={A.rightPivot.x} y1={A.rightPivot.y} x2={A.rightPivot.x + len} y2={A.rightPivot.y} />
      </g>
    </svg>
  );
}
