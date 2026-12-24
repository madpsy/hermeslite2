// The DXpeditions panel: the announced DX operations on the air now (or every one announced: "Show all"), each with
// what it needs of us (a new entity, bands not yet worked), whether it uploads to LoTW, where it is and on what beam,
// its bands and modes and how far into its run it is; a row opens it (its map from here, the announcement in full,
// "Look up"), and "Map" puts every one listed on a map. The list is the server's (engine/dxped.ts).

import { useEffect, useMemo, useRef, useState } from 'react';
import L from 'leaflet';
import { create } from 'zustand';
import * as D from '../engine/dxped';
import * as cty from '../engine/cty';
import * as LB from '../engine/logbook';
import * as LF from '../engine/logfields';
import * as P from '../engine/prefs';
import { toLatLon, type LatLon } from '../engine/maidenhead';
import { useStation } from '../engine/station';
import { useStore } from '../store';
import { LotwMark } from './FtCells';
import { openLookup, QrzMap } from './Qrz';
import { WantStar } from './Watching';
import { useLeaflet } from './leafmap';
import { showPlace } from './openctl';

/** Rows before "Show more", and how many each adds: a side panel is narrow, and a row is two lines. */
const PAGE = 5;
/** Relative dates move on this often (every date is a whole day). */
const TICK_MS = 60_000;

/** (`rows`: those the panel listed, `all`: whether it listed every one announced) */
type Open = ({ kind: 'one'; e: D.Dxped } | { kind: 'map' } | { kind: 'list' }) & { rows: D.Dxped[]; all: boolean };

/** The dialog open over the page (one operation, the map of those listed, or all of them listed). */
const useDx = create<{ open: Open | null }>(() => ({ open: null }));
const show = (open: Open | null) => useDx.setState({ open });

/** What the rows are read against: our locator, what the logbooks have worked, the spans we can tune, the time. */
function useContext() {
  const station = useStation();
  const idx = LB.useLog((s) => s.lookup.idx);
  // (cty.dat's arrival changes what the calls are)
  const [ctyIn, setCtyIn] = useState(() => cty.entities().length > 0);
  useEffect(() => cty.onReady(() => setCtyIn(true)), []);
  const xvtrs = useStore((s) => s.radios.find((r) => r.radioId === s.bound)?.transverters);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const iv = window.setInterval(() => setNow(Date.now()), TICK_MS);
    return () => window.clearInterval(iv);
  }, []);
  const worked = useMemo(() => (ctyIn ? D.workedEntities(idx) : new Map()), [idx, ctyIn]);
  const spans = useMemo<[number, number][]>(() => [D.HL2_HZ, ...(xvtrs ?? []).map((x): [number, number] => [x.rfHz, x.rfHz + x.widthHz])], [xvtrs]);
  return { station, worked, spans, now, ctyIn };
}
type Ctx = ReturnType<typeof useContext>;

/** What we need of it, as a badge: NEW (its entity never worked), the bands not worked yet, nothing. */
function NeedMark({ e, p, ctx }: { e: D.Dxped; p: D.Place; ctx: Ctx }) {
  const n = D.need(p, e.bands, ctx.worked);
  if (n.kind === 'new') return <span className="wk dxp-new" title={`A new one: ${p.country} isn't in any logbook`}>NEW</span>;
  if (n.kind === 'bands')
    return (
      <span className="wk dxp-band" title={`${p.country} is needed on ${n.bands.join(' ')}`}>
        {n.bands.length === 1 ? n.bands[0] : `${n.bands.length} bands`}
      </span>
    );
  return null;
}

/** Whether its call is in the logbooks already (as the decoders mark a call). */
function CallMark({ call }: { call: string }) {
  const m = LB.useMark(call, '', '');
  return m ? (
    <span className={`wk wk-${m}`} title={`${call}: ${LF.MARK_TITLE[m]}`}>
      {LF.MARK_LABEL[m]}
    </span>
  ) : null;
}

function Row({ e, ctx, onOpen }: { e: D.Dxped; ctx: Ctx; onOpen: (e: D.Dxped) => void }) {
  const p = D.place(e, ctx.station.locator);
  const live = D.isActive(e, ctx.now);
  const listen = D.listenFor(e);
  const reach = D.inRange(e.bands, ctx.spans);
  const flag = cty.flag(p.iso2);
  const detail = [D.bandLabel(e.bands), (e.modes ?? []).join(' ')].filter(Boolean).join(' · ');
  const title = [
    e.announcedAs ? `${e.call}, announced as ${e.announcedAs}` : `${e.call}${listen.known ? '' : ': a prefix; no call announced yet'}`,
    p.country,
    e.dates,
    e.bands?.length ? `Bands: ${e.bands.join(' ')}` : '',
    e.modes?.length ? `Modes: ${e.modes.join(' ')}` : '',
    D.beamLabel(p),
    reach ? '' : 'None of its bands can be tuned here',
    'Click for more and a map',
  ]
    .filter(Boolean)
    .join('\n');
  return (
    <button type="button" className={`dxp-row${live ? ' is-live' : ''}${reach ? '' : ' out'}`} title={title} onClick={() => onOpen(e)}>
      <span className="dxp-line">
        <span className="dxp-call">
          {listen.call}
          {listen.more > 0 && <em className="dxp-pfx">+{listen.more}</em>}
          {!listen.known && <em className="dxp-pfx">prefix</em>}
        </span>
        {listen.known && <CallMark call={e.call} />}
        {listen.known && <LotwMark call={e.call} />}
        <NeedMark e={e} p={p} ctx={ctx} />
        <span className="dxp-where">
          {flag && <span className="flag">{flag}</span>}
          {e.entity}
        </span>
      </span>
      <span className="dxp-line dim">
        <span className="dxp-detail">{detail}</span>
        <span className="dxp-when">{D.runLabel(e, ctx.now)}</span>
      </span>
    </button>
  );
}

export function DxpedPanel() {
  const st = D.useFeed();
  const ctx = useContext();
  const [all, setAll] = useState(() => P.get('dxpedAll'));
  const [shown, setShown] = useState(PAGE);
  const rows = useMemo(() => D.visible(st.entries, all, ctx.now), [st.entries, all, ctx.now]);
  const note = D.notice(st, ctx.now);
  const page = rows.slice(0, shown);
  const open = (e: D.Dxped) => show({ kind: 'one', e, rows, all });
  return (
    <section className="rxp dxp-panel" aria-label="DXpeditions">
      <div className="dxp-head">
        <span className="dim">{st.loading ? 'Asking…' : st.loaded ? `${rows.length} ${all ? 'announced' : 'on the air'}` : ''}</span>
        <label
          title={all ? 'Every announcement, those not started yet too: untick for those on the air now' : 'Those on the air now: tick for every announcement, months ahead'}
        >
          <input
            type="checkbox"
            checked={all}
            onChange={(ev) => {
              P.put('dxpedAll', ev.target.checked);
              setAll(ev.target.checked);
              setShown(PAGE);
            }}
          />
          Show all
        </label>
      </div>
      {note && <p className={`dxp-note ${note.tone === 'warn' ? 'warn-text' : 'dim'}`}>{note.text}</p>}
      {!rows.length && !st.loading && !note && <p className="dim dxp-note">{all ? 'Nothing announced.' : 'No DXpeditions on the air now.'}</p>}
      {page.length > 0 && (
        <div className="dxp-list">
          {page.map((e) => (
            <Row key={D.key(e)} e={e} ctx={ctx} onOpen={open} />
          ))}
        </div>
      )}
      {rows.length > 0 && (
        <div className="dxp-foot">
          {rows.length > shown && (
            <button className="btn" onClick={() => setShown((n) => n + PAGE)}>
              Show more
            </button>
          )}
          {shown > PAGE && (
            <button className="btn" onClick={() => setShown(PAGE)}>
              Show less
            </button>
          )}
          <span className="grow" />
          <button className="btn" title="Every one listed on a map" onClick={() => show({ kind: 'map', rows, all })}>
            Map
          </button>
          <button className="btn" title={all ? 'Every announced operation, in one list' : 'Every operation on the air now, in one list'} onClick={() => show({ kind: 'list', rows, all })}>
            All…
          </button>
        </div>
      )}
    </section>
  );
}

/** A line of the details; nothing when it's not known. */
function Fact({ label, children }: { label: string; children: React.ReactNode }) {
  if (children == null || children === '' || children === false) return null;
  return (
    <>
      <dt>{label}</dt>
      <dd>{children}</dd>
    </>
  );
}

/** Every one given, on a map (each called by its call); a click opens that one. */
function AllMap({ rows, ctx, onPick }: { rows: D.Dxped[]; ctx: Ctx; onPick: (e: D.Dxped) => void }) {
  const box = useRef<HTMLDivElement>(null);
  const map = useLeaflet(box);
  const pick = useRef(onPick);
  pick.current = onPick;
  const here = toLatLon(ctx.station.locator);
  const points = useMemo(() => rows.map((e) => ({ e, p: D.place(e, ctx.station.locator) })).filter((x) => x.p.at), [rows, ctx.station.locator, ctx.ctyIn]);
  useEffect(() => {
    if (!map) return;
    const g = L.layerGroup().addTo(map);
    for (const { e, p } of points) {
      const at = p.at!;
      L.circleMarker([at.lat, at.lon], { radius: 6, color: '#0b0d0f', weight: 2, fillColor: D.isActive(e) ? '#4ec98a' : '#e86fb0', fillOpacity: 1 })
        .bindTooltip(e.call, { permanent: true, direction: 'top', className: 'qrz-tip' })
        .on('click', () => pick.current(e))
        .addTo(g);
    }
    if (here)
      L.circleMarker([here.lat, here.lon], { radius: 5, color: '#0b0d0f', weight: 2, fillColor: '#6aa9ff', fillOpacity: 1 })
        .bindTooltip(ctx.station.call || 'You', { direction: 'top', className: 'qrz-tip' })
        .addTo(g);
    const all: LatLon[] = [...points.map((x) => x.p.at!), ...(here ? [here] : [])];
    if (all.length) map.fitBounds(L.latLngBounds(all.map((a) => [a.lat, a.lon] as [number, number])), { padding: [30, 30], maxZoom: 5 });
    else map.setView([20, 0], 2);
    return () => void g.remove();
  }, [map, points, here?.lat, here?.lon, ctx.station.call]);
  return (
    <>
      <div ref={box} className="qrz-map dxp-map" aria-label="A map of the DXpeditions listed" />
      <p className="dim dxp-note">
        {points.length} of {rows.length} placed{points.length < rows.length ? ' (the rest name nowhere known)' : ''}. Green: on the air now.
      </p>
    </>
  );
}

function One({ e, ctx }: { e: D.Dxped; ctx: Ctx }) {
  const p = D.place(e, ctx.station.locator);
  const listen = D.listenFor(e);
  const n = D.need(p, e.bands, ctx.worked);
  const reach = D.inRange(e.bands, ctx.spans);
  const site = D.websiteOf(e);
  const here = toLatLon(ctx.station.locator);
  const workedOn = [...(ctx.worked.get(p.country) ?? [])].join(' ');
  return (
    <>
      {p.at ? <QrzMap there={p.at} here={here} call={listen.call} me={ctx.station.call} /> : <p className="dim dxp-note">Nowhere known for {listen.call}.</p>}
      {p.at && <p className="dim dxp-note">Placed {D.placedBy(e, p)}.</p>}
      <dl className="dxp-facts">
        <Fact label="Dates">{e.dates}</Fact>
        <Fact label="Bands">{(e.bands ?? []).join(' ')}</Fact>
        <Fact label="Modes">{(e.modes ?? []).join(' ')}</Fact>
        <Fact label="Beam">{D.beamLabel(p)}</Fact>
        <Fact label="Needed">
          {n.kind === 'new' ? `A new one: ${p.country} isn't in any logbook` : n.kind === 'bands' ? `On ${n.bands.join(' ')}` : n.kind === 'none' ? 'No: worked on every band it announces' : ''}
        </Fact>
        <Fact label="Worked on">{workedOn}</Fact>
        <Fact label="Grid">{e.grid}</Fact>
        <Fact label="IOTA">{e.iota}</Fact>
        <Fact label="Announced as">{e.announcedAs}</Fact>
        <Fact label="Also on">{(e.operatingCalls ?? []).slice(1).join(' ')}</Fact>
        <Fact label="Also as">{(e.alsoCalls ?? []).join(' ')}</Fact>
        <Fact label="QSL">{e.qsl}</Fact>
        <Fact label="Announced by">{e.source}</Fact>
        <Fact label="Reach">{reach ? null : 'None of its bands can be tuned here'}</Fact>
        {!listen.known && <Fact label="Call">{`${e.call} is the entity's prefix: the announcement doesn't say what call will be used`}</Fact>}
      </dl>
      {e.info && <p className="dxp-info">{e.info}</p>}
      {site && (
        <a className="btn" href={site} target="_blank" rel="noopener noreferrer">
          The operation’s own page ↗
        </a>
      )}
    </>
  );
}

/** The dialog: one operation, the map, or the whole list. */
export function DxpedDialog() {
  const open = useDx((s) => s.open);
  if (!open) return null;
  return <Dialog open={open} />;
}

function Dialog({ open }: { open: Open }) {
  const ctx = useContext();
  useEffect(() => {
    const esc = (ev: KeyboardEvent) => ev.key === 'Escape' && show(null);
    window.addEventListener('keydown', esc);
    return () => window.removeEventListener('keydown', esc);
  }, []);
  const e = open.kind === 'one' ? open.e : null;
  const p = e ? D.place(e, ctx.station.locator) : null;
  const flag = p ? cty.flag(p.iso2) : '';
  const live = e ? D.isActive(e, ctx.now) : false;
  const heading = e ? D.listenFor(e).call : open.kind === 'map' ? 'DXpeditions on the map' : open.all ? 'Every announced operation' : 'On the air now';
  return (
    <div className="picker-wrap" onClick={(ev) => ev.target === ev.currentTarget && show(null)}>
      <section className="picker dxp" role="dialog" aria-label={e ? `${heading}: an announced DX operation` : heading}>
        <header>
          <h2>{heading}</h2>
          {e && p && (
            <span className="dim">
              {flag && <span className="flag">{flag}</span>}
              {p.country}
            </span>
          )}
          {e && <span className={live ? 'dxp-state is-live' : 'dxp-state dim'}>{live ? 'On the air' : D.runLabel(e, ctx.now)}</span>}
          <span className="grow" />
          {e && p?.known && <WantStar entity={p.country} />}
          {e && (
            <button className="btn" disabled={e.prefixOnly} title={e.prefixOnly ? 'No call to look up yet' : `Look ${e.call} up`} onClick={() => openLookup(e.call)}>
              Look up
            </button>
          )}
          {e && p?.at && (
            <button
              className="btn"
              title={`Which bands are open to ${p.country || 'them'} now, and when the others open`}
              onClick={() => {
                show(null);
                showPlace({ label: e.prefixOnly ? p.country : e.call, where: p.at!, source: D.placedBy(e, p).replace(/^from /, ''), flag: p.iso2 });
              }}
            >
              When?
            </button>
          )}
          {open.kind !== 'list' && (
            <button
              className="btn"
              title={open.kind === 'map' ? 'Back to the list' : 'Every one listed, on a map'}
              onClick={() => show({ kind: open.kind === 'map' ? 'list' : 'map', rows: open.rows, all: open.all })}
            >
              {open.kind === 'map' ? 'List' : 'Map'}
            </button>
          )}
          <button className="btn" aria-label="Close" onClick={() => show(null)}>
            ✕
          </button>
        </header>
        <div className="dxp-body">
          {e && <One e={e} ctx={ctx} />}
          {open.kind === 'map' && <AllMap rows={open.rows} ctx={ctx} onPick={(x) => show({ kind: 'one', e: x, rows: open.rows, all: open.all })} />}
          {open.kind === 'list' &&
            (open.rows.length ? (
              <div className="dxp-list dxp-list-all">
                {open.rows.map((x) => (
                  <Row key={D.key(x)} e={x} ctx={ctx} onOpen={(y) => show({ kind: 'one', e: y, rows: open.rows, all: open.all })} />
                ))}
              </div>
            ) : (
              <p className="dim dxp-note">Nothing to show.</p>
            ))}
          <p className="dim dxp-note">From NG3K’s Announced DX Operations (ng3k.com), through the server, every 6 hours.</p>
        </div>
      </section>
    </div>
  );
}
