// Choosing what a control does: the catalogue's entries for its kind (engine/controllers.ts targetsFor), searched by
// what's typed and grouped by category. The same picker for MIDI, the HID knobs and the E-Coder.

import { useEffect, useRef, useState } from 'react';
import * as C from '../engine/controllers';

export function TargetPicker({ kind, value, onChange, none, label }: { kind: C.Kind; value: C.Target | null; onChange: (t: C.Target | null) => void; none?: string; label: string }) {
  const [open, setOpen] = useState(false);
  const [q, setQ] = useState('');
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const away = (e: PointerEvent) => !box.current?.contains(e.target as Node) && setOpen(false);
    window.addEventListener('pointerdown', away);
    return () => window.removeEventListener('pointerdown', away);
  }, [open]);
  const list = C.search(C.targetsFor(kind), q);
  const cats = [...new Set(list.map((e) => e.category))];
  const pick = (t: C.Target | null) => {
    onChange(t);
    setOpen(false);
    setQ('');
  };
  return (
    <div className="tpick" ref={box}>
      <button className="btn tpick-now" aria-haspopup="listbox" aria-expanded={open} aria-label={`${label}: ${value ? C.targetLabel(value) : (none ?? 'nothing')}`} onClick={() => setOpen(!open)}>
        {value ? C.targetLabel(value) : (none ?? 'Nothing')} ▾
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
              } else if (e.key === 'Enter' && list.length) pick(list[0]!.target);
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
                    .filter((e) => e.category === c)
                    .map((e) => {
                      const on = !!value && C.sameTarget(e.target, value);
                      return (
                        <li key={C.targetKey(e.target)} role="option" aria-selected={on} className={on ? 'on' : ''} onClick={() => pick(e.target)}>
                          {e.label}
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
