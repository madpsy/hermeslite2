// Choosing what a control does: the catalogue's entries for its kind (engine/catalogue.ts), searched by what's typed
// and grouped by category, then how it drives the entry (its mapping: adjust, set, press, toggle, hold, step, set
// to, cycle, and their figures). The same for the keyboard, MIDI, the HID knobs, the E-Coder, the RC-28 and the TM-2.

import { useEffect, useRef, useState } from 'react';
import * as Cat from '../engine/catalogue';
import { type Bound, type Kind, type Mapping } from '../engine/catalogue';
import { choicesOf } from './ctltargets';

export function TargetPicker({ kind, value, onChange, none, label }: { kind: Kind; value: Bound | null; onChange: (b: Bound | null) => void; none?: string; label: string }) {
  const [open, setOpen] = useState(false);
  const [q, setQ] = useState('');
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const away = (e: PointerEvent) => !box.current?.contains(e.target as Node) && setOpen(false);
    window.addEventListener('pointerdown', away);
    return () => window.removeEventListener('pointerdown', away);
  }, [open]);
  const list = Cat.search(Cat.fnsFor(kind), q);
  const cats = Cat.CATEGORIES.filter((c) => list.some((f) => f.cat === c));
  const pick = (fn: string | null) => {
    onChange(fn === null ? null : value?.fn === fn ? value : Cat.bound(fn, kind));
    setOpen(false);
    setQ('');
  };
  const now = value ? Cat.boundLabel(value) : (none ?? 'Nothing');
  return (
    <div className="tpick" ref={box}>
      <button className="btn tpick-now" aria-haspopup="listbox" aria-expanded={open} aria-label={`${label}: ${now}`} onClick={() => setOpen(!open)}>
        {now} ▾
      </button>
      {open && (
        <div className="tpick-pop">
          <input
            autoFocus
            type="search"
            placeholder="Search…"
            value={q}
            aria-label={`${label}: search`}
            onChange={(e) => setQ(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Escape') {
                e.stopPropagation();
                setOpen(false);
              } else if (e.key === 'Enter' && list.length) pick(list[0]!.id);
            }}
          />
          <ul role="listbox" aria-label={label}>
            {none !== undefined && !q && (
              <li role="option" aria-selected={value === null} className={value === null ? 'on' : ''} onClick={() => pick(null)}>
                {none}
              </li>
            )}
            {cats.map((c) => (
              <li key={c} role="presentation">
                <span className="tpick-cat">{c}</span>
                <ul role="group" aria-label={c}>
                  {list
                    .filter((f) => f.cat === c)
                    .map((f) => {
                      const on = value?.fn === f.id;
                      return (
                        <li key={f.id} role="option" aria-selected={on} className={on ? 'on' : ''} onClick={() => pick(f.id)}>
                          {f.label}
                          {f.tx ? <span className="tpick-tx"> · transmits</span> : null}
                        </li>
                      );
                    })}
                </ul>
              </li>
            ))}
            {!list.length && <li className="dim">Nothing matches</li>}
          </ul>
        </div>
      )}
    </div>
  );
}

const MAP_NAME: Record<Cat.MapKind, string> = {
  adjust: 'Adjust',
  set: 'Set across a range',
  press: 'Press',
  toggle: 'Toggle',
  hold: 'While held',
  step: 'Step by',
  setTo: 'Set to',
  cycle: 'Cycle',
};

/** A binding's mapping and its figures (nothing to show for an entry with one plain form). */
export function MappingEditor({ kind, value, onChange }: { kind: Kind; value: Bound; onChange: (b: Bound) => void }) {
  const f = Cat.fnOf(value.fn);
  if (!f) return null;
  const kinds = Cat.mappingsFor(f, kind);
  const m = value.map;
  const put = (p: Partial<Mapping>) => onChange({ fn: value.fn, map: Cat.cleanMapping(f, kind, { ...m, ...p })! });
  const choose = (mk: Cat.MapKind) => {
    const d = Cat.defaultMapping(f, kind)!;
    const base: Mapping =
      mk === d.m ? d : mk === 'step' ? { m: 'step', by: f.param?.list || f.choices ? 1 : f.param?.step || 1000 } : mk === 'setTo' ? { m: 'setTo', v: f.choices ? (choicesOf(f.id)[0]?.v ?? '') : f.param ? f.param.min : 'on' } : ({ m: mk } as Mapping);
    onChange({ fn: value.fn, map: base });
  };
  const num = (v: number | undefined, set: (n: number | undefined) => void, title: string, ph?: string) => (
    <input type="number" className="numin" value={v ?? ''} placeholder={ph} title={title} aria-label={title} onChange={(e) => set(e.target.value === '' ? undefined : Number(e.target.value))} />
  );
  const unit = f.param?.unit ?? '';
  const choices = f.choices ? choicesOf(f.id) : [];
  return (
    <span className="mapedit">
      {kinds.length > 1 && (
        <select value={m.m} aria-label={`${f.label}: how`} onChange={(e) => choose(e.target.value as Cat.MapKind)}>
          {kinds.map((k) => (
            <option key={k} value={k}>
              {MAP_NAME[k]}
            </option>
          ))}
        </select>
      )}
      {m.m === 'adjust' && f.param && (
        <>
          {num(m.step, (step) => put({ step } as never), `A detent (${unit || 'units'}${f.param.step === 0 ? '; empty: the receiver’s step' : ''})`, f.param.step === 0 ? 'step' : String(f.param.list ? 1 : f.param.step))}
          {!f.param.list && num(m.fine, (fine) => put({ fine } as never), `Fine (${unit || 'units'} a detent, while fine is on)`, String(f.param.fine ?? (f.param.step > 0 ? f.param.step / 5 : 1)))}
          <select value={m.accel ?? 'off'} aria-label="Acceleration" title="A fast turn goes further" onChange={(e) => put({ accel: e.target.value as Cat.Accel } as never)}>
            <option value="off">No acceleration</option>
            <option value="low">Acceleration: low</option>
            <option value="high">Acceleration: high</option>
          </select>
        </>
      )}
      {m.m === 'set' && f.param && (
        <>
          {num(m.min, (min) => put({ min } as never), `From (${unit})`, String(f.param.min))}
          {num(m.max, (max) => put({ max } as never), `To (${unit})`, String(f.param.max))}
          {!f.param.list && (
            <select value={m.curve ?? (f.param.log ? 'log' : 'lin')} aria-label="Curve" onChange={(e) => put({ curve: e.target.value as Cat.Curve } as never)}>
              <option value="lin">Linear</option>
              <option value="log">Log</option>
            </select>
          )}
          <label title="Soft takeover: the fader does nothing until it reaches the value now, so the value never jumps">
            <input type="checkbox" checked={!!m.takeover} onChange={(e) => put({ takeover: e.target.checked } as never)} /> Pick up
          </label>
        </>
      )}
      {m.m === 'step' && (
        <>
          {num(m.by, (by) => put({ by: by ?? 1 } as never), `By (${f.param && !f.param.list ? unit : 'entries'}; negative: down)`)}
          <label title="A pad's velocity scales the step (harder: further)">
            <input type="checkbox" checked={!!m.velocity} onChange={(e) => put({ velocity: e.target.checked } as never)} /> Velocity
          </label>
        </>
      )}
      {m.m === 'setTo' && (
        <>
          {f.choices ? (
            <select value={String(m.v)} aria-label="Set to" onChange={(e) => put({ v: e.target.value } as never)}>
              {choices.map((c) => (
                <option key={c.v} value={c.v}>
                  {c.label}
                </option>
              ))}
              {!choices.some((c) => c.v === String(m.v)) && <option value={String(m.v)}>{String(m.v)}</option>}
            </select>
          ) : f.param ? (
            num(typeof m.v === 'number' ? m.v : undefined, (v) => put({ v: v ?? f.param!.min } as never), `Value (${unit})`)
          ) : (
            <select value={m.v === 'off' ? 'off' : 'on'} aria-label="Set to" onChange={(e) => put({ v: e.target.value } as never)}>
              <option value="on">On</option>
              <option value="off">Off</option>
            </select>
          )}
          <label title="Only while held: back to what it was when let go">
            <input type="checkbox" checked={!!m.hold} onChange={(e) => put({ hold: e.target.checked } as never)} /> While held
          </label>
        </>
      )}
      {m.m === 'cycle' && choices.length > 2 && (
        <span className="mapedit-list" role="group" aria-label="Cycle through">
          {choices.map((c) => {
            const on = !m.list?.length || m.list.includes(c.v);
            return (
              <label key={c.v}>
                <input
                  type="checkbox"
                  checked={on}
                  onChange={(e) => {
                    const cur = m.list?.length ? m.list : choices.map((x) => x.v);
                    const next = e.target.checked ? choices.map((x) => x.v).filter((v) => cur.includes(v) || v === c.v) : cur.filter((v) => v !== c.v);
                    put({ list: next.length === choices.length ? [] : next } as never);
                  }}
                />
                {c.label}
              </label>
            );
          })}
        </span>
      )}
    </span>
  );
}

/** The two together: what, then how. */
export function BindingEditor({ kind, value, onChange, none, label }: { kind: Kind; value: Bound | null; onChange: (b: Bound | null) => void; none?: string; label: string }) {
  return (
    <span className="bindedit">
      <TargetPicker kind={kind} value={value} onChange={onChange} none={none} label={label} />
      {value && <MappingEditor kind={kind} value={value} onChange={onChange} />}
    </span>
  );
}
