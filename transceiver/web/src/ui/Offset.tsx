import { useEffect, useRef, useState } from 'react';
import * as vfo from '../engine/vfo';

/** RIT or XIT: on/off, − and + (10 Hz; shift 100, alt 1), the wheel or the arrow keys over the value, typing a
 * value (click it), and clear. Adjusting it switches it on. */
export function OffsetControl({
  label,
  on,
  hz,
  onChange,
  title,
  disabled,
}: {
  label: string;
  on: boolean;
  hz: number;
  onChange: (on: boolean, hz: number) => void;
  title: string;
  disabled?: boolean;
}) {
  const [edit, setEdit] = useState<string | null>(null);
  const valRef = useRef<HTMLSpanElement>(null);
  const acc = useRef(0);
  // The value: the latest local change until the server's echo has had time to catch up (fast wheel turns, key
  // repeat and quick clicks each build on the one before).
  const pending = useRef(new vfo.Pending<number>());
  const [, redraw] = useState(0);
  const shown = pending.current.get(hz, performance.now());
  const put = (on2: boolean, v: number) => {
    pending.current.set(v, performance.now());
    redraw((n) => n + 1);
    onChange(on2, v);
  };
  const size = (e: { shiftKey: boolean; altKey: boolean }) => (e.shiftKey ? 'coarse' : e.altKey ? 'fine' : 'normal');
  const step = (dir: number, s: 'fine' | 'normal' | 'coarse' = 'normal') => put(true, vfo.stepOffset(pending.current.get(hz, performance.now()), dir, s));
  useEffect(() => {
    const el = valRef.current;
    if (!el) return;
    const wheel = (e: WheelEvent) => {
      if (disabled) return;
      e.preventDefault();
      acc.current += e.deltaMode === 1 ? Math.sign(e.deltaY) * 50 : e.deltaY;
      while (Math.abs(acc.current) >= 50) {
        const dir = acc.current < 0 ? 1 : -1;
        acc.current += dir * 50;
        step(dir, size(e));
      }
    };
    el.addEventListener('wheel', wheel, { passive: false });
    return () => el.removeEventListener('wheel', wheel);
  });
  const commit = () => {
    const v = edit === null ? null : vfo.parseOffset(edit);
    setEdit(null);
    if (v !== null) put(true, v);
  };
  return (
    <span className={`offset ${on ? 'on' : ''}`} role="group" aria-label={label}>
      <button className={`btn ${on ? 'on' : ''}`} aria-pressed={on} disabled={disabled} title={title} onClick={() => onChange(!on, hz)}>
        {label}
      </button>
      <button className="btn offset-step" aria-label={`${label} down`} disabled={disabled} title="Down 10 Hz (shift: 100, alt: 1)" onClick={(e) => step(-1, size(e))}>
        −
      </button>
      {edit !== null ? (
        <input
          className="offset-edit"
          autoFocus
          value={edit}
          aria-label={`${label}, Hz`}
          onChange={(e) => setEdit(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => {
            if (e.key === 'Enter') commit();
            else if (e.key === 'Escape') setEdit(null);
          }}
        />
      ) : (
        <span
          ref={valRef}
          className={`offset-v st-v ${on ? '' : 'dim'}`}
          role="spinbutton"
          tabIndex={disabled ? -1 : 0}
          aria-label={`${label}, Hz`}
          aria-valuenow={shown}
          aria-valuemin={-vfo.OFFSET_MAX}
          aria-valuemax={vfo.OFFSET_MAX}
          aria-valuetext={`${vfo.fmtOffset(shown)} hertz${on ? '' : ', off'}`}
          title="Wheel or arrow keys to adjust (shift: 100 Hz, alt: 1 Hz); click to type; Delete clears"
          onClick={() => !disabled && setEdit(String(shown))}
          onKeyDown={(e) => {
            if (disabled) return;
            if (e.key === 'ArrowUp' || e.key === 'ArrowRight') step(1, size(e));
            else if (e.key === 'ArrowDown' || e.key === 'ArrowLeft') step(-1, size(e));
            else if (e.key === 'Delete' || e.key === 'Backspace' || e.key === '0') put(on, 0);
            else if (e.key === 'Enter') setEdit(String(shown));
            else return;
            e.preventDefault();
          }}
        >
          {vfo.fmtOffset(shown)}
        </span>
      )}
      <button className="btn offset-step" aria-label={`${label} up`} disabled={disabled} title="Up 10 Hz (shift: 100, alt: 1)" onClick={(e) => step(1, size(e))}>
        +
      </button>
      <button className="btn offset-clr" aria-label={`Clear ${label}`} disabled={disabled || shown === 0} title={`${label} to zero`} onClick={() => put(on, 0)}>
        0
      </button>
    </span>
  );
}
