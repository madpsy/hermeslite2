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
