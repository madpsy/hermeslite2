// A dropdown of checkboxes to choose any number from (countries, continents): a search box, the chosen ones in a
// section at the top, the rest below. Closes on Escape or a click outside (in its own window's document).

import { useEffect, useMemo, useRef, useState } from 'react';

export interface PickItem {
  key: string;
  label: string;
  /** A flag (or any short mark) before the label. */
  flag?: string;
  /** What the search also matches (a prefix...). */
  match?: string;
}

export function MultiPick({ label, items, chosen, onChange, title, empty }: { label: string; items: PickItem[]; chosen: string[]; onChange: (keys: string[]) => void; title?: string; empty?: string }) {
  const [open, setOpen] = useState(false);
  const [search, setSearch] = useState('');
  const boxRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const doc = boxRef.current?.ownerDocument;
    if (!doc) return;
    const down = (e: PointerEvent) => {
      if (!boxRef.current?.contains(e.target as Node)) setOpen(false);
    };
    const key = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.stopPropagation();
        setOpen(false);
      }
    };
    doc.addEventListener('pointerdown', down, true);
    doc.addEventListener('keydown', key, true);
    return () => {
      doc.removeEventListener('pointerdown', down, true);
      doc.removeEventListener('keydown', key, true);
    };
  }, [open]);

  const byKey = useMemo(() => new Map(items.map((i) => [i.key, i])), [items]);
  const picked = chosen.map((k) => byKey.get(k) ?? { key: k, label: k });
  const q = search.trim().toLowerCase();
  const rest = items.filter((i) => !chosen.includes(i.key) && (!q || `${i.label} ${i.match ?? ''} ${i.key}`.toLowerCase().includes(q)));
  const toggle = (k: string) => onChange(chosen.includes(k) ? chosen.filter((x) => x !== k) : [...chosen, k]);
  const one = picked.length === 1 ? picked[0]! : null;
  const row = (i: PickItem, on: boolean) => (
    <label key={i.key} className="mpick-item">
      <input type="checkbox" checked={on} onChange={() => toggle(i.key)} />
      {i.flag ? <span className="flag">{i.flag}</span> : null}
      <span>{i.label}</span>
    </label>
  );

  return (
    <div className="mpick" ref={boxRef}>
      <button type="button" className={`btn mpick-btn ${chosen.length ? 'on' : ''}`} title={title} aria-expanded={open} onClick={() => setOpen(!open)}>
        {one ? (
          <>
            {one.flag ? <span className="flag">{one.flag}</span> : null}
            {one.label}
          </>
        ) : chosen.length ? (
          `${label}: ${chosen.length}`
        ) : (
          label
        )}
        <span className="mpick-caret">▾</span>
      </button>
      {open && (
        <div className="mpick-pop" role="dialog" aria-label={label}>
          <div className="mpick-top">
            <input type="search" autoFocus placeholder="Search…" aria-label={`Search ${label}`} value={search} onChange={(e) => setSearch(e.target.value)} />
            {chosen.length > 0 && (
              <button type="button" className="btn" onClick={() => onChange([])}>
                Clear
              </button>
            )}
          </div>
          <div className="mpick-list">
            {picked.length > 0 && (
              <>
                <div className="mpick-h">Selected</div>
                {picked.map((i) => row(i, true))}
                <div className="mpick-rule" />
              </>
            )}
            {rest.map((i) => row(i, false))}
            {!items.length && <div className="mpick-none">{empty ?? 'None'}</div>}
            {items.length > 0 && !rest.length && q && <div className="mpick-none">No match</div>}
          </div>
        </div>
      )}
    </div>
  );
}
