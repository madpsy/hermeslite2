// The FT QSO window's Worked map: what the logbook has worked on the band, as its 4-character squares lit on the map
// (brighter for more QSOs) over the Maidenhead fields, and the stations heard now that would be new, pulsing (a
// country not worked on the band, else a square), each with its great circle from here. A scoreboard over the map:
// the countries, squares and continents worked (with how many countries in each), the furthest square, the countries
// worked most and fewest (a click shows one), and the needed stations (a click shows one on the map). A needed
// station calling CQ now (its newest decode a CQ of the last 2 minutes) is marked green: a double-click on it, in the
// list or on the map, answers it as a double-click in its decoder's window does.

import { useEffect, useMemo, useRef, useState } from 'react';
import { BoardButton, BoardClose, useBoard } from './MapBoard';
import L from 'leaflet';
import * as cty from '../engine/cty';
import * as Q from '../engine/qrz';
import { between, toLatLon, type LatLon } from '../engine/maidenhead';
import * as MS from '../engine/mapstats';
import { CountryRanks } from './CountryRanks';
import type { Heard } from '../engine/ftqsos';
import { WAC, gridBounds, modesText, type Needed, type Worked, type WorkedModes } from '../engine/worked';
import { useStation } from '../engine/station';
import { modsOf, type Mod } from '../engine/ftseq';
import { useLeaflet } from './leafmap';
import { drawWorking } from './mapmine';
import type { Qso } from '../engine/ftqsos';

const TILE = '#2fe0c8';
const NEED_DXCC = '#ff4fd8';
const NEED_GRID = '#ffb020';
const HEARD = '#7d868f';
/** Needed stations listed at most. */
const LISTED = 40;

const ago = (ms: number, now: number) => {
  const s = Math.max(0, Math.round((now - ms) / 1000));
  return s < 60 ? `${s} s` : `${Math.round(s / 60)} min`;
};

export function WorkedMap({
  worked,
  needed,
  heard,
  band,
  modes,
  cqOnly,
  answerable,
  answer,
  book,
  labels,
  placeOf,
  working,
}: {
  worked: Worked | null;
  needed: Needed<Heard>[];
  heard: Heard[];
  band: string;
  modes: WorkedModes;
  cqOnly: boolean;
  /** The needed stations calling CQ now (a double-click answers). */
  answerable: Set<string>;
  /** Their CQ answered (false: no longer answerable). */
  answer: (call: string, mods: Mod[]) => boolean;
  book: string;
  labels: boolean;
  placeOf: (call: string, grid: string) => { at: LatLon; exact: boolean } | null;
  /** The stations I'm working now. */
  working: Qso[];
}) {
  const box = useRef<HTMLDivElement>(null);
  const map = useLeaflet(box);
  const layer = useRef<L.LayerGroup | null>(null);
  const me = useStation();
  const fitted = useRef('');
  const [fitNow, setFitNow] = useState(0);
  const [boardOn, putBoardOn] = useBoard('workedBoard');
  // (the station last answered, flashed: n restarts it)
  const [answered, setAnswered] = useState<{ call: string; n: number } | null>(null);
  // (the station clicked, in the list or on the map: its pin targeted and labelled, its row outlined)
  const [sel, setSel] = useState<string | null>(null);
  const selRef = useRef(setSel);
  const doAnswer = (call: string, mods: Mod[]) => {
    if (answer(call, mods)) setAnswered((a) => ({ call, n: (a?.n ?? 0) + 1 }));
  };
  const answerRef = useRef(doAnswer);
  answerRef.current = doAnswer;
  const now = Date.now();
  // (where each needed station is drawn: the list's clicks fly there)
  const where = useMemo(() => new Map(needed.map((n) => [n.heard.call, placeOf(n.heard.call, n.grid)] as const)), [needed, placeOf]);

  useEffect(() => {
    if (!map) return;
    layer.current = L.layerGroup().addTo(map);
    return () => void (layer.current = null);
  }, [map]);

  useEffect(() => {
    const m = map;
    const g = layer.current;
    if (!m || !g) return;
    g.clearLayers();
    const pts: [number, number][] = [];
    // the Maidenhead fields (20° by 10°), faintly
    for (let lon = -180; lon <= 180; lon += 20)
      g.addLayer(
        L.polyline(
          [
            [-90, lon],
            [90, lon],
          ],
          { color: TILE, weight: 1, opacity: 0.1, interactive: false },
        ),
      );
    for (let lat = -80; lat <= 80; lat += 10)
      g.addLayer(
        L.polyline(
          [
            [lat, -180],
            [lat, 180],
          ],
          { color: TILE, weight: 1, opacity: 0.1, interactive: false },
        ),
      );
    // the squares worked
    for (const [sq, x] of worked?.grids ?? []) {
      const b = gridBounds(sq);
      if (!b) continue;
      const r = L.rectangle(b, { color: TILE, weight: 1, opacity: 0.85, fillColor: TILE, fillOpacity: 0.22 + 0.08 * Math.min(x.n - 1, 5), className: 'wk-tile' });
      r.bindTooltip(`${sq} · ${x.n} QSO${x.n === 1 ? '' : 's'} · ${x.calls.slice(0, 6).join(', ')}${x.calls.length > 6 ? '…' : ''}`, { sticky: true, className: 'qrz-tip' });
      g.addLayer(r);
      pts.push(b[0], b[1]);
    }
    // the squares needed, where a needed station is heard
    const needSquares = new Set(needed.filter((n) => n.grid && !worked?.grids.has(n.grid)).map((n) => n.grid));
    for (const sq of needSquares) {
      const b = gridBounds(sq);
      if (b) g.addLayer(L.rectangle(b, { color: NEED_GRID, weight: 1.5, opacity: 0.9, dashArray: '3 3', fillColor: NEED_GRID, fillOpacity: 0.1, className: 'wk-need-tile', interactive: false }));
    }
    // the other stations heard (nothing new), small and dim
    const isNeeded = new Set(needed.map((n) => n.heard.call));
    for (const h of heard) {
      if (isNeeded.has(h.call)) continue;
      const p = placeOf(h.call, h.grid);
      if (!p) continue;
      const c = L.circleMarker([p.at.lat, p.at.lon], { radius: 3, color: HEARD, weight: 1, opacity: 0.6, fillColor: HEARD, fillOpacity: 0.45, dashArray: p.exact ? undefined : '2 2' });
      c.bindTooltip(`${h.call} · ${h.snr} dB · worked`, { direction: 'top', className: 'qrz-tip' });
      c.on('click', () => Q.clicked(h.call));
      g.addLayer(c);
    }
    // the needed ones: a path from here, and a pulsing pin
    const here = me.locator ? toLatLon(me.locator) : null;
    for (const n of [...needed].reverse()) {
      const p = where.get(n.heard.call);
      if (!p) continue;
      const colour = n.need === 'dxcc' ? NEED_DXCC : NEED_GRID;
      const cq = answerable.has(n.heard.call);
      const on = sel === n.heard.call;
      if (here) g.addLayer(L.polyline(Q.greatCircle(here, p.at), { color: on ? '#ffffff' : colour, weight: on ? 2.5 : 1.5, opacity: on ? 0.95 : 0.55, dashArray: '4 8', className: 'wk-path', interactive: false }));
      const pin = L.marker([p.at.lat, p.at.lon], {
        icon: L.divIcon({ className: cq ? 'wk-pin-cq' : '', html: `<span class="wk-pin wk-${n.need}${p.exact ? '' : ' wk-rough'}${cq ? ' wk-cq' : ''}${on ? ' wk-sel' : ''}"><i></i>${on ? '<s></s>' : ''}</span>${cq ? '<b class="wk-pin-tag">CQ</b>' : ''}`, iconSize: [16, 16], iconAnchor: [8, 8] }),
        zIndexOffset: (n.need === 'dxcc' ? 1000 : 500) + (cq ? 2000 : 0) + (on ? 5000 : 0),
      });
      const what = n.need === 'dxcc' ? `new country${n.newContinent ? ' and continent' : ''}: ${n.country}` : `new square: ${n.grid}`;
      pin.bindTooltip(labels || on ? n.heard.call : `${n.heard.call} · ${what} · ${n.heard.snr} dB · ${n.grid || 'no square heard'}${cq ? ' · calling CQ: double-click to answer' : ''}`, { permanent: labels || on, direction: 'top', className: `qrz-tip${on ? ' wk-sel-tip' : ''}`, offset: L.point(0, on ? -14 : -8) });
      pin.on('click', () => {
        selRef.current(n.heard.call);
        Q.clicked(n.heard.call);
      });
      if (cq)
        pin.on('dblclick', (e) => {
          L.DomEvent.stop(e);
          answerRef.current(n.heard.call, modsOf(e.originalEvent));
        });
      g.addLayer(pin);
      pts.push([p.at.lat, p.at.lon]);
    }
    drawWorking(g, working, here, placeOf);
    if (here) {
      const c = L.circleMarker([here.lat, here.lon], { radius: 6, color: '#0b0d0f', weight: 2, fillColor: '#e86fb0', fillOpacity: 1 });
      c.bindTooltip(me.call || 'You', { direction: 'top', className: 'qrz-tip' });
      g.addLayer(c);
    }
    // (fitted when shown, or asked; not at each update)
    const want = `${band}|${fitNow}`;
    if (fitted.current !== want) {
      fitted.current = want;
      if (pts.length) m.fitBounds(L.latLngBounds(here ? [...pts, [here.lat, here.lon]] : pts), { padding: [30, 30], maxZoom: 5 });
      else m.setView(here ? [here.lat, here.lon] : [30, 0], 2);
    }
  }, [map, worked, needed, heard, where, labels, me.locator, me.call, band, fitNow, placeOf, answerable, sel, working]);

  // (a station picked on the map: its row brought into view)
  useEffect(() => {
    if (sel) box.current?.parentElement?.querySelector(`.wk-row[data-call="${CSS.escape(sel)}"]`)?.scrollIntoView({ block: 'nearest' });
  }, [sel]);

  const flyTo = (call: string) => {
    setSel(call);
    Q.clicked(call);
    const p = where.get(call);
    if (!map || !p) return;
    // (to the middle of what the scoreboard leaves open)
    const z = Math.max(map.getZoom(), 5);
    const board = box.current?.parentElement?.querySelector('.wk-board')?.getBoundingClientRect().width ?? 0;
    const c = map.unproject(map.project([p.at.lat, p.at.lon], z).add([board / 2, 0]), z);
    map.flyTo(c, z, { duration: 0.8 });
  };
  const newConts = new Set(needed.filter((n) => n.newContinent).map((n) => n.continent));
  // (the board's figures: countries by QSOs; the furthest square worked; the stations)
  const ranked = useMemo(() => (worked ? MS.rankCountries([...worked.countries], { entity: ([name, c]) => ({ name, iso2: c.iso2, continent: c.continent }), weight: ([, c]) => c.n }) : []), [worked]);
  const ctyPer = useMemo(() => MS.perContinent(ranked), [ranked]);
  const furthest = useMemo(() => {
    const here = me.locator ? toLatLon(me.locator) : null;
    if (!worked || !here) return null;
    let f: { grid: string; call: string; km: number } | null = null;
    for (const [g, w] of worked.grids) {
      const at = toLatLon(g);
      const km = at ? between(here, at).km : -1;
      if (at && (!f || km > f.km)) f = { grid: g, call: w.calls[0] ?? '', km };
    }
    return f;
  }, [worked, me.locator]);
  const stations = useMemo(() => (worked ? new Set([...worked.countries.values()].flatMap((c) => c.calls)).size : 0), [worked]);
  // (a country picked: its middle, beside the board)
  const showCountry = (name: string, call: string) => {
    const e = cty.lookup(call);
    if (!map || !e || e.name !== name) return;
    const z = Math.max(Math.min(map.getZoom(), 4), 3);
    const board = box.current?.parentElement?.querySelector('.wk-board')?.getBoundingClientRect().width ?? 0;
    map.flyTo(map.unproject(map.project([e.lat, e.lon], z).add([board / 2, 0]), z), z, { duration: 0.8 });
  };
  const dxcc = needed.filter((n) => n.need === 'dxcc').length;

  return (
    <div className="ftq-mapwrap">
      <div ref={box} className="qrz-map ftq-map wk-map" aria-label="A map of the squares worked, and the stations heard that would be new" />
      <BoardButton on={boardOn} put={putBoardOn} />
      <div className="wk-board" hidden={!boardOn}>
        <div className="wk-head">
          <span className="wk-title hr-title">
            Worked
            <span className="hr-tools">
              <BoardClose put={putBoardOn} />
            </span>
          </span>
          <span className="wk-sub">
            {band || 'All bands'} · {modesText(modes)} · {book || 'no logbook'}
            {cqOnly ? ' · CQ only' : ''}
          </span>
        </div>
        {worked ? (
          <>
            <div className="wk-stats">
              <div title={[...worked.countries.keys()].sort().join(', ')}>
                <b>{worked.countries.size}</b>
                <span>DXCC</span>
              </div>
              <div title="4-character grid squares">
                <b>{worked.grids.size}</b>
                <span>Squares</span>
              </div>
              <div title="QSOs counted">
                <b>{worked.qsos}</b>
                <span>QSOs</span>
              </div>
            </div>
            {(furthest || stations > 0) && (
              <div className="hr-facts">
                {furthest && (
                  <span title={`The furthest square worked: ${furthest.grid}${furthest.call ? `, ${furthest.call}` : ''} (from the middle of the square)`}>
                    Furthest <b>{Math.round(furthest.km).toLocaleString('en-GB')} km</b> {furthest.call || furthest.grid}
                  </span>
                )}
                {stations > 0 && (
                  <span title="Different stations worked">
                    Stations <b>{stations}</b>
                  </span>
                )}
              </div>
            )}
            <div className="wk-conts" title="Continents worked on this band (lit), with how many countries in each; pulsing: a station heard on one not worked">
              {WAC.map((c) => (
                <span key={c} className={`${worked.continents.has(c) ? 'on' : ''} ${newConts.has(c) ? 'new' : ''}`} title={`${cty.CONTINENTS[c]}: ${ctyPer.get(c) ?? 0} countr${ctyPer.get(c) === 1 ? 'y' : 'ies'}`}>
                  {c}
                  {ctyPer.has(c) ? <sub>{ctyPer.get(c)}</sub> : null}
                </span>
              ))}
            </div>
            <CountryRanks
              title="Countries"
              ranked={ranked}
              unit="QSOs"
              extra={(c) => c.continent}
              extraTip="in"
              onPick={(c) => showCountry(c.name, c.pick[1].calls[0] ?? '')}
              pickTip={(c) => `${c.pick[1].calls.length} station${c.pick[1].calls.length === 1 ? '' : 's'}: ${c.pick[1].calls.slice(0, 8).join(', ')}${c.pick[1].calls.length > 8 ? '…' : ''}\nClick: show it`}
            />
            <div className="wk-need-h">
              {cqOnly ? 'Needed, calling CQ' : 'Needed now'}
              <span>
                {answerable.size ? (
                  <em className="wk-cqn" title="Calling CQ now: double-click one to answer">
                    {answerable.size} CQ
                  </em>
                ) : null}
                {dxcc ? <em className="wk-dxcc">{dxcc} DXCC</em> : null}
                {needed.length - dxcc ? <em className="wk-grid">{needed.length - dxcc} square{needed.length - dxcc === 1 ? '' : 's'}</em> : null}
              </span>
            </div>
            <div className="wk-need">
              {needed.slice(0, LISTED).map((n) => {
                const cq = answerable.has(n.heard.call);
                const flash = answered?.call === n.heard.call ? ` wk-answered${answered.n % 2}` : '';
                return (
                  <button
                    key={n.heard.call}
                    type="button"
                    data-call={n.heard.call}
                    className={`wk-row wk-${n.need}${cq ? ' wk-cq' : ''}${sel === n.heard.call ? ' wk-on' : ''}${flash}`}
                    title={`${n.country || 'unknown country'}${n.grid ? ` · ${n.grid}` : ''} · last heard ${ago(n.heard.lastMs, now)} ago · ${n.heard.last}${cq ? '\nCalling CQ: double-click to answer (Shift: Tx frequency too, Ctrl: both, Alt: without Enable Tx)' : ''}`}
                    onClick={() => flyTo(n.heard.call)}
                    onDoubleClick={(e) => {
                      e.preventDefault();
                      if (cq) doAnswer(n.heard.call, modsOf(e));
                    }}
                  >
                    <span className="flag">{n.iso2 ? cty.flag(n.iso2) : ''}</span>
                    <span className="wk-call">
                      {n.heard.call}
                      {cq ? <b className="wk-cqb">CQ</b> : null}
                    </span>
                    <span className="wk-sq">{n.grid}</span>
                    <span className="wk-snr">{n.heard.snr}</span>
                    <span className="wk-tag">{n.need === 'dxcc' ? (n.newContinent ? 'NEW CONT' : 'NEW DXCC') : 'NEW SQ'}</span>
                  </button>
                );
              })}
              {needed.length > LISTED && <p className="dim">{`and ${needed.length - LISTED} more on the map`}</p>}
              {!needed.length && <p className="dim">{cqOnly ? 'Nothing new calling CQ in this time.' : 'Nothing new heard in this time.'}</p>}
            </div>
          </>
        ) : (
          <p className="dim">No logbook in use: choose one in the Log window.</p>
        )}
      </div>
      <div className="ftq-key">
        <span>
          <i className="sq" style={{ background: TILE }} />
          Square worked
        </span>
        <span>
          <i className="sq dashed" style={{ borderColor: NEED_GRID }} />
          Square needed
        </span>
        <span>
          <i style={{ background: NEED_DXCC }} />
          New country
        </span>
        <span>
          <i style={{ background: NEED_GRID }} />
          New square
        </span>
        <span>
          <i className="cq" />
          Calling CQ: double-click to answer
        </span>
        {working.length > 0 && (
          <span>
            <i style={{ background: '#ff3b47' }} />
            Working now
          </span>
        )}
        <span>
          <i style={{ background: HEARD }} />
          Heard, nothing new
        </span>
        <button type="button" className="btn" title="Fit the map to what's shown" onClick={() => setFitNow((n) => n + 1)}>
          Fit
        </button>
      </div>
    </div>
  );
}
