// A barrel: a scale under a fixed line, turned by a thumb (engine/drum.ts). A notch is a step.

import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import * as D from '../engine/drum';

/** A press that moved less than this is a tap, px. */
const TAP = 6;

export interface Tick {
  text?: string;
  major: boolean;
}

export function Barrel({
  label,
  now,
  text,
  notch = 44,
  side = 9,
  tick,
  step,
  free,
  onTap,
  className = '',
  children,
  behind,
}: {
  label: string;
  now: number;
  text: string;
  notch?: number;
  /** Notches drawn each side of the line. */
  side?: number;
  /** The scale `i` notches from the line (null: past its end). */
  tick: (i: number) => Tick | null;
  /** Turned `n` notches: whether it moved (false: at its end). */
  step: (n: number) => boolean;
  /** Whether it may be turned (if not, says so). */
  free?: () => boolean;
  /** Tapped, not turned: on what. */
  onTap?: (on: Element) => void;
  className?: string;
  /** Turning with the scale. */
  children?: ReactNode;
  /** Behind it, still. */
  behind?: ReactNode;
}) {
  const [off, setOff] = useState(0);
  const st = useRef({ off: 0, speed: 0, at: 0, raf: 0, drag: null as { id: number; x: number; from: number; far: boolean; on: Element } | null, pts: [] as D.Point[] });
  const turn = useRef(step);
  turn.current = step;

  const move = useCallback(
    (dx: number) => {
      const s = st.current;
      const n = D.notches(s.off + dx, notch);
      s.off = n.off;
      // (its end, or locked meanwhile: it stops there)
      if (n.steps && !turn.current(n.steps)) s.off = s.speed = 0;
      setOff(s.off);
    },
    [notch],
  );
  const stop = useCallback(() => {
    cancelAnimationFrame(st.current.raf);
    st.current.raf = 0;
    st.current.speed = 0;
  }, []);
  useEffect(() => stop, [stop]);
  const spin = () => {
    const s = st.current;
    s.at = performance.now();
    const frame = (t: number) => {
      const dt = (t - s.at) / 1000;
      s.at = t;
      if (s.speed) {
        const f = D.run(s.speed, dt);
        s.speed = f.speed;
        move(f.dx);
      } else setOff((s.off = D.rest(s.off, dt)));
      s.raf = s.speed || s.off ? requestAnimationFrame(frame) : 0;
    };
    s.raf = requestAnimationFrame(frame);
  };
  const lift = (e: React.PointerEvent, thrown: boolean) => {
    const s = st.current;
    const d = s.drag;
    if (d?.id !== e.pointerId) return;
    s.drag = null;
    if (thrown && !d.far) onTap?.(d.on);
    s.speed = thrown && d.far ? D.throwSpeed(s.pts, e.timeStamp) : 0;
    s.pts = [];
    if (s.speed || s.off) spin();
  };

  return (
    <div
      className={`drum ${className}`}
      role="slider"
      tabIndex={0}
      aria-label={label}
      aria-valuenow={now}
      aria-valuetext={text}
      onPointerDown={(e) => {
        const s = st.current;
        stop();
        if (free && !free()) return;
        s.drag = { id: e.pointerId, x: e.clientX, from: e.clientX, far: false, on: e.target as Element };
        s.pts = [{ x: e.clientX, t: e.timeStamp }];
        e.currentTarget.setPointerCapture(e.pointerId);
      }}
      onPointerMove={(e) => {
        const s = st.current;
        const d = s.drag;
        if (d?.id !== e.pointerId) return;
        const dx = e.clientX - d.x;
        d.x = e.clientX;
        if (Math.abs(e.clientX - d.from) >= TAP) d.far = true;
        s.pts = [...s.pts.slice(-11), { x: e.clientX, t: e.timeStamp }];
        move(dx);
      }}
      onPointerUp={(e) => lift(e, true)}
      onPointerCancel={(e) => lift(e, false)}
      onKeyDown={(e) => {
        const n = e.key === 'ArrowRight' || e.key === 'ArrowUp' ? 1 : e.key === 'ArrowLeft' || e.key === 'ArrowDown' ? -1 : 0;
        if (!n) return;
        e.preventDefault();
        e.stopPropagation();
        turn.current(n);
      }}
    >
      {behind}
      <div className="drum-strip" style={{ transform: `translateX(${off}px)` }} aria-hidden="true">
        {Array.from({ length: 2 * side + 1 }, (_, k) => {
          const i = k - side;
          const t = tick(i);
          return (
            t && (
              <span key={i} className={t.major ? 'major' : ''} style={{ transform: `translateX(${i * notch}px)` }}>
                {t.text && i !== 0 && <b>{t.text}</b>}
              </span>
            )
          );
        })}
        {children}
      </div>
      <i className="drum-line" aria-hidden="true" />
    </div>
  );
}
