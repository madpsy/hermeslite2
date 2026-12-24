// The log list's filters: a button that opens the builder (a field picked, its values clicked, the list following at
// once), each condition a chip that opens it again or takes it off, and those kept by name.

import { useEffect, useMemo, useRef, useState } from 'react';
import * as F from '../engine/logfilter';
import * as LB from '../engine/logbook';
import * as LF from '../engine/logfields';
import * as S from '../engine/logstats';
import * as P from '../engine/prefs';
import * as cty from '../engine/cty';
import * as U from '../engine/uploads';
import { ADIF_NAMES } from './adifnames';
import { useBump } from './LogCharts';

export function FilterBar({ book, conds, onChange }: { book: LB.Book; conds: F.Cond[]; onChange: (c: F.Cond[]) => void }) {
  const [open, setOpen] = useState<string | null>(null);
  const button = useRef<HTMLButtonElement>(null);
  const close = () => {
    setOpen(null);
    button.current?.focus();
  };
  const chips = F.chips(conds);
  return (
    <div className="log-filter">
      <button ref={button} type="button" className={`btn ${open !== null ? 'on' : ''}`} aria-expanded={open !== null} title="Show only some QSOs: by band, date, country, confirmed or not…" onClick={() => setOpen(open === null ? '' : null)}>
        Filter…
      </button>
      {chips.map((c) => (
        <span key={c.key} className="log-chip">
          <button type="button" title="Change this" onClick={() => setOpen(c.editor)}>
            {c.text}
          </button>
          <button type="button" className="log-chip-x" aria-label={`Remove: ${c.text}`} title="Take it off" onClick={() => onChange(F.without(conds, c.conds))}>
            ×
          </button>
        </span>
      ))}
      {chips.length > 1 && (
        <button type="button" className="btn log-chips-clear" onClick={() => onChange([])}>
          Clear all
        </button>
      )}
      {open !== null && <Builder book={book} conds={conds} onChange={onChange} at={open} onClose={close} />}
    </div>
  );
}

function Builder({ book, conds, onChange, at, onClose }: { book: LB.Book; conds: F.Cond[]; onChange: (c: F.Cond[]) => void; at: string; onClose: () => void }) {
  const [field, setField] = useState(at || 'band');
  const [saved, setSaved] = useState(() => P.get('logFilters'));
  const [name, setName] = useState('');
  const box = useRef<HTMLDivElement>(null);
  const closeRef = useRef(onClose);
  closeRef.current = onClose;
  useEffect(() => setField(at || 'band'), [at]);
  useEffect(() => {
    const doc = box.current?.ownerDocument;
    if (!doc) return;
    box.current?.focus();
    const down = (e: PointerEvent) => {
      if (!box.current?.parentElement?.contains(e.target as Node)) closeRef.current();
    };
    const key = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      e.stopPropagation();
      closeRef.current();
    };
    doc.addEventListener('pointerdown', down, true);
    doc.addEventListener('keydown', key, true);
    return () => {
      doc.removeEventListener('pointerdown', down, true);
      doc.removeEventListener('keydown', key, true);
    };
  }, []);
  const putSaved = (s: F.Saved[]) => (P.put('logFilters', s), setSaved(s));
  const known = saved.find((s) => F.same(s.conds, conds));
  const keep = () => {
    if (!name.trim()) return;
    putSaved(F.keep(saved, name, conds));
    setName('');
  };
  return (
    <div className="log-filter-pop" role="dialog" aria-label="Filter the log" tabIndex={-1} ref={box}>
      {saved.length > 0 && (
        <div className="log-filter-saved" role="group" aria-label="Kept filters">
          <span className="st-l">Kept</span>
          {saved.map((s) => (
            <span key={s.name} className={`log-chip ${known === s ? 'on' : ''}`}>
              <button type="button" title={F.inWords(s.conds)} onClick={() => onChange(s.conds)}>
                {s.name}
              </button>
              <button type="button" className="log-chip-x" aria-label={`Forget ${s.name}`} title="Forget this filter" onClick={() => putSaved(saved.filter((x) => x !== s))}>
                ×
              </button>
            </span>
          ))}
        </div>
      )}
      <div className="log-filter-fields" role="tablist" aria-label="Filter by">
        {F.FIELDS.map((f) => (
          <button key={f.id} type="button" role="tab" aria-selected={field === f.id} title={f.title} className={`btn ${field === f.id ? 'on' : ''}`} onClick={() => setField(f.id)}>
            {f.label}
            {conds.some((c) => F.editorOf(c) === f.id) && <span aria-label="(set)"> •</span>}
          </button>
        ))}
      </div>
      <div className="log-filter-edit" role="tabpanel">
        <Editor key={field} field={field} book={book} conds={conds} onChange={onChange} />
      </div>
      <div className="log-filter-foot">
        {conds.length > 0 && !known && (
          <label className="log-filter-keep">
            <span className="st-l">Keep it as</span>
            <input value={name} size={16} maxLength={40} placeholder="a name" onChange={(e) => setName(e.target.value)} onKeyDown={(e) => e.key === 'Enter' && keep()} />
            <button type="button" className="btn" disabled={!name.trim()} onClick={keep}>
              Keep
            </button>
          </label>
        )}
        {known && <span className="dim">Kept as {known.name}</span>}
        <button type="button" className="btn primary" onClick={onClose}>
          Done
        </button>
      </div>
    </div>
  );
}

/** Is, or is not. */
function IsNot({ c, onOp, words = ['is', 'is not'] }: { c: F.Cond | undefined; onOp: (op: 'is' | 'not') => void; words?: [string, string] | string[] }) {
  const not = c?.op === 'not';
  return (
    <div className="seg" role="radiogroup" aria-label="Is or is not">
      <button type="button" role="radio" aria-checked={!not} className={`btn ${not ? '' : 'on'}`} onClick={() => onOp('is')}>
        {words[0]}
      </button>
      <button type="button" role="radio" aria-checked={not} className={`btn ${not ? 'on' : ''}`} onClick={() => onOp('not')}>
        {words[1]}
      </button>
    </div>
  );
}

function Editor({ field, book, conds, onChange }: { field: string; book: LB.Book; conds: F.Cond[]; onChange: (c: F.Cond[]) => void }) {
  const idx = LB.useLog((s) => s.lookup.idx);
  const ctyN = useBump(cty.onReady);
  // (is or is not, picked before any value is)
  const mine = conds.filter((c) => c.field === field);
  const [op, setOp] = useState<'is' | 'not'>(mine[0]?.op === 'not' ? 'not' : 'is');
  const c = mine[0];
  const put = (next: F.Cond[]) => onChange(F.withField(conds, field, next));
  const isNot = (words?: string[]) => (
    <IsNot
      c={c ?? { field, op, value: '' }}
      words={words}
      onOp={(o) => {
        setOp(o);
        if (c) put([{ ...c, op: o }]);
      }}
    />
  );
  const picks = (items: { id: string; label: string; title?: string }[], cls = '') => (
    <div className={`log-picks ${cls}`} role="group">
      {items.map((i) => {
        const on = F.valuesOf(c).includes(i.id);
        return (
          <button key={i.id} type="button" className={`btn ${on ? 'on' : ''}`} aria-pressed={on} title={i.title} onClick={() => put(F.toggled(c ?? { field, op, value: '' }, field, i.id))}>
            {i.label}
          </button>
        );
      })}
    </div>
  );
  // (the other loggers this logbook sends to)
  const [loggers, setLoggers] = useState<string[]>([]);
  useEffect(() => {
    if (field !== 'uploaded') return;
    let live = true;
    U.load(book.id).then(
      (v) => live && setLoggers(U.LOGGERS.filter((l) => v.services[l.key]?.config.enabled).map((l) => l.key)),
      () => {},
    );
    return () => void (live = false);
  }, [field, book.id]);
  // (the bands and modes this logbook has, the usual ones first where it has none)
  const has = useMemo(() => {
    const at = idx.book.map((b, i) => (b === book.id ? i : -1)).filter((i) => i >= 0);
    const band = new Set(at.map((i) => (idx.band[i] ?? '').toLowerCase()).filter(Boolean));
    const mode = new Set(at.map((i) => idx.mode[i] ?? '').filter(Boolean));
    const calls = new Set(at.map((i) => idx.call[i] ?? ''));
    return { band: [...band].sort((a, b) => S.bandRank(a) - S.bandRank(b)), mode: [...mode].sort(), calls };
  }, [idx, book.id]);

  switch (field) {
    case 'band':
      return (
        <>
          {isNot()}
          {picks((has.band.length ? has.band : ['80m', '40m', '20m', '15m', '10m']).map((b) => ({ id: b, label: b })))}
        </>
      );
    case 'mode':
      return (
        <>
          {isNot()}
          {picks(F.KINDS.filter((k) => k.id !== 'CW'))}
          {picks((has.mode.length ? has.mode : ['CW', 'SSB', 'FT8']).map((m) => ({ id: m.toUpperCase(), label: m })))}
        </>
      );
    case 'cont':
      return (
        <>
          {isNot()}
          {picks(F.CONT_LIST)}
        </>
      );
    case 'cq':
    case 'itu':
      return (
        <>
          {isNot()}
          {picks(
            Array.from({ length: field === 'cq' ? 40 : 90 }, (_, i) => ({ id: String(i + 1), label: String(i + 1) })),
            'zones',
          )}
        </>
      );
    case 'confirmed':
      return (
        <>
          {isNot(['Confirmed', 'Not confirmed'])}
          {picks(F.CONFIRMED_BY)}
        </>
      );
    case 'uploaded':
      return (
        <>
          {isNot(['Sent to', 'Not sent to'])}
          {picks([...F.UPLOADED_TO, ...F.LOGGED_TO.filter((l) => loggers.includes(l.id) || F.valuesOf(c).includes(l.id))])}
        </>
      );
    case 'country':
      return <Countries calls={has.calls} ready={ctyN} c={c} op={op} isNot={isNot()} put={put} />;
    case 'date':
      return <Dates conds={mine} put={put} />;
    case 'call':
      return (
        <TextCond
          c={c}
          field="call"
          upper
          ops={[
            ['has', 'has'],
            ['is', 'is'],
            ['not', 'is not'],
          ]}
          hint="Several with commas; * for any letters (K1*)"
          put={put}
        />
      );
    case 'grid':
      return (
        <TextCond
          c={c}
          field="grid"
          upper
          ops={[
            ['is', 'in'],
            ['not', 'not in'],
            ['filled', 'has one'],
            ['empty', 'has none'],
          ]}
          hint="IO, IO75 or IO75tv; several with commas"
          put={put}
        />
      );
    case 'comment':
      return (
        <TextCond
          c={c}
          field="comment"
          ops={[
            ['has', 'has'],
            ['not', 'has not'],
            ['filled', 'has any'],
            ['empty', 'has none'],
          ]}
          hint="Words in the comment or the notes"
          put={put}
        />
      );
    default:
      return <Other conds={conds} onChange={onChange} />;
  }
}

/** A condition that's typed: how it's compared, and the words; in force as they're typed. */
function TextCond({ c, field, ops, hint, upper, put }: { c: F.Cond | undefined; field: string; ops: [F.Op, string][]; hint: string; upper?: boolean; put: (c: F.Cond[]) => void }) {
  const [text, setText] = useState(c?.value ?? '');
  const [op, setOp] = useState<F.Op>(c?.op ?? ops[0]![0]);
  const bare = op === 'empty' || op === 'filled';
  const go = (o: F.Op, t: string) => put(o === 'empty' || o === 'filled' ? [{ field, op: o, value: '' }] : t.trim() ? [{ field, op: o, value: t.trim() }] : []);
  return (
    <>
      <div className="seg" role="radiogroup" aria-label="Compared how">
        {ops.map(([o, label]) => (
          <button key={o} type="button" role="radio" aria-checked={op === o} className={`btn ${op === o ? 'on' : ''}`} onClick={() => (setOp(o), go(o, text))}>
            {label}
          </button>
        ))}
      </div>
      {!bare && (
        <label className="log-filter-text">
          <input
            autoFocus
            value={text}
            size={24}
            spellCheck={false}
            autoComplete="off"
            aria-label="What"
            onChange={(e) => {
              const v = upper ? e.target.value.toUpperCase() : e.target.value;
              setText(v);
              go(op, v);
            }}
          />
          <span className="dim">{hint}</span>
        </label>
      )}
    </>
  );
}

function Dates({ conds, put }: { conds: F.Cond[]; put: (c: F.Cond[]) => void }) {
  const from = conds.find((c) => c.op === 'from')?.value ?? '';
  const to = conds.find((c) => c.op === 'to')?.value ?? '';
  return (
    <>
      <div className="log-picks">
        {F.spans(Date.now()).map((s) => {
          const on = s.from === from && s.to === to;
          return (
            <button key={s.label} type="button" className={`btn ${on ? 'on' : ''}`} aria-pressed={on} onClick={() => put(on ? [] : F.dateConds(s.from, s.to))}>
              {s.label}
            </button>
          );
        })}
      </div>
      <div className="log-filter-text">
        <label>
          <span className="st-l">From</span> <input type="date" value={from} max={to || undefined} onChange={(e) => put(F.dateConds(e.target.value, to))} />
        </label>
        <label>
          <span className="st-l">To</span> <input type="date" value={to} min={from || undefined} onChange={(e) => put(F.dateConds(from, e.target.value))} />
        </label>
        <span className="dim">UTC</span>
      </div>
    </>
  );
}

/** The countries this logbook has worked (cty.dat's names, as the server counts them), found by typing. */
function Countries({ calls, ready, c, op, isNot, put }: { calls: Set<string>; ready: number; c: F.Cond | undefined; op: 'is' | 'not'; isNot: React.ReactNode; put: (c: F.Cond[]) => void }) {
  const [search, setSearch] = useState('');
  const worked = useMemo(() => {
    const m = new Map<string, string>();
    for (const call of calls) {
      const e = cty.lookup(call);
      if (e) m.set(S.dxccOf(e.name), S.dxccOf(e.name) === e.name ? e.iso2 : (m.get(S.dxccOf(e.name)) ?? ''));
    }
    return [...m].map(([name, iso2]) => ({ name, iso2 })).sort((a, b) => a.name.localeCompare(b.name));
  }, [calls, ready]);
  const on = F.valuesOf(c);
  const q = search.trim().toLowerCase();
  const shown = [...on.filter((n) => !worked.some((w) => w.name === n)).map((name) => ({ name, iso2: '' })), ...worked].filter((w) => on.includes(w.name) || !q || w.name.toLowerCase().includes(q));
  return (
    <>
      <div className="log-filter-text">
        {isNot}
        <input type="search" value={search} autoFocus placeholder="Find a country…" aria-label="Find a country" onChange={(e) => setSearch(e.target.value)} />
      </div>
      <div className="log-picks tall">
        {shown.map((w) => (
          <button key={w.name} type="button" className={`btn ${on.includes(w.name) ? 'on' : ''}`} aria-pressed={on.includes(w.name)} onClick={() => put(F.toggled(c ?? { field: 'country', op, value: '' }, 'country', w.name))}>
            {cty.flag(w.iso2)} {w.name}
          </button>
        ))}
        {!shown.length && <span className="dim">{worked.length ? 'None worked with that in its name' : 'No country worked yet'}</span>}
      </div>
    </>
  );
}

/** Any ADIF field: each condition on one a row, and one more. */
function Other({ conds, onChange }: { conds: F.Cond[]; onChange: (c: F.Cond[]) => void }) {
  const [name, setName] = useState('');
  const [op, setOp] = useState<F.Op>('has');
  const [value, setValue] = useState('');
  const field = name.trim().toUpperCase().replace(/\s+/g, '_');
  const bare = op === 'empty' || op === 'filled';
  const ok = /^[A-Z0-9_]{1,64}$/.test(field) && (bare || !!value.trim());
  const add = () => {
    if (!ok) return;
    onChange([...conds, { field, op, value: bare ? '' : value.trim() }]);
    setName('');
    setValue('');
  };
  const mine = F.chips(conds).filter((c) => c.editor === 'other');
  return (
    <>
      {mine.length > 0 && <div className="dim">{mine.map((c) => c.text).join(' · ')}</div>}
      <div className="log-filter-text" onKeyDown={(e) => e.key === 'Enter' && (e.preventDefault(), add())}>
        <input value={name} autoFocus size={14} placeholder="Field, as TX_PWR" list="log-filter-names" aria-label="ADIF field" spellCheck={false} onChange={(e) => setName(e.target.value.toUpperCase())} />
        <datalist id="log-filter-names">
          {ADIF_NAMES.map((n) => (
            <option key={n} value={n} />
          ))}
        </datalist>
        <select value={op} aria-label="Compared how" onChange={(e) => setOp(e.target.value as F.Op)}>
          <option value="has">has</option>
          <option value="is">is</option>
          <option value="not">is not</option>
          <option value="from">is at least</option>
          <option value="to">is at most</option>
          <option value="filled">is filled in</option>
          <option value="empty">is empty</option>
        </select>
        {!bare && <input value={value} size={14} aria-label="Value" placeholder="value" onChange={(e) => setValue(e.target.value)} />}
        <button type="button" className="btn" disabled={!ok} onClick={add}>
          Add
        </button>
      </div>
    </>
  );
}
