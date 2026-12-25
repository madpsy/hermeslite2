import { useState } from 'react';
import { notify } from '../store';
/** A labelled slider with its value. */
export function Num({
  label,
  value,
  min,
  max,
  step,
  unit,
  onChange,
  title,
  disabled,
}: {
  label: string;
  value: number;
  min: number;
  max: number;
  step: number;
  unit: string;
  onChange: (v: number) => void;
  title?: string;
  disabled?: boolean;
}) {
  return (
    <label className="txn" title={title}>
      <span className="st-l">{label}</span>
      <input type="range" min={min} max={max} step={step} value={value} disabled={disabled} onChange={(e) => onChange(Number(e.target.value))} />
      <span className="st-v">
        {value.toFixed(step < 1 ? 1 : 0)} {unit}
      </span>
    </label>
  );
}

/** What a typed number box holds: the value if `text` is a whole number in range (to use at once), else null (still
 * being typed: "2" on the way to "25" with a minimum of 5). */
export function typedNumber(text: string, min: number, max: number): number | null {
  if (!/^\s*-?\d+\s*$/.test(text)) return null;
  const v = Number(text);
  return v >= min && v <= max ? v : null;
}

/** The value a box settles on when left: in range, or the last good one if nothing usable was typed. */
export function settledNumber(text: string, min: number, max: number, last: number): number {
  const v = Number(text);
  return text.trim() === '' || !Number.isFinite(v) ? last : Math.min(max, Math.max(min, Math.round(v)));
}

/** A whole-number box: what's typed is used as soon as it's a value in range, and kept as typed until then (never
 * clamped under the cursor); leaving it (or Enter) settles it in range. */
export function NumberBox({
  value,
  min,
  max,
  step = 1,
  onChange,
  className,
  disabled,
  title,
  label,
}: {
  value: number;
  min: number;
  max: number;
  step?: number;
  onChange: (v: number) => void;
  className?: string;
  disabled?: boolean;
  title?: string;
  label?: string;
}) {
  const [text, setText] = useState<string | null>(null);
  const settle = () => {
    if (text === null) return;
    const v = settledNumber(text, min, max, value);
    setText(null);
    if (v !== value) onChange(v);
  };
  return (
    <input
      className={className}
      type="number"
      inputMode="numeric"
      min={min}
      max={max}
      step={step}
      value={text ?? value}
      disabled={disabled}
      title={title}
      aria-label={label}
      onChange={(e) => {
        setText(e.target.value);
        const v = typedNumber(e.target.value, min, max);
        if (v !== null && v !== value) onChange(v);
      }}
      onBlur={settle}
      onKeyDown={(e) => {
        if (e.key === 'Enter') settle();
      }}
    />
  );
}

/** A button that stays pressed. */
/** An on/off button. `blocked`: why it can't be turned on now (shown dimmed; a press says why rather than doing
 * nothing; turning it off always works). */
export function Toggle({ on, label, onChange, title, blocked }: { on: boolean; label: string; onChange: (v: boolean) => void; title?: string; blocked?: string }) {
  const stop = !!blocked && !on;
  return (
    <button
      className={`btn ${on ? 'on' : ''} ${stop ? 'blocked' : ''}`}
      aria-pressed={on}
      aria-disabled={stop || undefined}
      title={stop ? blocked : title}
      onClick={() => (stop ? notify(blocked!) : onChange(!on))}
    >
      {label}
    </button>
  );
}
