// The bookmarks: their panel (search, groups, the next up or down the band, a click to tune, one press to add the
// receiver as it is), what they put in the pane's right-click menu, and their dialogs: all of them in a table, one
// in full, a file coming in. What they do is in bmctl.ts.

import { memo, useEffect, useId, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useStore } from '../store';
import * as B from '../engine/bookmarks';
import * as P from '../engine/prefs';
import * as T from '../engine/tuning';
import { at as bandAt } from '../engine/bandplan';
import { NbKind, RxAgc } from '../wire/gen/control_pb';
import * as bm from './bmctl';
import { useBm } from './bmctl';
import { addPart, type MenuAt } from './PanMenu';
import { AGCS, DEFAULT_WIDTH, passbandFor } from './Receiver';
import { downloadText } from './Transcripts';

const colourOf = (b: Pick<B.Draft, 'colour'>) => b.colour || B.DEFAULT_COLOUR;
const modeText = (b: B.Draft) => [b.mode, B.widthText(b)].filter(Boolean).join(' ');

const Flag = ({ colour }: { colour: string }) => (
  <svg className="bm-flag" viewBox="0 0 10 14" width="10" height="14" aria-hidden>
    <path d="M1 0h8v13L5 9.5 1 13z" fill={colour} />
  </svg>
);

// ---- the pane's menu

export function MenuHead({ at, close }: { at: MenuAt; close: () => void }) {
  const mark = at.marks[0];
  const full = useStore((s) => s.access) === 'full';
  const b = useBm((s) => (mark ? s.list.find((x) => x.id === mark.id) : undefined));
  // (what's there as it was opened: a spot that goes meanwhile doesn't change it under the operator's hands)
  const [draft] = useState(() => (mark ? null : bm.draftHere(at)));
  const [name, setName] = useState(draft?.name ?? '');
  // (deleted on another page while its menu is open: nothing left to offer)
  useEffect(() => {
    if (mark && !b) close();
  });
  if (b)
    return (
      <div className="bm-menu-head">
        <Flag colour={colourOf(b)} /> <b>{b.name}</b>
        <span className="dim">
          {B.fmt(b.hz)} {modeText(b)}
        </span>
      </div>
    );
  if (!draft) return null;
  if (!full)
    return (
      <div className="bm-menu-head">
        <b>{B.fmt(draft.hz)}</b>
        <span className="dim">Sign in to bookmark it.</span>
      </div>
    );
  const now = { ...draft, name: name.trim() || draft.name };
  return (
    <form
      className="bm-menu-new"
      onSubmit={(e) => {
        e.preventDefault();
        close();
        void bm.add(now);
      }}
    >
      <label htmlFor="bm-new-name">
        Bookmark <b>{B.fmt(draft.hz)}</b>
      </label>
      <span className="bm-menu-row">
        <input id="bm-new-name" value={name} maxLength={B.MAX_NAME} placeholder={draft.name} aria-label="Its name" autoComplete="off" onChange={(e) => setName(e.target.value)} />
        <button type="submit" className="btn primary" title="Save it (Enter)">
          Save
        </button>
      </span>
      <span className="bm-menu-row">
        <span className="dim">{modeText(draft)}</span>
        <button
          type="button"
          className="bm-more"
          title="All it can hold: a group, a colour, notes, AGC, squelch, split…"
          onClick={() => {
            close();
            bm.edit(now, at.doc);
          }}
        >
          More options…
        </button>
      </span>
    </form>
  );
}

addPart({
  id: 'bookmarks',
  order: 10,
  Head: MenuHead,
  entries: ({ marks, rx, doc }) => {
    const [b, ...others] = marks.map((m) => useBm.getState().list.find((x) => x.id === m.id)).filter((x) => x !== undefined);
    if (!b) return [];
    const change = [
      { id: 'edit', label: 'Edit…', run: () => bm.edit(b.id, doc) },
      { id: 'dup', label: 'Duplicate…', run: () => bm.duplicate(b, doc) },
      { id: 'hide', label: 'Hide from the spectrum', title: 'It stays in the Bookmarks panel', run: () => void bm.hide([b.id]) },
      { id: 'delete', label: 'Delete', danger: true, run: () => void bm.remove([b.id]) },
    ];
    return [
      { id: 'tune', label: 'Tune to it', run: () => void bm.recall(b, rx) },
      ...(useStore.getState().access === 'full' ? change : []),
      ...others.slice(0, 6).map((o) => ({ id: `also${o.id}`, label: `Tune to ${o.name}`, title: bm.titleOf(o), run: () => void bm.recall(o, rx) })),
    ];
  },
});

// ---- the panel

/** The selected receiver's frequency on the air (0: no receiver) and mode, followed. */
function useHere(): { rx: number | null; hz: number; mode: string } {
  const rx = useStore((s) => (s.selectedRx !== null && s.receivers[s.selectedRx] ? s.selectedRx : null));
  const dial = useStore((s) => (rx === null ? 0n : (s.receivers[rx]?.params?.freqMhz ?? 0n)));
  const mode = useStore((s) => (rx === null ? '' : B.modeName(s.receivers[rx]?.params?.mode)));
  // (the transverter in use moves it too)
  useStore((s) => s.xvtr);
  void dial;
  return { rx, hz: rx === null ? 0 : Math.round(bm.rfOf(rx)), mode };
}

const Row = memo(function Row({ b, here, full }: { b: B.Bookmark; here: boolean; full: boolean }) {
  return (
    <li className={`bm-row ${here ? 'on' : ''}`}>
      <button className="bm-go" title={bm.titleOf(b)} aria-current={here || undefined} onClick={() => bm.recall(b)}>
        <Flag colour={colourOf(b)} />
        <span className="bm-name">{b.name}</span>
        <span className="bm-hz">{B.fmt(b.hz)}</span>
        <span className="bm-mode">{modeText(b)}</span>
      </button>
      {full && (
        <button className="bm-edit" title={`Edit ${b.name}`} aria-label={`Edit ${b.name}`} onClick={() => bm.edit(b.id)}>
          ✎
        </button>
      )}
    </li>
  );
});

export function BookmarksPanel() {
  const { list, denied, version, show, hidden } = useBm();
  const full = useStore((s) => s.access) === 'full';
  const plan = useStore((s) => s.bandPlan);
  const here = useHere();
  const [query, setQuery] = useState('');
  const [group, setGroup] = useState<string | null>(null);
  const [band, setBand] = useState(false);
  const [marking, setMarking] = useState(false);
  const [sort, setSort] = useState(() => P.get('bmSort'));
  const groups = useMemo(() => B.groupsOf(list), [list]);
  // (its group gone, renamed or emptied: all of them)
  const g = group !== null && groups.some((x) => x.name === group) ? group : null;
  const b = here.hz ? bandAt(plan, here.hz).band : null;
  const [lo, hi] = band && b ? [b.lo, b.hi] : [0, Infinity];
  const listed = useMemo(() => B.sorted(list, sort).filter((x) => (g === null || x.group === g) && x.hz >= lo && x.hz <= hi && B.matches(x, query)), [list, sort, g, lo, hi, query]);
  const grouped = groups.some((x) => x.name);
  // (a handful are found at a glance: the room is the list's)
  const many = list.length > 8 || !!query;
  const narrowed = g !== null || (band && !!b) || !!query.trim();
  return (
    <section className="bm-panel" aria-label="Bookmarks">
      <div className="bm-top">
        {full && (
          <button className="btn primary bm-add" disabled={here.rx === null} title="Save this receiver’s frequency, mode and filter (Shift+B); or right-click the spectrum" onClick={() => void bm.addHere()}>
            + Bookmark {here.rx === null ? 'this' : B.fmt(here.hz)}
          </button>
        )}
        <span className="bm-top-r">
          {list.length > 0 && (
            <>
              <button className="btn" disabled={!listed.length} aria-label="Previous bookmark" title="The next bookmark down in frequency, of those listed" onClick={() => bm.step(-1, listed)}>
                ▼
              </button>
              <button className="btn" disabled={!listed.length} aria-label="Next bookmark" title="The next bookmark up in frequency, of those listed" onClick={() => bm.step(1, listed)}>
                ▲
              </button>
            </>
          )}
          <button className="btn" title="All of them in a table: change several at once, groups, import and export" onClick={() => useBm.setState({ managing: true })}>
            Manage…
          </button>
        </span>
      </div>
      {denied && !version ? (
        <p className="bm-none">
          The bookmarks can’t be read: {denied}.{' '}
          <button className="btn" onClick={() => void bm.refresh()}>
            Try again
          </button>
        </p>
      ) : !list.length ? (
        <Empty full={full} />
      ) : (
        <>
          <div className="bm-find">
            {many && <input type="search" value={query} placeholder="Search" aria-label="Search the bookmarks" onChange={(e) => setQuery(e.target.value)} />}
            {grouped && (
              <select value={g === null ? '*' : `g${g}`} aria-label="Group" title="The group listed" onChange={(e) => setGroup(e.target.value === '*' ? null : e.target.value.slice(1))}>
                <option value="*">All groups</option>
                {groups.map((x) => (
                  <option key={x.name} value={`g${x.name}`}>
                    {x.name || 'No group'} ({x.count})
                  </option>
                ))}
              </select>
            )}
            {many && (
              <select
                value={sort}
                aria-label="Order"
                title="The list’s order"
                onChange={(e) => {
                  const v = e.target.value as B.SortBy;
                  P.put('bmSort', v);
                  setSort(v);
                }}
              >
                <option value="freq">By frequency</option>
                <option value="name">By name</option>
                <option value="recent">Last used first</option>
              </select>
            )}
            {b && (
              <button className={`btn ${band ? 'on' : ''}`} aria-pressed={band} title={`Only those on ${/^\d+$/.test(b.name) ? `${b.name} m` : b.name}, the band the receiver is on`} onClick={() => setBand(!band)}>
                This band
              </button>
            )}
            <button className={`btn ${marking ? 'on' : ''}`} aria-expanded={marking} title="Which are marked on the spectrum" onClick={() => setMarking(!marking)}>
              Markers{show ? '' : ' off'}
            </button>
          </div>
          {marking && (
            <div className="bm-marking">
              <label>
                <input type="checkbox" checked={show} onChange={(e) => bm.setShow(e.target.checked)} /> Mark bookmarks on the spectrum
              </label>
              {grouped &&
                groups.map((x) => (
                  <label key={x.name} className="bm-sub">
                    <input type="checkbox" disabled={!show} checked={!hidden.includes(x.name)} onChange={(e) => bm.hideGroup(x.name, !e.target.checked)} /> {x.name || 'No group'}
                  </label>
                ))}
            </div>
          )}
          {listed.length ? (
            <ul className="bm-list">
              {listed.map((x) => (
                <Row key={x.id} b={x} here={Math.abs(x.hz - here.hz) < 1 && (!x.mode || x.mode === here.mode)} full={full} />
              ))}
            </ul>
          ) : (
            <p className="bm-none">
              None match.{' '}
              {narrowed && (
                <button
                  className="btn"
                  onClick={() => {
                    setQuery('');
                    setGroup(null);
                    setBand(false);
                  }}
                >
                  Show all {list.length}
                </button>
              )}
            </p>
          )}
        </>
      )}
    </section>
  );
}

function Empty({ full }: { full: boolean }) {
  return (
    <p className="bm-none">
      No bookmarks yet.{' '}
      {full ? 'To make one, tune to it, then right-click the spectrum (on a touch screen, hold a finger on it) and Save, or press the button above. Right-click a spot to keep that.' : 'Those made on this server show here; sign in to make one.'}
    </p>
  );
}

// ---- the dialogs

export function BookmarkDialogs() {
  const managing = useBm((s) => s.managing);
  const editing = useBm((s) => s.editing);
  return (
    <>
      {managing && <Manager />}
      {editing && createPortal(<Editor key={String(editing.id)} e={editing} />, (editing.doc ?? document).body)}
    </>
  );
}

/** Esc closes it, unless another is over it (`on` false). */
function useEsc(ref: { current: HTMLElement | null }, on: boolean, close: () => void): void {
  const f = useRef(close);
  f.current = close;
  useEffect(() => {
    if (!on) return;
    const doc = ref.current?.ownerDocument ?? document;
    const esc = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      e.stopPropagation();
      f.current();
    };
    doc.addEventListener('keydown', esc);
    return () => doc.removeEventListener('keydown', esc);
  }, [on, ref]);
}

const stamp = () => new Date().toISOString().slice(0, 10);

function Manager() {
  const list = useBm((s) => s.list);
  const editing = useBm((s) => s.editing);
  const full = useStore((s) => s.access) === 'full';
  const here = useHere();
  const [query, setQuery] = useState('');
  const [group, setGroup] = useState<string | null>(null);
  const [order, setOrder] = useState<B.SortBy>('freq');
  const [picked, setPicked] = useState<ReadonlySet<number>>(new Set());
  const [moving, setMoving] = useState('');
  const [renaming, setRenaming] = useState<string | null>(null);
  const [file, setFile] = useState<{ name: string; text: string } | null>(null);
  const [exporting, setExporting] = useState(false);
  const chooser = useRef<HTMLInputElement>(null);
  const box = useRef<HTMLElement>(null);
  const groups = useMemo(() => B.groupsOf(list), [list]);
  const g = group !== null && groups.some((x) => x.name === group) ? group : null;
  const listed = useMemo(() => B.sorted(list, order).filter((b) => (g === null || b.group === g) && B.matches(b, query)), [list, order, g, query]);
  // (only what's listed is acted on: nothing out of sight is deleted)
  const ids = useMemo(() => listed.filter((b) => picked.has(b.id)).map((b) => b.id), [listed, picked]);
  const close = () => useBm.setState({ managing: false });
  useEsc(box, !editing && !file, close);
  const pick = (id: number, on: boolean) => setPicked((s) => new Set(on ? [...s, id] : [...s].filter((x) => x !== id)));
  const out = (kind: 'json' | 'csv') => {
    setExporting(false);
    const what = ids.length ? listed.filter((b) => ids.includes(b.id)) : listed;
    downloadText(box.current, `bookmarks-${stamp()}.${kind}`, kind === 'json' ? B.toJson(what, new Date().toISOString()) : B.toCsv(what));
  };
  const read = async (f: File) => setFile({ name: f.name, text: await f.text() });
  const rename = async (e: { preventDefault: () => void }) => {
    e.preventDefault();
    const to = (renaming ?? '').trim();
    if (g && to && to !== g && !(await bm.regroup(g, to))) return;
    setRenaming(null);
    if (to) setGroup(to);
  };
  const head = (by: B.SortBy, name: string) => (
    <th aria-sort={order === by ? 'ascending' : undefined}>
      <button className={order === by ? 'on' : ''} title="Order by this" onClick={() => setOrder(by)}>
        {name}
      </button>
    </th>
  );
  const what = ids.length ? `${ids.length} selected` : g !== null || query.trim() ? `these ${listed.length}` : `all ${list.length}`;
  return createPortal(
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && close()}>
      <section
        ref={box}
        className="picker bm"
        role="dialog"
        aria-label="Bookmarks"
        onDragOver={(e) => full && e.preventDefault()}
        onDrop={(e) => {
          e.preventDefault();
          const f = e.dataTransfer.files[0];
          if (f && full) void read(f);
        }}
      >
        <header>
          <h2>Bookmarks</h2>
          {full && (
            <>
              <button className="btn" title="A new one, as the selected receiver is now" onClick={() => bm.edit(here.rx === null ? B.blank() : bm.draftAt(here.rx, here.hz))}>
                New…
              </button>
              <button className="btn" title="From a file: this program’s own (JSON or CSV), or a CSV list with frequencies (and names and modes) from another" onClick={() => chooser.current?.click()}>
                Import…
              </button>
            </>
          )}
          {list.length > 0 && (
            <span className="bm-export">
              <button className="btn" aria-expanded={exporting} title={`Save ${what} to a file`} onClick={() => setExporting(!exporting)}>
                Export…
              </button>
              {exporting && (
                <span className="bm-pop">
                  <span className="dim">Save {what} as:</span>
                  <button className="btn" title="Everything, to import here or on another server" onClick={() => out('json')}>
                    JSON (hl2trx)
                  </button>
                  <button className="btn" title="For a spreadsheet, or another program" onClick={() => out('csv')}>
                    CSV
                  </button>
                </span>
              )}
            </span>
          )}
          <button className="btn" aria-label="Close" onClick={close}>
            ✕
          </button>
          <input
            ref={chooser}
            type="file"
            accept=".json,.csv,.tsv,.txt,application/json,text/csv,text/plain"
            hidden
            onChange={(e) => {
              const f = e.target.files?.[0];
              e.target.value = '';
              if (f) void read(f);
            }}
          />
        </header>
        {!list.length ? (
          <div className="bm-body">
            <Empty full={full} />
          </div>
        ) : (
          <>
            <div className="bm-find">
              <input type="search" autoFocus={!here.rx} value={query} placeholder="Search" aria-label="Search the bookmarks" onChange={(e) => setQuery(e.target.value)} />
              <span className="bm-groups" role="radiogroup" aria-label="Group">
                {(groups.some((x) => x.name) ? [{ name: null, count: list.length }, ...groups] : []).map((x) => (
                  <button key={x.name ?? '*'} role="radio" aria-checked={g === x.name} className={`btn ${g === x.name ? 'on' : ''}`} onClick={() => (setGroup(x.name), setRenaming(null))}>
                    {x.name === null ? 'All' : x.name || 'No group'} <span className="dim">{x.count}</span>
                  </button>
                ))}
              </span>
              {full && g && (
                <span className="bm-group-tools">
                  {renaming === null ? (
                    <>
                      <button className="btn" onClick={() => setRenaming(g)}>
                        Rename group…
                      </button>
                      <button className="btn" title={`The group goes; its ${groups.find((x) => x.name === g)?.count ?? ''} bookmarks stay, in no group`} onClick={() => void bm.regroup(g, '')}>
                        Remove group
                      </button>
                    </>
                  ) : (
                    <form onSubmit={(e) => void rename(e)}>
                      <input autoFocus value={renaming} maxLength={B.MAX_GROUP} aria-label="The group’s new name" onFocus={(e) => e.target.select()} onChange={(e) => setRenaming(e.target.value)} />
                      <button className="btn primary" disabled={!renaming.trim()}>
                        {groups.some((x) => x.name !== g && x.name.toLowerCase() === renaming.trim().toLowerCase()) ? 'Join the two' : 'Rename'}
                      </button>
                      <button type="button" className="btn" onClick={() => setRenaming(null)}>
                        Cancel
                      </button>
                    </form>
                  )}
                </span>
              )}
            </div>
            {full && (
              <div className="bm-several" aria-live="polite">
                {!ids.length ? (
                  <span className="dim">Tick some to change them together.</span>
                ) : (
                  <>
                    <b>{ids.length} selected</b>
                    <form
                      onSubmit={(e) => {
                        e.preventDefault();
                        void bm.changeSay(ids, { group: moving.trim() }).then((ok) => ok && setMoving(''));
                      }}
                    >
                      <GroupInput value={moving} onChange={setMoving} placeholder="Group (empty: none)" />
                      <button className="btn">Move</button>
                    </form>
                    <Swatches value={null} onChange={(colour) => void bm.changeSay(ids, { colour })} />
                    <button className="btn" onClick={() => void bm.changeSay(ids, { shown: true })}>
                      Show
                    </button>
                    <button className="btn" title="Not marked on the spectrum" onClick={() => void bm.changeSay(ids, { shown: false })}>
                      Hide
                    </button>
                    <button className="btn danger" onClick={() => void bm.remove(ids)}>
                      Delete
                    </button>
                  </>
                )}
              </div>
            )}
            <div className="bm-scroll">
              <table className="bm-table">
                <thead>
                  <tr>
                    {full && (
                      <th className="bm-tick">
                        <input type="checkbox" aria-label="All those listed" checked={ids.length > 0 && ids.length === listed.length} onChange={(e) => setPicked(new Set(e.target.checked ? listed.map((b) => b.id) : []))} />
                      </th>
                    )}
                    {head('name', 'Name')}
                    {head('freq', 'Frequency')}
                    <th>Mode</th>
                    <th className="bm-wide">Group</th>
                    <th className="bm-wide">Also sets</th>
                    <th className="bm-wide" title="Marked on the spectrum">
                      Marked
                    </th>
                    <th />
                  </tr>
                </thead>
                <tbody>
                  {listed.map((b) => (
                    <TableRow key={b.id} b={b} picked={picked.has(b.id)} full={full} pick={pick} />
                  ))}
                </tbody>
              </table>
              {!listed.length && <p className="bm-none">None match.</p>}
            </div>
          </>
        )}
      </section>
      {file && <Importing file={file} onClose={() => setFile(null)} />}
    </div>,
    document.body,
  );
}

const TableRow = memo(function TableRow({ b, picked, full, pick }: { b: B.Bookmark; picked: boolean; full: boolean; pick: (id: number, on: boolean) => void }) {
  return (
    <tr className={picked ? 'on' : ''}>
      {full && (
        <td className="bm-tick">
          <input type="checkbox" aria-label={`Select ${b.name}`} checked={picked} onChange={(e) => pick(b.id, e.target.checked)} />
        </td>
      )}
      <td title={b.notes || undefined}>
        <Flag colour={colourOf(b)} /> {b.name}
      </td>
      <td className="bm-hz">{B.fmt(b.hz)}</td>
      <td className="bm-mode">{modeText(b)}</td>
      <td className="bm-wide">{b.group}</td>
      <td className="bm-wide bm-sets">{B.settingsText(b.set).join(', ')}</td>
      <td className="bm-wide">
        <input type="checkbox" disabled={!full} checked={b.shown} aria-label={`Mark ${b.name} on the spectrum`} onChange={(e) => void bm.changeSay([b.id], { shown: e.target.checked })} />
      </td>
      <td className="bm-acts">
        <button className="btn bm-wide" title="Tune the selected receiver to it" onClick={() => bm.recall(b)}>
          Tune
        </button>
        {full && (
          <>
            <button className="btn" onClick={() => bm.edit(b.id)}>
              Edit…
            </button>
            <button className="btn bm-wide" onClick={() => bm.duplicate(b)}>
              Duplicate…
            </button>
            <button className="btn danger" aria-label={`Delete ${b.name}`} title="Delete it (the notice puts it back)" onClick={() => void bm.remove([b.id])}>
              ✕
            </button>
          </>
        )}
      </td>
    </tr>
  );
});

function GroupInput({ value, onChange, placeholder, id }: { value: string; onChange: (v: string) => void; placeholder?: string; id?: string }) {
  const list = useBm((s) => s.list);
  const names = useMemo(() => B.groupsOf(list).filter((g) => g.name), [list]);
  const lid = useId();
  return (
    <>
      <input id={id} value={value} maxLength={B.MAX_GROUP} placeholder={placeholder} aria-label="Group" list={lid} autoComplete="off" onChange={(e) => onChange(e.target.value)} />
      <datalist id={lid}>
        {names.map((g) => (
          <option key={g.name} value={g.name} />
        ))}
      </datalist>
    </>
  );
}

function Swatches({ value, onChange }: { value: string | null; onChange: (c: string) => void }) {
  // (its own colour, chosen elsewhere or read from a file: offered beside ours)
  const own = value && !B.COLOURS.some(([c]) => c === value) ? [[value, 'Its own'] as [string, string]] : [];
  return (
    <span className="bm-swatches" role="radiogroup" aria-label="Colour">
      {[...B.COLOURS, ...own].map(([c, n]) => {
        const on = value !== null && (value || B.DEFAULT_COLOUR) === c;
        return (
          <button key={c} type="button" role="radio" aria-checked={on} aria-label={n} title={n} className={on ? 'on' : ''} style={{ background: c }} onClick={() => onChange(c)}>
            {on ? '✓' : ''}
          </button>
        );
      })}
    </span>
  );
}

/** A number typed: the text while it's typed, NaN for what isn't one or is out of its range. */
function Num({ value, onChange, label, unit, min, max, step = 1 }: { value: number; onChange: (v: number) => void; label: string; unit: string; min: number; max: number; step?: number }) {
  const [text, setText] = useState(String(value));
  const was = useRef(value);
  if (was.current !== value && !Object.is(was.current, value)) {
    was.current = value;
    if (Number(text) !== value) setText(Number.isNaN(value) ? text : String(value));
  }
  return (
    <span className="bm-num">
      <input
        type="number"
        value={text}
        min={min}
        max={max}
        step={step}
        aria-label={label}
        title={`${min} to ${max}`}
        onChange={(e) => {
          setText(e.target.value);
          const n = e.target.value.trim() === '' ? NaN : Number(e.target.value);
          const v = n >= min && n <= max ? n : NaN;
          was.current = v;
          onChange(v);
        }}
      />{' '}
      {unit}
    </span>
  );
}

/** What each of the other settings starts from when it's ticked with no receiver to take it from. */
const FRESH: Required<B.Settings> = {
  pitch: 600,
  agc: { speed: RxAgc.MEDIUM },
  squelch: { on: true, snrDb: 6 },
  nr: { enabled: true, strength: 1, model: 0 },
  nb: { kind: NbKind.NB_GATE, level: 50, fill: 0 },
  anf: true,
  step: 100,
  rit: { on: false, hz: 0 },
  split: 5000,
  decoder: 'ft8',
};
const SETTING_NAMES: Record<B.SettingKey, string> = {
  pitch: 'CW pitch',
  agc: 'AGC',
  squelch: 'Squelch',
  nr: 'Noise reduction',
  nb: 'Noise blanker',
  anf: 'Automatic notch',
  step: 'Tuning step',
  rit: 'RIT',
  split: 'Split',
  decoder: 'Decoder',
};

const OnOff = ({ on, change, name }: { on: boolean; change: (on: boolean) => void; name: string }) => (
  <select aria-label={name} value={on ? '1' : '0'} onChange={(e) => change(e.target.value === '1')}>
    <option value="1">On</option>
    <option value="0">Off</option>
  </select>
);

function Setting({ k, set, put }: { k: B.SettingKey; set: B.Settings; put: (s: B.Settings) => void }) {
  const n = SETTING_NAMES[k];
  switch (k) {
    case 'pitch':
      return <Num label={n} unit="Hz" min={200} max={1200} step={10} value={set.pitch!} onChange={(v) => put({ pitch: v })} />;
    case 'agc':
      return (
        <select aria-label={n} value={set.agc!.speed} onChange={(e) => put({ agc: { ...(Number(e.target.value) === set.agc!.speed ? set.agc! : { gainDb: set.agc!.gainDb }), speed: Number(e.target.value) } })}>
          {AGCS.map(([v, t]) => (
            <option key={v} value={v}>
              {t === 'Med' ? 'Medium' : t}
            </option>
          ))}
        </select>
      );
    case 'squelch':
      return (
        <>
          <OnOff name={n} on={set.squelch!.on} change={(on) => put({ squelch: { ...set.squelch!, on } })} />
          {set.squelch!.on && <Num label="Squelch threshold" unit="dB SNR" min={-10} max={60} value={set.squelch!.snrDb} onChange={(v) => put({ squelch: { ...set.squelch!, snrDb: v } })} />}
        </>
      );
    case 'nr':
      return (
        <>
          <OnOff name={n} on={set.nr!.enabled} change={(enabled) => put({ nr: { ...set.nr!, enabled } })} />
          {set.nr!.enabled && <Num label="Noise reduction strength" unit="%" min={0} max={100} step={5} value={Math.round(set.nr!.strength * 100)} onChange={(v) => put({ nr: { ...set.nr!, strength: v / 100 } })} />}
        </>
      );
    case 'nb':
      return (
        <>
          <select aria-label={n} value={set.nb!.kind} onChange={(e) => put({ nb: { ...set.nb!, kind: Number(e.target.value) } })}>
            <option value={NbKind.NB_OFF}>Off</option>
            <option value={NbKind.NB_GATE}>NB</option>
            <option value={NbKind.NB_FILL}>NB2</option>
          </select>
          {set.nb!.kind !== NbKind.NB_OFF && <Num label="Noise blanker level" unit="%" min={0} max={100} step={5} value={Math.round(set.nb!.level)} onChange={(v) => put({ nb: { ...set.nb!, level: v } })} />}
        </>
      );
    case 'anf':
      return <OnOff name={n} on={set.anf!} change={(anf) => put({ anf })} />;
    case 'step':
      return (
        <select aria-label={n} value={set.step} onChange={(e) => put({ step: Number(e.target.value) })}>
          {T.STEPS.map((x) => (
            <option key={x} value={x}>
              {T.fmtStep(x)}
            </option>
          ))}
        </select>
      );
    case 'rit':
      return (
        <>
          <OnOff name={n} on={set.rit!.on} change={(on) => put({ rit: { ...set.rit!, on } })} />
          {set.rit!.on && <Num label="RIT offset" unit="Hz" min={-9999} max={9999} step={10} value={set.rit!.hz} onChange={(v) => put({ rit: { ...set.rit!, hz: v } })} />}
        </>
      );
    case 'split':
      return (
        <>
          <OnOff name={n} on={set.split !== 0} change={(on) => put({ split: on ? FRESH.split : 0 })} />
          {set.split !== 0 && (
            <>
              <span className="dim">transmit</span>
              <Num label="Transmit offset" unit="kHz up (− down)" min={-500} max={500} step={0.5} value={set.split! / 1000} onChange={(v) => put({ split: Number.isNaN(v) ? NaN : Math.round(v * 1000) })} />
            </>
          )}
        </>
      );
    case 'decoder':
      return (
        <select aria-label={n} value={set.decoder} onChange={(e) => put({ decoder: e.target.value })}>
          {Object.entries(bm.DECODERS).map(([v, t]) => (
            <option key={v} value={v}>
              {t}
            </option>
          ))}
        </select>
      );
  }
}

/** Numbers half typed in the settings. */
const unfinished = (s: B.Settings): B.SettingKey | null => B.SETTING_KEYS.find((k) => Object.values(typeof s[k] === 'object' ? s[k] : { v: s[k] }).some((v) => Number.isNaN(v))) ?? null;

function Editor({ e: { id, was } }: { e: bm.Editing }) {
  const [d, setD] = useState(was);
  const [hzText, setHzText] = useState(was.hz ? B.fmt(was.hz) : '');
  // (what's wrong is said once Save was pressed, not while the first letter is typed)
  const [tried, setTried] = useState(false);
  const [error, setError] = useState('');
  const [gone, setGone] = useState(false);
  const [busy, setBusy] = useState(false);
  const [more, setMore] = useState(Object.keys(was.set).length > 0);
  const box = useRef<HTMLElement>(null);
  const here = useHere();
  const rx = here.rx;
  const put = (p: Partial<B.Draft>) => setD((x) => ({ ...x, ...p }));
  const close = () => useBm.setState({ editing: null });
  useEsc(box, true, close);
  // (the focus into it, and back where it was after)
  useEffect(() => {
    const doc = box.current!.ownerDocument;
    const had = doc.activeElement as HTMLElement | null;
    const name = box.current!.querySelector<HTMLInputElement>('input')!;
    name.focus();
    name.select();
    return () => {
      if (had?.isConnected) had.focus({ preventScroll: true });
    };
  }, []);
  const half = unfinished(d.set);
  const wrong = { ...B.problems(d), ...(half ? { set: `${SETTING_NAMES[half]}: a number is missing or out of range` } : {}) };
  const say = (k: keyof typeof wrong) => tried && wrong[k] && <span className="bm-wrong">{wrong[k]}</span>;
  const dirty = JSON.stringify(d) !== JSON.stringify(was);
  const usual = (mode: string): Partial<B.Draft> => {
    const m = B.modeOf(mode);
    if (m === null) return { mode, low: null, high: null };
    const [low, high] = passbandFor(m, DEFAULT_WIDTH[m] ?? 2700);
    return { mode, low, high };
  };
  const save = async () => {
    setTried(true);
    if (Object.keys(wrong).length || busy) return;
    const now = { ...d, name: d.name.trim(), group: d.group.trim() };
    setBusy(true);
    if (id === null || gone) {
      const ok = await bm.add(now);
      setBusy(false);
      return ok ? close() : undefined;
    }
    const r = await bm.change([id], B.patchOf(was, now));
    setBusy(false);
    if (r === 'ok') return close();
    setGone(r === 'gone');
    setError(r === 'gone' ? 'It has been deleted on another page meanwhile.' : `Not saved: ${r}`);
  };
  return (
    <div className="picker-wrap bm-over" onClick={(e) => e.target === e.currentTarget && !dirty && close()}>
      <section ref={box} className="picker bm-editor" role="dialog" aria-modal="true" aria-label={id === null ? 'New bookmark' : 'Edit bookmark'}>
        <header>
          <h2>{id === null ? 'New bookmark' : 'Edit bookmark'}</h2>
          <button className="btn" aria-label="Close" onClick={close}>
            ✕
          </button>
        </header>
        <form
          noValidate
          onSubmit={(e) => {
            e.preventDefault();
            void save();
          }}
        >
          <div className="bm-form">
            <label htmlFor="bm-name">Name</label>
            <span>
              <input id="bm-name" className={`bm-long ${tried && wrong.name ? 'bad' : ''}`} value={d.name} maxLength={B.MAX_NAME} autoComplete="off" onChange={(e) => put({ name: e.target.value })} />
              {say('name')}
            </span>
            <label htmlFor="bm-hz">Frequency</label>
            <span>
              <input
                id="bm-hz"
                className={`bm-freq ${tried && wrong.hz ? 'bad' : ''}`}
                value={hzText}
                inputMode="decimal"
                autoComplete="off"
                title="In MHz (14.074, 14.074.00) or kHz (7074)"
                onChange={(e) => {
                  setHzText(e.target.value);
                  put({ hz: B.parseHz(e.target.value) ?? 0 });
                }}
                onBlur={() => d.hz && setHzText(B.fmt(d.hz))}
              />{' '}
              <span className="dim">MHz</span>
              {rx !== null && here.hz !== d.hz && (
                <button
                  type="button"
                  className="btn"
                  title="The receiver’s frequency, mode and filter as they are now"
                  onClick={() => {
                    const n = bm.draftAt(rx, here.hz);
                    put({ hz: n.hz, mode: n.mode, low: n.low, high: n.high, ...(d.name === bm.suggested(d.hz, d.mode) ? { name: n.name } : {}) });
                    setHzText(B.fmt(n.hz));
                  }}
                >
                  Take the receiver’s ({B.fmt(here.hz)})
                </button>
              )}
              {say('hz')}
            </span>
            <label htmlFor="bm-mode">Mode</label>
            <span>
              <select id="bm-mode" value={d.mode} onChange={(e) => put(usual(e.target.value))}>
                <option value="">Leave as it is</option>
                {B.MODE_NAMES.map((m) => (
                  <option key={m}>{m}</option>
                ))}
              </select>
            </span>
            {d.mode && (
              <>
                <span>Filter</span>
                <span>
                  <Num label="Filter’s low edge" unit="to" min={-B.MAX_EDGE} max={B.MAX_EDGE} step={50} value={d.low ?? usual(d.mode).low!} onChange={(low) => put({ low, high: d.high ?? usual(d.mode).high! })} />{' '}
                  <Num label="Filter’s high edge" unit="Hz" min={-B.MAX_EDGE} max={B.MAX_EDGE} step={50} value={d.high ?? usual(d.mode).high!} onChange={(high) => put({ high, low: d.low ?? usual(d.mode).low! })} />{' '}
                  {!wrong.filter && <span className="dim">{B.widthText({ low: d.low ?? usual(d.mode).low!, high: d.high ?? usual(d.mode).high! })} wide</span>}
                  {say('filter')}
                </span>
              </>
            )}
            <label htmlFor="bm-group">Group</label>
            <span>
              <GroupInput id="bm-group" value={d.group} onChange={(group) => put({ group })} placeholder="None" />
              {say('group')}
            </span>
            <span>Colour</span>
            <Swatches value={d.colour} onChange={(colour) => put({ colour })} />
            <label htmlFor="bm-notes">Notes</label>
            <textarea id="bm-notes" rows={2} maxLength={2000} value={d.notes} onChange={(e) => put({ notes: e.target.value })} />
            <span />
            <label>
              <input type="checkbox" checked={d.shown} onChange={(e) => put({ shown: e.target.checked })} /> Mark it on the spectrum
            </label>
          </div>
          <details className="bm-also" open={more} onToggle={(e) => setMore((e.target as HTMLDetailsElement).open)}>
            <summary>
              Also set: <span className="dim">{B.settingsText(half ? {} : d.set).join(', ') || 'nothing: the rest is left as it is'}</span>
            </summary>
            <p className="dim">Ticked ones are set when you tune to it; the rest are left as they are.</p>
            {rx !== null && (
              <button type="button" className="btn" onClick={() => put({ set: bm.settingsOf(rx) })}>
                Take all from the receiver
              </button>
            )}
            <div className="bm-sets-grid">
              {B.SETTING_KEYS.map((k) => {
                const on = d.set[k] !== undefined;
                const change = (v: boolean) => {
                  const { [k]: _, ...rest } = d.set;
                  // (as the receiver has it now; split, on: that's what it's ticked for)
                  const now = rx !== null ? bm.settingsOf(rx) : {};
                  put({ set: v ? { ...rest, [k]: k === 'split' ? now.split || FRESH.split : (now[k] ?? FRESH[k]) } : rest });
                };
                return (
                  <div key={k} className="bm-set">
                    <label>
                      <input type="checkbox" checked={on} onChange={(e) => change(e.target.checked)} /> {SETTING_NAMES[k]}
                    </label>
                    {on && (
                      <span>
                        <Setting k={k} set={d.set} put={(s) => put({ set: { ...d.set, ...s } })} />
                      </span>
                    )}
                  </div>
                );
              })}
            </div>
          </details>
          {(error || (tried && 'set' in wrong)) && (
            <p className="bm-wrong bm-error" role="alert">
              {error || wrong.set} {gone && 'Save it as a new one, or cancel.'}
            </p>
          )}
          <footer>
            {id !== null && !gone && (
              <button
                type="button"
                className="btn danger"
                onClick={() => {
                  close();
                  void bm.remove([id]);
                }}
              >
                Delete
              </button>
            )}
            <span className="grow" />
            <button type="button" className="btn" onClick={close}>
              Cancel
            </button>
            <button type="submit" className="btn primary" disabled={busy}>
              {gone ? 'Save as new' : 'Save'}
            </button>
          </footer>
        </form>
      </section>
    </div>
  );
}

/** A file's bookmarks before they come in: which, and what's odd about each. */
function Importing({ file, onClose }: { file: { name: string; text: string }; onClose: () => void }) {
  const list = useBm((s) => s.list);
  const [unit, setUnit] = useState<B.Unit | undefined>(undefined);
  const [group, setGroup] = useState('');
  const [flipped, setFlipped] = useState<ReadonlySet<number>>(new Set());
  const [busy, setBusy] = useState(false);
  const box = useRef<HTMLElement>(null);
  useEsc(box, true, onClose);
  const r = useMemo(() => B.parseFile(file.text, passbandFor, unit), [file, unit]);
  const dups = useMemo(() => B.duplicates(r.rows, list), [r, list]);
  // (those here already are left out unless ticked)
  const takes = (i: number) => !r.rows[i]!.problem && (dups[i] === null) !== flipped.has(i);
  const taken = r.rows.filter((_, i) => takes(i));
  const bad = r.rows.filter((x) => x.problem).length;
  const same = dups.filter(Boolean).length;
  const room = B.MAX_COUNT - list.length;
  const go = async () => {
    setBusy(true);
    const ok = await bm.addAll(taken.map((x) => ({ ...x.draft, group: group.trim() || x.draft.group })));
    setBusy(false);
    if (ok) onClose();
  };
  return (
    <div className="picker-wrap bm-over" onClick={(e) => e.target === e.currentTarget && onClose()}>
      <section ref={box} className="picker bm" role="dialog" aria-modal="true" aria-label="Import bookmarks">
        <header>
          <h2>Import {file.name}</h2>
          <button className="btn" aria-label="Close" onClick={onClose}>
            ✕
          </button>
        </header>
        {r.error ? (
          <div className="bm-body">
            <p className="bm-wrong" role="alert">
              Nothing to import: {r.error}.
            </p>
            <p className="dim">It takes this program’s own files, and CSV lists with a column of frequencies (and names and modes, if there are any).</p>
          </div>
        ) : (
          <>
            <div className="bm-find">
              <span>
                {r.rows.length} in the file
                {same ? `; ${same} ${same === 1 ? 'is a duplicate' : 'are duplicates'} (not ticked)` : ''}
                {bad ? `; ${bad} can’t come in` : ''}
              </span>
              {r.unit && (
                <label title="The file doesn’t say; worked out from their size">
                  Frequencies in{' '}
                  <select value={r.unit} onChange={(e) => (setUnit(e.target.value as B.Unit), setFlipped(new Set()))}>
                    <option>Hz</option>
                    <option>kHz</option>
                    <option>MHz</option>
                  </select>
                </label>
              )}
              <label>
                Into the group <GroupInput value={group} onChange={setGroup} placeholder={r.rows.some((x) => x.draft.group) ? 'As in the file' : 'None'} />
              </label>
            </div>
            <div className="bm-scroll">
              <table className="bm-table">
                <thead>
                  <tr>
                    <th className="bm-tick" />
                    <th>Name</th>
                    <th>Frequency</th>
                    <th>Mode</th>
                    <th>Note</th>
                  </tr>
                </thead>
                <tbody>
                  {r.rows.map((x, i) => (
                    <tr key={i} className={x.problem ? 'bad' : ''}>
                      <td className="bm-tick">
                        <input
                          type="checkbox"
                          aria-label={`Import ${x.draft.name}`}
                          disabled={!!x.problem}
                          checked={takes(i)}
                          onChange={() => setFlipped((s) => (s.has(i) ? new Set([...s].filter((y) => y !== i)) : new Set([...s, i])))}
                        />
                      </td>
                      <td>{x.draft.name}</td>
                      <td className="bm-hz">{x.draft.hz ? B.fmt(x.draft.hz) : '—'}</td>
                      <td className="bm-mode">{modeText(x.draft)}</td>
                      <td className={x.problem ? 'bm-wrong' : 'dim'}>{x.problem ? `Line ${x.line}: ${x.problem}` : [dups[i], x.note].filter(Boolean).join('; ')}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </>
        )}
        <footer>
          {taken.length > room && <span className="bm-wrong">There’s room for {room} more: untick some, or delete some first.</span>}
          <span className="grow" />
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          {!r.error && (
            <button className="btn primary" disabled={!taken.length || taken.length > room || busy} onClick={() => void go()}>
              Import {taken.length}
            </button>
          )}
        </footer>
      </section>
    </div>
  );
}
