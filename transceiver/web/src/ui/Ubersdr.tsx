// UberSDR receivers: a receiver on an UberSDR instance anywhere, its audio through this server (so noise reduction,
// the EQ, the decoders and the mixer all work on it), transmitting on this station's radio as ever. The window finds
// instances (saved here, on this network, in UberSDR's public list, or by address), checks one and its password,
// saves it for everyone on this server, and starts a receiver there; the receiver's badge says how it's doing, the
// limits that will end it, and brings it back when it has dropped.

import { useEffect, useMemo, useRef, useState } from 'react';
import { notify, useStore } from '../store';
import * as P from '../engine/prefs';
import * as U from '../engine/ubersdr';
import * as cty from '../engine/cty';
import L from 'leaflet';
import { useLeaflet } from './leafmap';
import { useStation } from '../engine/station';
import { Mode, UbersdrRxState_Phase as Phase, type ReceiverParams, type ReceiverState, type UbersdrDescription, type UbersdrInstance, type UbersdrProbed } from '../wire/gen/control_pb';
import { UbMark } from './UbLogo';
import * as uberctl from './uberctl';

const km = (p: { km: number; deg: number } | null) => (p ? `${p.km < 10 ? p.km.toFixed(1) : Math.round(p.km).toLocaleString()} km` : '—');
const freq = (hz: number) => (hz < 1e6 ? `${Math.round(hz / 1e3)} kHz` : `${+(hz / 1e6).toFixed(hz % 1e6 === 0 ? 0 : 1)} MHz`);
const range = (r: { minHz: number; maxHz: number }) => `${freq(r.minHz)}–${freq(r.maxHz)}`;

/** "UberSDR…": the window, from the receiver strip. */
export function UbersdrAdd() {
  const set = useStore((s) => s.set);
  return (
    <button className="btn" title="Listen through an UberSDR receiver anywhere: its audio comes through this server, and you transmit on your radio as usual" onClick={() => set({ ubersdrOpen: true })}>
      UberSDR…
    </button>
  );
}

export function UbersdrDialog() {
  const open = useStore((s) => s.ubersdrOpen);
  return open ? <Dialog /> : null;
}

type Tab = 'saved' | 'local' | 'public' | 'add';

function Dialog() {
  const set = useStore((s) => s.set);
  const full = useStore((s) => s.access) === 'full';
  const saved = useStore((s) => s.ubersdrInstances);
  const [tab, setTab] = useState<Tab>(() => {
    const t = P.get('ubersdrTab');
    return t === 'saved' && saved.length === 0 ? 'public' : t;
  });
  const [addr, setAddr] = useState('');
  const go = (t: Tab) => {
    setTab(t);
    P.put('ubersdrTab', t);
  };
  useEffect(() => {
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && set({ ubersdrOpen: false });
    window.addEventListener('keydown', esc);
    return () => window.removeEventListener('keydown', esc);
  }, [set]);
  // (an instance that needs its password: to the address tab with it, to type it)
  const needPassword = (url: string) => {
    setAddr(url);
    go('add');
  };
  const tabs: [Tab, string][] = [
    ['saved', `Saved${saved.length ? ` (${saved.length})` : ''}`],
    ['local', 'On this network'],
    ['public', 'Public list'],
    ['add', 'By address'],
  ];
  return (
    <div className="picker-wrap" onClick={(e) => e.target === e.currentTarget && set({ ubersdrOpen: false })}>
      <section className="picker ub" role="dialog" aria-label="UberSDR receivers">
        <header>
          <h2>UberSDR receivers</h2>
          <button className="btn" aria-label="Close" onClick={() => set({ ubersdrOpen: false })}>
            ✕
          </button>
        </header>
        <p className="dim ub-intro">
          Listen through an UberSDR receiver anywhere. This server connects to it and its audio comes through here (noise reduction, EQ, decoders and the mixer work as on your radio’s), and you
          transmit on your radio as usual. No radio is needed to listen.
        </p>
        {!full && <p className="warn-text ub-intro">Sign in to listen through UberSDR receivers.</p>}
        <nav className="seg ub-tabs" role="tablist" aria-label="Where to find one">
          {tabs.map(([t, n]) => (
            <button key={t} role="tab" aria-selected={tab === t} className={tab === t ? 'on' : ''} onClick={() => go(t)}>
              {n}
            </button>
          ))}
        </nav>
        <div className="ub-body">
          {tab === 'saved' && <Saved full={full} onPassword={needPassword} />}
          {tab === 'local' && <Local full={full} onPassword={needPassword} />}
          {tab === 'public' && <Public full={full} onPassword={needPassword} />}
          {tab === 'add' && <ByAddress full={full} initial={addr} />}
        </div>
      </section>
    </div>
  );
}

/** This station's place (its locator), for distances. */
function useHere() {
  const loc = useStation().locator;
  return { loc, at: useMemo(() => U.here(loc), [loc]) };
}

/** Listen, or (an instance only its password holders may use, with none saved) ask for it first. */
function listenOr(row: U.Row, d: { defaultFrequencyHz: number; defaultMode: string } | undefined, onPassword: (url: string) => void) {
  if (row.passwordOnly && !row.savedPassword) {
    notify(`${row.name} accepts only its password’s holders: type the password to save it with`);
    return onPassword(row.url);
  }
  if (row.max > 0 && row.free <= 0) notify(`${row.name} looks full: trying anyway`);
  uberctl.listen(row, d);
}

/** A password for an instance in a list, before listening: the key beside its Listen. Checked against the
 * instance and kept with it on the server (saved, if it wasn't), never sent back to a page. */
function PasswordKey({ row, saved, origin, originKey, full }: { row: U.Row; saved?: UbersdrInstance; origin: string; originKey: string; full: boolean }) {
  const [open, setOpen] = useState(false);
  const [pw, setPw] = useState('');
  const [busy, setBusy] = useState(false);
  const box = useRef<HTMLSpanElement>(null);
  const has = !!saved?.passwordSet;
  useEffect(() => {
    if (!open) return;
    const out = (e: PointerEvent) => !box.current?.contains(e.target as Node) && setOpen(false);
    window.addEventListener('pointerdown', out, true);
    return () => window.removeEventListener('pointerdown', out, true);
  }, [open]);
  const run = async (clear: boolean) => {
    setBusy(true);
    try {
      const r = await uberctl.save({ id: saved?.id, label: saved ? undefined : row.name, url: saved ? undefined : row.url, origin, originKey }, clear ? undefined : pw, clear);
      notify(clear ? `${row.name}: password removed` : `${row.name}: ${r.note || 'password saved'}`);
      setPw('');
      setOpen(false);
    } catch (e) {
      notify(`${row.name}: ${(e as Error).message}`);
    } finally {
      setBusy(false);
    }
  };
  return (
    <span ref={box} className="ub-key-wrap">
      <button
        className={`btn ub-key ${has ? 'on' : ''}`}
        disabled={!full}
        aria-pressed={has}
        aria-label={has ? `${row.name}: a password is saved (change or remove it)` : `${row.name}: a password, if you have one`}
        title={has ? 'A password is saved for it (on the server): change or remove it' : 'A password, if you have one: it lifts the limits (time, I/Q modes) or opens one for its holders only'}
        onClick={() => setOpen(!open)}
      >
        <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
          <circle cx="5" cy="8" r="3" fill="none" stroke="currentColor" strokeWidth="1.6" />
          <path d="M8 8h7M12.5 8v2.5M14.5 8v2" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
        </svg>
      </button>
      {open && (
        <span className="ub-key-pop">
          <input
            type="password"
            autoFocus
            autoComplete="off"
            placeholder={has ? 'A new password' : 'Password'}
            value={pw}
            onChange={(e) => setPw(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && pw && !busy) void run(false);
              if (e.key === 'Escape') setOpen(false);
            }}
          />
          <button className="btn primary" disabled={!pw || busy} onClick={() => void run(false)}>
            {busy ? 'Checking…' : 'Save'}
          </button>
          {has && (
            <button className="btn" disabled={busy} onClick={() => void run(true)}>
              Remove
            </button>
          )}
        </span>
      )}
    </span>
  );
}

async function saveRow(row: U.Row, origin: string, originKey: string) {
  try {
    const r = await uberctl.save({ label: row.name, url: row.url, origin, originKey });
    notify(`${row.name} saved${r.note ? `: ${r.note}` : ''}`);
  } catch (e) {
    notify(`${row.name} can’t be saved: ${(e as Error).message}`);
  }
}

function Saved({ full, onPassword }: { full: boolean; onPassword: (url: string) => void }) {
  const list = useStore((s) => s.ubersdrInstances);
  const { at } = useHere();
  const [edit, setEdit] = useState<number | null>(null);
  if (!list.length)
    return (
      <p className="dim ub-empty">
        None saved yet. Find one on this network or in the public list, or add one by its address; saved ones are shared with everyone on this server (their passwords stay on the server).
      </p>
    );
  const rows = list.map((i) => ({ ...U.fromDescription(`s:${i.id}`, i.url, i.description, at), name: i.label || i.description?.name || i.url, saved: i.id, savedPassword: i.passwordSet }));
  return (
    <table className="ub-table">
      <thead>
        <tr>
          <th>Name</th>
          <th>Where</th>
          <th className="num">Distance</th>
          <th>Covers</th>
          <th className="num">Free</th>
          <th />
        </tr>
      </thead>
      <tbody>
        {rows.map((r) => {
          const inst = list.find((i) => i.id === r.saved)!;
          return (
            <tr key={r.key}>
              <td>
                <b>{r.name}</b>
                {r.callsign && <span className="dim"> {r.callsign}</span>}
                <div className="dim ub-url">
                  {r.url}
                  {inst.passwordSet && <span className="ub-chip">password saved</span>}
                  {r.gps && <span className="ub-chip">GPS</span>}
                </div>
                {edit === inst.id && <EditSaved id={inst.id} label={inst.label} hasPassword={inst.passwordSet} onDone={() => setEdit(null)} />}
              </td>
              <td>{r.location || '—'}</td>
              <td className="num" title={r.path ? `bearing ${Math.round(r.path.deg)}°` : 'set your locator (Station) for distances'}>
                {km(r.path)}
              </td>
              <td>{range(r)}</td>
              <td className="num">{r.max ? `${r.free}/${r.max}` : '—'}</td>
              <td className="ub-acts">
                <button className="btn primary" disabled={!full} onClick={() => listenOr(r, inst.description, onPassword)}>
                  Listen
                </button>
                <button className="btn" disabled={!full} onClick={() => setEdit(edit === inst.id ? null : inst.id)}>
                  Edit
                </button>
              </td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

function EditSaved({ id, label, hasPassword, onDone }: { id: number; label: string; hasPassword: boolean; onDone: () => void }) {
  const [name, setName] = useState(label);
  const [pw, setPw] = useState('');
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState('');
  const [sure, setSure] = useState(false);
  const run = async (f: () => Promise<unknown>) => {
    setBusy(true);
    setErr('');
    try {
      await f();
      onDone();
    } catch (e) {
      setErr((e as Error).message);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="ub-edit">
      <label className="rot-row">
        Name
        <input value={name} maxLength={60} onChange={(e) => setName(e.target.value)} />
      </label>
      <label className="rot-row">
        Password
        <input type="password" autoComplete="off" value={pw} placeholder={hasPassword ? 'saved (type to change)' : 'none'} onChange={(e) => setPw(e.target.value)} />
      </label>
      <div className="rot-row">
        <button
          className="btn primary"
          disabled={busy}
          onClick={() =>
            void run(async () => {
              const r = await uberctl.save({ id, label: name }, pw || undefined);
              if (r.note) notify(r.note);
            })
          }
        >
          {busy ? 'Checking…' : 'Save'}
        </button>
        {hasPassword && (
          <button className="btn" disabled={busy} onClick={() => void run(() => uberctl.save({ id }, undefined, true))}>
            Remove password
          </button>
        )}
        <button className={`btn ${sure ? 'warn' : ''}`} disabled={busy} onClick={() => (sure ? void run(() => uberctl.remove(id)) : setSure(true))}>
          {sure ? 'Remove it for everyone?' : 'Remove'}
        </button>
        <button className="btn" onClick={onDone}>
          Cancel
        </button>
      </div>
      {err && <p className="warn-text">{err}</p>}
    </div>
  );
}

function Local({ full, onPassword }: { full: boolean; onPassword: (url: string) => void }) {
  const found = useStore((s) => s.ubersdrFound);
  const saved = useStore((s) => s.ubersdrInstances);
  const { at } = useHere();
  useEffect(() => uberctl.browse(true, false), []);
  const list = found?.local ?? [];
  const searching = !found || !found.localDone;
  return (
    <>
      <div className="ub-bar">
        <span className="dim" role="status">
          {searching ? 'Searching this server’s network…' : `${list.length} found on this server’s network`}
        </span>
        <button className="btn" disabled={searching} onClick={() => uberctl.browse(true, false)}>
          Search again
        </button>
      </div>
      {!searching && !list.length && <p className="dim ub-empty">None found. An UberSDR on the network announces itself (mDNS); one elsewhere can be added by its address.</p>}
      {list.length > 0 && (
        <table className="ub-table">
          <tbody>
            {list.map((l) => {
              const r = U.fromDescription(`l:${l.mdns}`, l.url, l.description, at);
              const s = saved.find((i) => i.url === l.url || (i.origin === 'local' && i.originKey === l.mdns));
              const row = s ? { ...r, saved: s.id, savedPassword: s.passwordSet } : r;
              return (
                <tr key={r.key}>
                  <td>
                    <b>{r.name}</b>
                    {r.callsign && <span className="dim"> {r.callsign}</span>}
                    <div className="dim ub-url">{l.url}</div>
                  </td>
                  <td>{r.antenna || r.location}</td>
                  <td>{range(r)}</td>
                  <td className="num">{r.max ? `${r.free}/${r.max}` : '—'}</td>
                  <td className="ub-acts">
                    <PasswordKey row={r} saved={s} origin="local" originKey={l.mdns} full={full} />
                    <button className="btn primary" disabled={!full} onClick={() => listenOr(row, l.description, onPassword)}>
                      Listen
                    </button>
                    {!s && (
                      <button className="btn" disabled={!full} onClick={() => void saveRow(r, 'local', l.mdns)}>
                        Save
                      </button>
                    )}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      )}
    </>
  );
}

const COLS: [U.SortKey, string, string, string?][] = [
  ['name', 'Name', ''],
  ['country', 'Country', ''],
  ['dist', 'Distance', 'num'],
  ['free', 'Free', 'num'],
  ['snr', 'SNR', 'num', 'The list’s SNR: the average FT8 signal-to-noise heard in each HF band, when measured in the last 30 minutes (none: last)'],
  ['session', 'Session', 'num'],
];

function Public({ full, onPassword }: { full: boolean; onPassword: (url: string) => void }) {
  const found = useStore((s) => s.ubersdrFound);
  const saved = useStore((s) => s.ubersdrInstances);
  const { loc, at } = useHere();
  const [sort, setSort] = useState<U.Sort>(() => P.get('ubersdrSort'));
  const [f, setF] = useState<U.Filter>({ ...U.NO_FILTER, free: true });
  const [view, setView] = useState(() => P.get('ubersdrPublicView'));
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    uberctl.browse(false, true);
    const t = window.setInterval(() => setNow(Date.now()), 30_000);
    return () => window.clearInterval(t);
  }, []);
  const all = useMemo(() => (found?.public ?? []).map((p) => U.fromPublic(p, at)), [found, at]);
  const savedBy = (url: string) => saved.find((i) => i.url.replace(/\/$/, '') === url.replace(/\/$/, ''));
  const rows = U.sortRows(U.filterRows(all, f), sort);
  const by = (k: U.SortKey) => {
    const s = U.nextSort(sort, k);
    setSort(s);
    P.put('ubersdrSort', s);
  };
  const age = found?.publicFetchedMs ? Math.round((now - Number(found.publicFetchedMs)) / 60_000) : null;
  return (
    <>
      <div className="ub-bar">
        <input className="ub-search" type="search" placeholder="Search: name, callsign, place, country" value={f.text} onChange={(e) => setF({ ...f, text: e.target.value })} aria-label="Search the public list" />
        <label title="Only those with a place free now">
          <input type="checkbox" checked={f.free} onChange={(e) => setF({ ...f, free: e.target.checked })} /> Free
        </label>
        <label title="Not those that take only their password’s holders">
          <input type="checkbox" checked={f.open} onChange={(e) => setF({ ...f, open: e.target.checked })} /> Open to all
        </label>
        <label title="GPS-disciplined: exact frequency and time (FT8 and the like decode on it as well as here)">
          <input type="checkbox" checked={f.gps} onChange={(e) => setF({ ...f, gps: e.target.checked })} /> GPS
        </label>
      </div>
      <div className="ub-bar dim">
        <div className="seg" role="radiogroup" aria-label="Show">
          {(
            [
              ['table', 'Table', 'The instances as a table, sorted'],
              ['map', 'Map', 'The instances on a map, coloured by SNR'],
            ] as const
          ).map(([k, t, title]) => (
            <button key={k} type="button" role="radio" aria-checked={view === k} className={`btn ${view === k ? 'on' : ''}`} title={title} onClick={() => (P.put('ubersdrPublicView', k), setView(k))}>
              {t}
            </button>
          ))}
        </div>
        <span role="status">
          {!found?.publicFetchedMs && !found?.publicError ? 'Fetching the public list…' : `${rows.length} of ${all.length}`}
          {age !== null && ` · fetched ${age < 1 ? 'just now' : `${age} min ago`}`}
          {' · '}
          {at ? `distances from ${loc}` : 'set your locator (Station) for distances'}
        </span>
        <button className="btn" onClick={() => uberctl.browse(false, true, true)}>
          Refresh
        </button>
      </div>
      {found?.publicError && <p className="warn-text">The public list couldn’t be fetched: {found.publicError}</p>}
      {view === 'map' ? (
        <InstanceMap rows={rows} savedBy={savedBy} full={full} onPassword={onPassword} />
      ) : (
        <div className="ub-scroll">
          <table className="ub-table">
            <thead>
              <tr>
                {COLS.map(([k, n, cls, tip]) => (
                  <th key={k} className={cls} aria-sort={sort.key === k ? (sort.desc ? 'descending' : 'ascending') : undefined}>
                    <button className="ub-sort" title={tip} onClick={() => by(k)}>
                      {n}
                      {sort.key === k ? (sort.desc ? ' ▾' : ' ▴') : ''}
                    </button>
                  </th>
                ))}
                <th />
              </tr>
            </thead>
            <tbody>
              {rows.map((r) => {
                const s = savedBy(r.url);
                const row = s ? { ...r, saved: s.id, savedPassword: s.passwordSet } : r;
                const full0 = r.max > 0 && r.free <= 0;
                return (
                  <tr key={r.key} className={full0 ? 'ub-full' : ''}>
                    <td>
                      <b>{r.name}</b>
                      {r.callsign && r.callsign !== r.name && <span className="dim"> {r.callsign}</span>}
                      <div className="dim ub-url">
                        {r.location}
                        {r.gpsdo ? <span className="ub-chip">GPSDO</span> : r.gps && <span className="ub-chip">GPS</span>}
                        {r.iq48 && <span className="ub-chip" title="Its 48 kHz I/Q is open to all">I/Q 48</span>}
                        {r.passwordOnly && <span className="ub-chip warn">password</span>}
                        {s && <span className="ub-chip">saved</span>}
                      </div>
                      {r.bands.length > 0 && (
                        <div className="ub-bands" title="Band conditions there (from FT8 heard)">
                          {r.bands.map((b) => (
                            <span key={b.band} className={`ub-band q-${b.quality || 'none'}`}>
                              {b.band.replace('m', '')}
                            </span>
                          ))}
                        </div>
                      )}
                    </td>
                    <td className="ub-country" title={r.country || undefined}>
                      {cty.flag(r.countryCode) && <span className="flag">{cty.flag(r.countryCode)}</span>}
                      {r.countryCode || r.country || '—'}
                    </td>
                    <td className="num" title={r.path && Number.isFinite(r.path.deg) ? `bearing ${Math.round(r.path.deg)}°` : undefined}>
                      {km(r.path)}
                    </td>
                    <td className="num">{r.max ? `${r.free}/${r.max}` : '—'}</td>
                    <td className="num">{Number.isFinite(r.snrDb) ? `${r.snrDb.toFixed(1)} dB` : '—'}</td>
                    <td className="num">{U.sessionLimit(r.sessionS)}</td>
                    <td className="ub-acts">
                      <PasswordKey row={r} saved={s} origin="public" originKey={r.publicId ?? ''} full={full} />
                      <button className="btn primary" disabled={!full} onClick={() => listenOr(row, undefined, onPassword)}>
                        Listen
                      </button>
                      {!s && (
                        <button className="btn" disabled={!full} onClick={() => void saveRow(r, 'public', r.publicId ?? '')}>
                          Save
                        </button>
                      )}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
    </>
  );
}

/** A dot's colour: the list's SNR, as its band chips (unknown: grey). */
const QUALITY_COLOUR: Record<string, string> = { poor: '#e5484d', fair: '#f5a524', good: '#46a758', excellent: '#3ec5c5' };

/** The public list on a map: a dot each where it is (by its SNR; dim when full), this station's place, and a card
 * for the one clicked (listen, save, its password). */
function InstanceMap({ rows, savedBy, full, onPassword }: { rows: U.Row[]; savedBy: (url: string) => UbersdrInstance | undefined; full: boolean; onPassword: (url: string) => void }) {
  const box = useRef<HTMLDivElement>(null);
  const map = useLeaflet(box);
  const layer = useRef<L.LayerGroup | null>(null);
  const { loc, at } = useHere();
  const [pick, setPick] = useState<string | null>(null);
  const fitted = useRef(false);
  useEffect(() => {
    if (!map) return;
    layer.current = L.layerGroup().addTo(map);
    return () => void (layer.current = null);
  }, [map]);
  const shown = useMemo(() => rows.filter(U.placed), [rows]);
  useEffect(() => {
    const m = map;
    const g = layer.current;
    if (!m || !g) return;
    g.clearLayers();
    // (the weakest first, the best on top)
    const order = [...shown].sort((a, b) => (Number.isFinite(a.snrDb) ? a.snrDb : -99) - (Number.isFinite(b.snrDb) ? b.snrDb : -99));
    for (const r of order) {
      const q = U.snrQuality(r.snrDb);
      const isFull = r.max > 0 && r.free <= 0;
      const c = L.circleMarker([r.lat, r.lon], {
        radius: r.key === pick ? 8 : 6,
        color: r.key === pick ? '#ffffff' : '#0b0d0f',
        weight: r.key === pick ? 2.5 : 1.5,
        fillColor: q ? QUALITY_COLOUR[q]! : '#8b949e',
        fillOpacity: isFull ? 0.35 : 0.95,
      });
      const bits = [
        r.callsign && r.callsign !== r.name ? r.callsign : '',
        r.location,
        r.path ? `${Math.round(r.path.km)} km` : '',
        r.max ? `${r.free}/${r.max} free` : '',
        Number.isFinite(r.snrDb) ? `SNR ${r.snrDb.toFixed(1)} dB` : '',
      ].filter(Boolean);
      c.bindTooltip(`<b>${esc(r.name)}</b><br>${esc(bits.join(' · '))}`, { direction: 'top', className: 'qrz-tip', offset: L.point(0, -4) });
      c.on('click', () => setPick(r.key));
      g.addLayer(c);
    }
    if (at) {
      const c = L.circleMarker([at.lat, at.lon], { radius: 6, color: '#0b0d0f', weight: 2, fillColor: '#e86fb0', fillOpacity: 1 });
      c.bindTooltip(`This station (${esc(loc)})`, { direction: 'top', className: 'qrz-tip' });
      g.addLayer(c);
    }
    // (fitted once, to them all: a pan or zoom after stays as filters change)
    if (!fitted.current && shown.length) {
      fitted.current = true;
      m.fitBounds(L.latLngBounds(shown.map((r) => [r.lat, r.lon] as [number, number])), { padding: [24, 24], maxZoom: 5 });
    }
  }, [map, shown, pick, at, loc]);
  const r = shown.find((x) => x.key === pick) ?? null;
  const s = r ? savedBy(r.url) : undefined;
  const row = r && s ? { ...r, saved: s.id, savedPassword: s.passwordSet } : r;
  return (
    <div className="ub-map-wrap">
      <div ref={box} className="ub-map" role="application" aria-label="Map of the public UberSDR instances" />
      {r && row && (
        <div className="ub-map-card">
          <div className="ub-map-card-head">
            <b>{r.name}</b>
            {r.callsign && r.callsign !== r.name && <span className="dim"> {r.callsign}</span>}
            <button className="btn" aria-label="Close" onClick={() => setPick(null)}>
              ×
            </button>
          </div>
          <div className="dim">
            {cty.flag(r.countryCode) && <span className="flag">{cty.flag(r.countryCode)}</span>}
            {[r.location, r.path ? `${Math.round(r.path.km)} km` : '', r.max ? `${r.free}/${r.max} free` : '', Number.isFinite(r.snrDb) ? `SNR ${r.snrDb.toFixed(1)} dB` : '', U.sessionLimit(r.sessionS)]
              .filter(Boolean)
              .join(' · ')}
          </div>
          {r.bands.length > 0 && (
            <div className="ub-bands">
              {r.bands.map((b) => (
                <span key={b.band} className={`ub-band q-${b.quality}`}>
                  {b.band.replace(/m$/, '')}
                </span>
              ))}
            </div>
          )}
          <div className="ub-acts">
            <PasswordKey row={r} saved={s} origin="public" originKey={r.publicId ?? ''} full={full} />
            <button className="btn primary" disabled={!full} onClick={() => listenOr(row, undefined, onPassword)}>
              Listen
            </button>
            {!s && (
              <button className="btn" disabled={!full} onClick={() => void saveRow(r, 'public', r.publicId ?? '')}>
                Save
              </button>
            )}
          </div>
        </div>
      )}
      {shown.length < rows.length && <span className="ub-map-note dim">{rows.length - shown.length} with no place given</span>}
    </div>
  );
}

const esc = (t: string) => t.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]!);

function ByAddress({ full, initial }: { full: boolean; initial: string }) {
  const [addr, setAddr] = useState(initial);
  const [pw, setPw] = useState('');
  const [name, setName] = useState('');
  const [busy, setBusy] = useState(false);
  const [res, setRes] = useState<UbersdrProbed | null>(null);
  const check = async () => {
    if (!addr.trim()) return;
    setBusy(true);
    try {
      const r = await uberctl.probe(addr.trim(), pw || undefined);
      setRes(r);
      if (r.description && !name) setName(r.description.name || r.description.callsign);
    } catch (e) {
      setRes({ address: addr, url: '', error: (e as Error).message, password: '' } as UbersdrProbed);
    } finally {
      setBusy(false);
    }
  };
  const d = res?.description;
  const row = res?.url && d ? { ...U.fromDescription('a', res.url, d, null), name: name || d.name || res.url } : null;
  const save = async (andListen: boolean) => {
    if (!row) return;
    setBusy(true);
    try {
      const r = await uberctl.save({ label: name, url: row.url, origin: 'manual' }, pw || undefined);
      notify(`${row.name} saved${r.note ? `: ${r.note}` : ''}`);
      if (andListen) uberctl.listen({ ...row, saved: r.id, savedPassword: !!pw }, d);
    } catch (e) {
      notify(`Not saved: ${(e as Error).message}`);
    } finally {
      setBusy(false);
    }
  };
  const plain = row?.url.startsWith('http://') && !/^http:\/\/(10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.|127\.|localhost)/.test(row.url);
  return (
    <div className="ub-add">
      <label className="rot-row">
        Address
        <input className="ub-addr" value={addr} placeholder="sdr.example.org, 192.168.1.20:8080, https://…" spellCheck={false} onChange={(e) => (setAddr(e.target.value), setRes(null))} onKeyDown={(e) => e.key === 'Enter' && void check()} />
      </label>
      <label className="rot-row" title="Its bypass password, if you have one: no time limits, and its wide I/Q. Kept on this server, sent only to that receiver.">
        Password
        <input type="password" autoComplete="off" value={pw} placeholder="optional" onChange={(e) => setPw(e.target.value)} />
      </label>
      <div className="rot-row">
        <button className="btn primary" disabled={busy || !addr.trim() || !full} onClick={() => void check()}>
          {busy ? 'Checking…' : 'Check'}
        </button>
      </div>
      {res?.error && <p className="warn-text">{res.error}</p>}
      {row && d && (
        <div className="ub-card">
          <div>
            <b>{d.name || res!.url}</b> {d.callsign && <span className="dim">{d.callsign}</span>}
          </div>
          <div className="dim">{[d.location, d.antenna].filter(Boolean).join(' · ')}</div>
          <div className="dim">
            {res!.url} · {range(row)} · {d.maxClients ? `${d.availableClients}/${d.maxClients} free` : ''} · sessions {U.sessionLimit(d.maxSessionTimeS)}
            {d.gps && ' · GPS'}
          </div>
          {res!.password === 'accepted' && <p className="ok-text">Password accepted: no time limits.</p>}
          {res!.password === 'rejected' && <p className="warn-text">The receiver says that password is wrong.</p>}
          {d.passwordOnly && !pw && <p className="warn-text">This receiver takes only its password’s holders.</p>}
          {plain && pw && <p className="warn-text">Plain http: the password crosses the internet unencrypted between this server and the receiver.</p>}
          <label className="rot-row">
            Name here
            <input value={name} maxLength={60} onChange={(e) => setName(e.target.value)} />
          </label>
          <div className="rot-row">
            <button className="btn primary" disabled={busy || !full || res!.password === 'rejected'} onClick={() => void save(true)}>
              Save and listen
            </button>
            <button className="btn" disabled={busy || !full || res!.password === 'rejected'} onClick={() => void save(false)}>
              Save
            </button>
            <button className="btn" disabled={busy || !full || !!pw || d.passwordOnly} title={pw ? 'A password needs saving (it stays on the server)' : 'Listen without saving it'} onClick={() => uberctl.listen(row, d)}>
              Just listen
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

/** The receiver's source, beside its dial: which instance, how it's doing, what will end it; and the ways back. */
export function UbersdrBadge({ r, update }: { r: ReceiverState; update: (p: Partial<ReceiverParams>) => void }) {
  const st = r.ubersdr!;
  const [now, setNow] = useState(Date.now());
  const [opts, setOpts] = useState(false);
  const box = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    const t = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(t);
  }, []);
  // (its settings close on a click elsewhere, or Escape)
  useEffect(() => {
    if (!opts) return;
    const out = (e: PointerEvent) => !box.current?.contains(e.target as Node) && setOpts(false);
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && setOpts(false);
    window.addEventListener('pointerdown', out, true);
    window.addEventListener('keydown', esc);
    return () => {
      window.removeEventListener('pointerdown', out, true);
      window.removeEventListener('keydown', esc);
    };
  }, [opts]);
  const idle = U.idleWarning(st, now);
  const end = U.nextEnd(st);
  const soon = end && end.at - now < 5 * 60_000;
  const p = r.params;
  const d: UbersdrDescription | undefined = st.description;
  const where = [d?.callsign, d?.location].filter(Boolean).join(', ');
  const cls = st.phase === Phase.LIVE ? (soon || idle !== null ? 'warn' : 'ok') : st.phase === Phase.ENDED ? 'bad' : 'wait';
  return (
    <span ref={box} className={`ub-badge ub-${cls}`} role="status" aria-label={`UberSDR receiver ${st.label}`}>
      <button className="ub-name" title={`UberSDR: ${st.label}${where ? ` (${where})` : ''}\n${st.url}${d?.antenna ? `\nAntenna: ${d.antenna}` : ''}\nClick for its settings`} onClick={() => setOpts(!opts)}>
        <span className="ub-kind">UberSDR</span> {d?.callsign || st.label}
      </button>
      <span className="ub-state" title={U.phaseText(st, now)}>
        {U.phaseText(st, now)}
      </span>
      {st.phase === Phase.ENDED && (
        <button className="btn primary" title="Connect again: a new session, the same receiver (its tuning, decoders and mix kept)" onClick={() => uberctl.resume(r.receiverId)}>
          Resume
        </button>
      )}
      {st.phase === Phase.RETRYING && (
        <button className="btn" onClick={() => uberctl.resume(r.receiverId)}>
          Retry now
        </button>
      )}
      {idle !== null && (
        <button className="btn primary" title={`The receiver lets a listener go after ${Math.round(st.sessionTimeoutS / 60)} min with no word from them`} onClick={uberctl.stillHere}>
          Still listening? ({idle} s)
        </button>
      )}
      {opts && (
        <span className="ub-opts">
          <span className="ub-opts-head">
            <b>UberSDR · {st.label}</b>
            {(where || d?.antenna) && <span className="dim">{[where, d?.antenna].filter(Boolean).join(' · ')}</span>}
            <span className="dim ub-url">{st.url}</span>
          </span>
          <label title="Hear it while you transmit: your own signal as it’s heard there (it comes back a moment late). Off: muted while transmitting, and until the receiver’s delay has passed.">
            <input type="checkbox" checked={!!p?.keepDuringTx} onChange={(e) => update({ keepDuringTx: e.target.checked })} /> Hear while transmitting
          </label>
          {p?.mode === Mode.RADE ? (
            <span className="dim" title="RADE’s signal always comes lossless: its decoder needs the samples themselves">
              Link: lossless (RADE)
            </span>
          ) : p?.mode !== Mode.IQ ? (
            <label title="How the receiver sends its audio here: lossless, or Opus (about 24 kb/s: for a slow link to this server; decoders do better on lossless)">
              Link
              <select value={p?.ubersdrOpus ? 'opus' : 'pcm'} onChange={(e) => update({ ubersdrOpus: e.target.value === 'opus' })}>
                <option value="pcm">Lossless</option>
                <option value="opus">Opus (compact)</option>
              </select>
            </label>
          ) : (
            <label title="I/Q's depth: how far under the band's own noise the rounding stays. 15 dB raises the noise floor by about what a meter can see (0.14 dB); lossless sends every bit (much more data).">
              I/Q quality
              <input
                type="range"
                min={U.MARGIN_MIN}
                max={U.MARGIN_MAX + 1}
                step={1}
                value={U.sliderOfMargin(p?.ubersdrIqMarginDb ?? U.MARGIN_DEFAULT)}
                onChange={(e) => update({ ubersdrIqMarginDb: U.marginOfSlider(Number(e.target.value)) })}
              />
              <span className="dim">{U.marginText(p?.ubersdrIqMarginDb ?? U.MARGIN_DEFAULT)}</span>
            </label>
          )}
          {d && <span className="dim">{[range({ minHz: d.minHz, maxHz: d.maxHz }), d.gps ? 'GPS' : '', st.bypassed ? 'password: no limits' : d.maxSessionTimeS ? `sessions ${U.sessionLimit(d.maxSessionTimeS)}` : ''].filter(Boolean).join(' · ')}</span>}
        </span>
      )}
    </span>
  );
}


/** A pane's tag for what it draws: an UberSDR instance's spectrum (its logo and callsign), or nothing (the radio's). */
export function PaneSource({ paneKey }: { paneKey: number }) {
  const src = useStore((s) => s.paneSources[paneKey] ?? 0);
  const st = useStore((s) => (src ? s.receivers[src]?.ubersdr : undefined));
  if (!src || !st) return null;
  const d = st.description;
  const where = [d?.location, d?.antenna].filter(Boolean).join(' · ');
  return (
    <span className="pane-ub" title={`This pane draws the spectrum of UberSDR ${st.label}${d?.callsign ? ` (${d.callsign})` : ''}${where ? `\n${where}` : ''}`}>
      <UbMark />
      {d?.callsign || st.label}
    </span>
  );
}
