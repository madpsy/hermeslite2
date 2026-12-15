// The FT QSO window's Hearing map: who hears me (PSK Reporter's spots of my call, engine/hearing.ts), on the band I'm
// on (it follows a band change), or every band, or one; over the time chosen (ten minutes at least: spots come in
// minutes late), in the modes counted. Each receiver at its grid (its country's middle without one: dashed), coloured
// by how well it heard me (its best), how lately, or by band; bigger for more spots; a ring round those heard here too
// (both ways); a pulse round one just come in. A board over the map: how many, how far, the continents, how it went
// over the time, the bands (a click shows one), and the receivers (sorted as chosen; a click shows one, and looks it up).

import { useEffect, useMemo, useRef, useState } from 'react';
import L from 'leaflet';
import * as cty from '../engine/cty';
import * as P from '../engine/prefs';
import * as Q from '../engine/qrz';
import * as H from '../engine/hearing';
import { between, toLatLon, type LatLon } from '../engine/maidenhead';
import { WAC } from '../engine/worked';
import { useStation } from '../engine/station';
import type { Qso } from '../engine/ftqsos';
import { useLeaflet } from './leafmap';
import { drawSquares, HeatLayer } from './coverage';
import { CovKey } from './CovKey';
import { square, type MapLook } from '../engine/coverage';
import * as grids from '../engine/grids';
import { drawWorking } from './mapmine';
import { SNR_STEPS, snrColour } from './FtQsos';

export type Colour = 'snr' | 'age' | 'band';
type Sort = 'new' | 'snr' | 'km' | 'n';

/** Spots without a report. */
const NO_SNR = '#7d868f';
/** How lately (newest light, older darker): minutes, colour, key. */
const AGE_STEPS: { min: number; colour: string; text: string }[] = [
  { min: 5, colour: '#e6f1ff', text: '< 5 min' },
  { min: 15, colour: '#7ab6f8', text: '5–15 min' },
  { min: 60, colour: '#2f78d8', text: '15–60 min' },
  { min: Infinity, colour: '#1d4a85', text: 'older' },
];
const ageColour = (ms: number, now: number) => AGE_STEPS.find((s) => (now - ms) / 60_000 < s.min)!.colour;
/** Each band its own colour (the ones used most); the rest one colour. */
const BAND_COLOUR: Record<string, string> = {
  '80m': '#9887ef',
  '40m': '#338ced',
  '30m': '#00a888',
  '20m': '#e76624',
  '17m': '#d28e05',
  '15m': '#e24d8b',
  '10m': '#0aac23',
};
const OTHER_BAND = '#6b737b';
const bandColour = (b: string) => BAND_COLOUR[b] ?? OTHER_BAND;
/** Just come in (live): pulsing this long. */
const FRESH_MS = 90_000;
/** The board's panels: key, name, what it is. */
export const PANELS: [string, string, string][] = [
  ['summary', 'Summary', 'How many hear me, in how many countries, the furthest; the best and median report; both ways'],
  ['continents', 'Continents', 'The continents hearing me, with how many'],
  ['directions', 'Directions', 'Which way I’m heard: receivers by bearing from here (great circle)'],
  ['distance', 'Distance', 'Receivers by distance from here'],
  ['signals', 'Signals', 'Receivers by how well they hear me'],
  ['time', 'Over time', 'Receivers hearing me through the time chosen'],
  ['bands', 'Bands', 'Receivers on each band (a click shows one)'],
  ['countries', 'Countries', 'The countries hearing me, most receivers first'],
  ['dx', 'Furthest by continent', 'The furthest receiver in each continent'],
  ['list', 'Receivers', 'Every receiver, sorted as chosen'],
];

/** Receivers listed at most. */
const LISTED = 300;

const ago = (ms: number, now: number) => {
  const s = Math.max(0, Math.round((now - ms) / 1000));
  return s < 60 ? `${s} s` : s < 3600 ? `${Math.round(s / 60)} min` : `${(s / 3600).toFixed(s < 36_000 ? 1 : 0)} h`;
};
const hhmm = (ms: number) => new Date(ms).toISOString().slice(11, 16);
const db = (v: number | null) => (v === null ? '—' : `${v > 0 ? '+' : ''}${v}`);
const median = (v: number[]) => {
  if (!v.length) return null;
  const s = [...v].sort((a, b) => a - b);
  const m = Math.floor(s.length / 2);
  return s.length % 2 ? s[m]! : Math.round((s[m - 1]! + s[m]!) / 2);
};
const bandText = (b: string) => b.replace(/(c?m)$/, ' $1');

interface Placed extends H.Hearer {
  at: LatLon;
  exact: boolean;
  km: number | null;
  deg: number | null;
  e: ReturnType<typeof cty.lookup>;
}

export function HearingMap({
  hearers,
  spots,
  bands,
  band,
  bandNow,
  pickBand,
  modes,
  spanMin,
  sinceMs,
  colour,
  paths,
  labels,
  heardHere,
  placeOf,
  working,
  look,
}: {
  hearers: H.Hearer[];
  /** The spots chosen (the board's time line). */
  spots: H.Spot[];
  /** Receivers on each band (every band). */
  bands: [string, number][];
  /** The band shown ('' every band), and the one I'm on. */
  band: string;
  bandNow: string;
  pickBand: (b: 'now' | 'all' | string) => void;
  modes: H.Modes;
  spanMin: number;
  sinceMs: number;
  colour: Colour;
  paths: boolean;
  labels: boolean;
  /** Stations heard here (decoded) on the band, and how well. */
  heardHere: Map<string, number>;
  placeOf: (call: string, grid: string) => { at: LatLon; exact: boolean } | null;
  working: Qso[];
  /** Markers, or a coverage look. */
  look: MapLook;
}) {
  const box = useRef<HTMLDivElement>(null);
  const map = useLeaflet(box);
  const layer = useRef<L.LayerGroup | null>(null);
  const me = useStation();
  const st = H.useHearing();
  const fitted = useRef('');
  const [fitNow, setFitNow] = useState(0);
  const [sel, setSel] = useState<string | null>(null);
  const selRef = useRef(setSel);
  const [sort, setSort] = useState(() => P.get('hearSort'));
  const putSort = (v: Sort) => (P.put('hearSort', v), setSort(v));
  const [panelList, setPanelList] = useState(() => P.get('hearPanels'));
  const panels = useMemo(() => new Set(panelList.split(',')), [panelList]);
  const putPanel = (k: string, on: boolean) => {
    const v = PANELS.map((x) => x[0])
      .filter((x) => (x === k ? on : panels.has(x)))
      .join(',');
    P.put('hearPanels', v);
    setPanelList(v);
  };
  const [boardOn, setBoardOn] = useState(() => P.get('hearBoard'));
  const putBoardOn = (v: boolean) => (P.put('hearBoard', v), setBoardOn(v));
  const [choosing, setChoosing] = useState(false);
  const now = Date.now();
  const here = me.locator ? toLatLon(me.locator) : null;

  const placed = useMemo(() => {
    const out: Placed[] = [];
    for (const h of hearers) {
      const p = placeOf(h.call, h.grid);
      if (!p) continue;
      const path = here ? between(here, p.at) : null;
      out.push({
        ...h,
        at: p.at,
        exact: p.exact,
        km: path ? Math.round(path.km) : null,
        deg: path ? Math.round(path.deg) : null,
        e: cty.lookup(h.call),
      });
    }
    return out;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [hearers, placeOf, here?.lat, here?.lon]);
  const where = useMemo(() => new Map(placed.map((p) => [p.call, p] as const)), [placed]);
  const colourOf = (p: H.Hearer) =>
    colour === 'age'
      ? ageColour(p.lastMs, now)
      : colour === 'band'
        ? bandColour(
            p.bands.length === 1
              ? p.bands[0]!
              : (H.chosenSpots(spots, { band: '', modes, sinceMs })
                  .filter((s) => s.rx === p.call)
                  .pop()?.band ?? ''),
          )
        : p.best === null
          ? NO_SNR
          : snrColour(p.best);

  useEffect(() => {
    if (!map) return;
    layer.current = L.layerGroup().addTo(map);
    return () => void (layer.current = null);
  }, [map]);
  // (the coverage looks: each receiver at its locator, with its best report of me)
  const heat = useRef(new HeatLayer());
  const cov = useMemo(() => placed.map((p) => ({ call: p.call, grid: p.grid || grids.gridOf(p.call), snr: p.best })), [placed]);
  const unplaced = useMemo(() => cov.filter((p) => !square(p.grid)).length, [cov]);

  useEffect(() => {
    const m = map;
    const g = layer.current;
    if (!m || !g) return;
    g.clearLayers();
    const pts: [number, number][] = [];
    const info = st.info;
    // (the weakest first, the best heard on top; the one chosen above all)
    const order = [...placed].sort((a, b) => (a.call === sel ? 1 : b.call === sel ? -1 : (a.best ?? -99) - (b.best ?? -99)));
    if (here && paths) {
      // (fainter the more there are: a few stand out, hundreds stay a haze under the dots)
      const faint = order.length > 300 ? 0.12 : order.length > 100 ? 0.2 : 0.35;
      for (const p of order) {
        const on = p.call === sel;
        g.addLayer(
          L.polyline(Q.greatCircle(here, p.at), {
            color: on ? '#ffffff' : colourOf(p),
            weight: on ? 2.5 : 1.2,
            opacity: on ? 0.95 : faint,
            dashArray: p.exact ? undefined : '4 6',
            interactive: false,
            className: on ? 'hr-path-on' : '',
          }),
        );
      }
    }
    const pick = (call: string) => {
      selRef.current(call);
      Q.clicked(call);
    };
    if (look === 'heat') {
      if (!m.hasLayer(heat.current)) heat.current.addTo(m);
      heat.current.setPoints(cov);
    } else if (m.hasLayer(heat.current)) m.removeLayer(heat.current);
    if (look === 'squares') drawSquares(g, cov, pick, labels);
    for (const p of order) {
      const on = p.call === sel;
      const c = colourOf(p);
      const both = heardHere.get(p.call);
      // (a coverage look: the squares say it all (the one picked marked); on the heat map, small dots where the
      // receivers are)
      if (look !== 'markers') {
        pts.push([p.at.lat, p.at.lon]);
        if (look === 'squares' && !on) continue;
      }
      const r = look === 'heat' && !on ? 2.5 : 4 + Math.min(4, Math.sqrt(p.n) - 1);
      const dot =
        look === 'heat' && !on
          ? L.circleMarker([p.at.lat, p.at.lon], { radius: r, color: '#0b0d0f', weight: 0.8, fillColor: '#ffffff', fillOpacity: p.exact ? 0.9 : 0.35 })
          : L.circleMarker([p.at.lat, p.at.lon], {
              radius: on ? r + 2 : r,
              color: both !== undefined || on ? '#ffffff' : '#0b0d0f',
              weight: both !== undefined || on ? 2 : 1.2,
              dashArray: p.exact ? undefined : '2 3',
              fillColor: c,
              fillOpacity: p.exact ? 0.95 : 0.35,
            });
      const i = info.get(p.call);
      const kit = i ? [i.rig, i.antenna, i.decoder].filter(Boolean).join(' · ') : '';
      const text = [
        `<b>${p.call}</b>${p.e ? ` · ${p.e.name}` : ''}`,
        `best ${db(p.best)} dB · last ${db(p.last)} dB, ${ago(p.lastMs, now)} ago · ${p.n} spot${p.n === 1 ? '' : 's'}`,
        `${p.grid || 'no grid: placed by country'}${p.km !== null ? ` · ${p.km.toLocaleString('en-GB')} km at ${p.deg}°` : ''} · ${p.bands.map(bandText).join(', ')} · ${p.modes.join(', ')}`,
        ...(both !== undefined ? [`heard here too: ${db(both)} dB (both ways)`] : []),
        ...(kit ? [kit] : []),
      ].join('<br>');
      dot.bindTooltip(labels && !on ? p.call : text, {
        permanent: labels || on,
        direction: 'top',
        className: `qrz-tip${on ? ' wk-sel-tip' : ''}`,
        offset: L.point(0, -4),
      });
      if (labels && !on) dot.on('mouseover', () => dot.setTooltipContent(text)).on('mouseout', () => dot.setTooltipContent(p.call));
      dot.on('click', () => pick(p.call));
      g.addLayer(dot);
      // (just come in: a ring going out)
      if (p.gotMs && now - p.gotMs < FRESH_MS && look === 'markers')
        g.addLayer(
          L.marker([p.at.lat, p.at.lon], {
            icon: L.divIcon({
              className: '',
              html: `<span class="hr-fresh" style="--hr-c:${c}"></span>`,
              iconSize: [r * 2 + 4, r * 2 + 4],
              iconAnchor: [r + 2, r + 2],
            }),
            interactive: false,
            keyboard: false,
          }),
        );
      pts.push([p.at.lat, p.at.lon]);
    }
    drawWorking(g, working, here, placeOf);
    if (here) {
      const c = L.circleMarker([here.lat, here.lon], {
        radius: 6,
        color: '#0b0d0f',
        weight: 2,
        fillColor: '#e86fb0',
        fillOpacity: 1,
      });
      c.bindTooltip(me.call || 'You', {
        direction: 'top',
        className: 'qrz-tip',
      });
      g.addLayer(c);
    }
    // (fitted when the band or the view changes, or asked; not at each new spot)
    const want = `${band}|${fitNow}|${pts.length ? 1 : 0}`;
    if (fitted.current !== want) {
      fitted.current = want;
      if (pts.length) m.fitBounds(L.latLngBounds(here ? [...pts, [here.lat, here.lon]] : pts), { padding: [30, 30], maxZoom: 6 });
      else m.setView(here ? [here.lat, here.lon] : [30, 0], here ? 4 : 2);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [map, placed, labels, paths, colour, sel, heardHere, st.info, working, band, fitNow, me.call, look, cov]);

  useEffect(() => {
    if (sel) box.current?.parentElement?.querySelector(`.hr-row[data-call="${CSS.escape(sel)}"]`)?.scrollIntoView({ block: 'nearest' });
  }, [sel]);

  const show = (call: string) => {
    setSel(call);
    Q.clicked(call);
    const p = where.get(call);
    if (!map || !p) return;
    const z = Math.max(map.getZoom(), 4);
    const board = box.current?.parentElement?.querySelector('.hr-board')?.getBoundingClientRect().width ?? 0;
    map.setView(map.unproject(map.project([p.at.lat, p.at.lon], z).add([board / 2, 0]), z));
  };

  // the board's figures
  const countries = new Set(placed.map((p) => p.e?.name).filter(Boolean));
  const conts = new Map<string, number>();
  for (const p of placed) if (p.e) conts.set(p.e.continent, (conts.get(p.e.continent) ?? 0) + 1);
  const far = placed.reduce<Placed | null>((a, p) => (p.km !== null && p.exact && (!a || p.km > (a.km ?? 0)) ? p : a), null);
  const best = placed.reduce<Placed | null>((a, p) => (p.best !== null && (!a || p.best > (a.best ?? -99)) ? p : a), null);
  const med = median(placed.map((p) => p.best).filter((v): v is number => v !== null));
  const both = placed.filter((p) => heardHere.has(p.call)).length;
  const stepMs = Math.max(60_000, Math.ceil((spanMin * 60_000) / 40 / 60_000) * 60_000);
  const line = useMemo(() => H.overTime(spots, { band: '', modes, sinceMs }, Date.now(), stepMs), [spots, modes, sinceMs, stepMs]);
  const lineMax = Math.max(1, ...line.map((l) => l.n));
  const bandMax = Math.max(1, ...bands.map((b) => b[1]));
  const list = useMemo(() => {
    const k: Record<Sort, (a: Placed, b: Placed) => number> = {
      new: (a, b) => b.lastMs - a.lastMs,
      snr: (a, b) => (b.best ?? -99) - (a.best ?? -99),
      km: (a, b) => (b.km ?? -1) - (a.km ?? -1),
      n: (a, b) => b.n - a.n,
    };
    return [...placed].sort(k[sort]);
  }, [placed, sort]);
  const rose = useMemo(() => H.sectors(placed), [placed]);
  const topCountries = useMemo(() => {
    const by = new Map<
      string,
      {
        name: string;
        iso2: string;
        calls: string[];
        best: number | null;
        far: Placed;
      }
    >();
    for (const p of placed) {
      if (!p.e) continue;
      let c = by.get(p.e.name);
      if (!c)
        by.set(
          p.e.name,
          (c = {
            name: p.e.name,
            iso2: p.e.iso2,
            calls: [],
            best: null,
            far: p,
          }),
        );
      c.calls.push(p.call);
      if (p.best !== null && (c.best === null || p.best > c.best)) c.best = p.best;
      if ((p.km ?? -1) > (c.far.km ?? -1)) c.far = p;
    }
    return [...by.values()].sort((a, b) => b.calls.length - a.calls.length || (b.best ?? -99) - (a.best ?? -99)).slice(0, 12);
  }, [placed]);
  const farBy = useMemo(() => {
    const m = new Map<string, Placed>();
    for (const p of placed) if (p.e && p.km !== null && p.exact && (!m.has(p.e.continent) || p.km > m.get(p.e.continent)!.km!)) m.set(p.e.continent, p);
    return m;
  }, [placed]);
  // (what's had: from the hours before, else from when the window opened)
  const had = st.back === 'done' ? st.backFrom : st.startedMs;
  const short = had > sinceMs + 60_000;

  return (
    <div className="ftq-mapwrap">
      <div ref={box} className="qrz-map ftq-map hr-map" aria-label={`A map of the stations hearing ${me.call || 'me'}`} />
      {!boardOn ? (
        <button type="button" className="btn hr-board-show" title="Show the board: the figures, the receivers" onClick={() => putBoardOn(true)}>
          Board
        </button>
      ) : (
        <div className="wk-board hr-board">
          <div className="wk-head">
            <span className="wk-title hr-title">
              Hearing {me.call || 'me'}
              <i
                className={`hr-state hr-${st.status}`}
                title={
                  st.status === 'live'
                    ? 'Live from PSK Reporter'
                    : st.status === 'retrying'
                      ? `PSK Reporter: ${st.error || 'not connected'}; again in ${Math.max(0, Math.round((st.retryAt - now) / 1000))} s`
                      : st.status === 'connecting'
                        ? 'Connecting to PSK Reporter'
                        : 'Not connected'
                }
              />
              <span className="hr-tools">
                <button type="button" className={`hr-tool ${choosing ? 'on' : ''}`} title="What the board shows" aria-expanded={choosing} onClick={() => setChoosing((c) => !c)}>
                  ⚙
                </button>
                <button type="button" className="hr-tool" title="Hide the board (the map alone)" onClick={() => putBoardOn(false)}>
                  ✕
                </button>
              </span>
            </span>
            <span className="wk-sub">
              {band ? bandText(band) : 'All bands'}
              {band && band === bandNow ? ' (on now)' : ''} · {modes === 'ft' ? 'FT8 + FT4' : 'any mode'} · last {spanMin < 60 ? `${spanMin} min` : `${spanMin / 60} h`}
            </span>
            {short && <span className="wk-sub hr-warn">{`Spots from ${hhmm(had)} UTC only${st.back === 'failed' ? ' (PSK Reporter’s earlier ones couldn’t be had)' : ''}`}</span>}
            {st.status === 'retrying' && <span className="wk-sub hr-warn">{`PSK Reporter: ${st.error || 'not connected'}`}</span>}
          </div>
          {choosing && (
            <div className="hr-choose" role="group" aria-label="What the board shows">
              {PANELS.map(([k, t, title]) => (
                <label key={k} title={title}>
                  <input type="checkbox" checked={panels.has(k)} onChange={(e) => putPanel(k, e.target.checked)} />
                  {t}
                </label>
              ))}
            </div>
          )}
          {panels.has('summary') && (
            <>
              <div className="wk-stats">
                <div title="Receivers hearing me">
                  <b>{placed.length}</b>
                  <span>Stations</span>
                </div>
                <div title={[...countries].sort().join(', ')}>
                  <b>{countries.size}</b>
                  <span>Countries</span>
                </div>
                <div title={far ? `${far.call}, ${far.grid}${far.deg !== null ? `, ${far.deg}° ${H.pointOf(far.deg)}` : ''}` : 'No receiver with a grid'}>
                  <b>{far ? (far.km! >= 10_000 ? `${Math.round(far.km! / 1000)}k` : far.km!.toLocaleString('en-GB')) : '—'}</b>
                  <span>Furthest km</span>
                </div>
              </div>
              <div className="hr-facts">
                {best ? (
                  <span title="The best report of me">
                    Best <b>{db(best.best)}</b> {best.call}
                  </span>
                ) : null}
                {med !== null ? (
                  <span title="Half the receivers heard me better than this (each at its best)">
                    Median <b>{db(med)}</b>
                  </span>
                ) : null}
                {both ? (
                  <span title="Receivers that hear me and I hear (decoded here): a QSO could go both ways">
                    Both ways <b>{both}</b>
                  </span>
                ) : null}
              </div>
            </>
          )}
          {panels.has('continents') && (
            <div className="wk-conts" title="Continents hearing me (lit), with how many receivers">
              {WAC.map((c) => (
                <span key={c} className={conts.has(c) ? 'on' : ''} title={`${cty.CONTINENTS[c]}: ${conts.get(c) ?? 0}`}>
                  {c}
                  {conts.has(c) ? <sub>{conts.get(c)}</sub> : null}
                </span>
              ))}
            </div>
          )}
          {panels.has('directions') && placed.length > 0 && <Rose sectors={rose} onPick={show} />}
          {panels.has('distance') && placed.length > 0 && (
            <Bars
              title="Distance"
              note="Receivers by distance from here (km)"
              rows={H.byDistance(placed).map((ps, i) => ({
                label: H.kmStepText(i),
                n: ps.length,
                tip: ps
                  .slice(0, 12)
                  .map((p) => p.call)
                  .join(', '),
                colour: '#338ced',
              }))}
              trim
            />
          )}
          {panels.has('signals') && placed.length > 0 && (
            <Bars
              title="Signals"
              note="Receivers by how well they hear me (each at its best, dB)"
              rows={H.bySignal(placed).map((ps, i) => ({
                label: H.snrBinText(i),
                n: ps.length,
                tip: ps
                  .slice(0, 12)
                  .map((p) => p.call)
                  .join(', '),
                colour: snrColour(H.SNR_BINS[i] === -Infinity ? -30 : H.SNR_BINS[i]!),
              }))}
            />
          )}
          {panels.has('time') && (
            <div className="hr-sec" title={`Receivers hearing me in each ${stepMs / 60_000} min, every band (the last minutes fill in as spots come)`}>
              <span className="hr-sec-h">Over time</span>
              <svg className="hr-line" viewBox={`0 0 ${line.length} 30`} preserveAspectRatio="none" role="img" aria-label="Receivers hearing me over the time chosen">
                {line.map((l, i) => (
                  <rect key={l.t} x={i + 0.1} width={0.8} y={30 - (l.n / lineMax) * 30} height={(l.n / lineMax) * 30} fill="#338ced">
                    <title>{`${hhmm(l.t)} UTC: ${l.n} receiver${l.n === 1 ? '' : 's'}${l.best !== null ? `, best ${db(l.best)} dB` : ''}`}</title>
                  </rect>
                ))}
              </svg>
              <span className="hr-axis">
                <span>{hhmm(sinceMs)}</span>
                <span>now</span>
              </span>
            </div>
          )}
          {panels.has('bands') && bands.length > 0 && (
            <div className="hr-sec">
              <span className="hr-sec-h">
                Bands
                <button type="button" className={`hr-link ${band ? '' : 'on'}`} onClick={() => pickBand('all')} title="Every band at once">
                  all
                </button>
                {bandNow && band !== bandNow ? (
                  <button type="button" className="hr-link" onClick={() => pickBand('now')} title="The band I’m on (follows a band change)">
                    on now
                  </button>
                ) : null}
              </span>
              {bands.map(([b, n]) => (
                <button
                  key={b}
                  type="button"
                  className={`hr-band ${b === band ? 'on' : ''}`}
                  title={`${n} receiver${n === 1 ? '' : 's'} on ${bandText(b)}: click to show it`}
                  onClick={() => pickBand(b === bandNow ? 'now' : b)}
                >
                  <span className="hr-band-n">{bandText(b)}</span>
                  <span className="hr-bar">
                    <i
                      style={{
                        width: `${(n / bandMax) * 100}%`,
                        background: colour === 'band' ? bandColour(b) : undefined,
                      }}
                    />
                  </span>
                  <span className="hr-band-c">{n}</span>
                </button>
              ))}
            </div>
          )}
          {panels.has('countries') && placed.length > 0 && (
            <div className="hr-sec">
              <span className="hr-sec-h">Countries</span>
              <div className="hr-table">
                {topCountries.map((c) => (
                  <button key={c.name} type="button" className="hr-trow" title={`${c.calls.slice(0, 12).join(', ')}${c.calls.length > 12 ? '…' : ''}`} onClick={() => show(c.far.call)}>
                    <span className="flag">{cty.flag(c.iso2)}</span>
                    <span className="hr-tname">{c.name}</span>
                    <span className="hr-tn">{c.calls.length}</span>
                    <span className="hr-tdb">{db(c.best)}</span>
                  </button>
                ))}
              </div>
            </div>
          )}
          {panels.has('dx') && placed.length > 0 && (
            <div className="hr-sec">
              <span className="hr-sec-h">Furthest by continent</span>
              <div className="hr-table">
                {WAC.filter((c) => farBy.has(c)).map((c) => {
                  const p = farBy.get(c)!;
                  return (
                    <button key={c} type="button" className="hr-trow hr-dx" title={`${p.e?.name ?? ''} · ${p.grid} · ${db(p.best)} dB`} onClick={() => show(p.call)}>
                      <span className="hr-tc">{c}</span>
                      <span className="hr-tname">{p.call}</span>
                      <span className="hr-tn">{p.km!.toLocaleString('en-GB')} km</span>
                      <span className="hr-tdb">{p.deg !== null ? H.pointOf(p.deg) : ''}</span>
                    </button>
                  );
                })}
              </div>
            </div>
          )}
          {panels.has('list') && (
            <>
              <div className="wk-need-h hr-list-h">
                Receivers
                <span className="hr-sort" role="radiogroup" aria-label="Sort by">
                  {(
                    [
                      ['new', 'Newest', 'The latest spot first'],
                      ['snr', 'dB', 'The best heard first'],
                      ['km', 'km', 'The furthest first'],
                      ['n', 'Spots', 'Those with most spots of me first'],
                    ] as const
                  ).map(([k, t, title]) => (
                    <button key={k} type="button" role="radio" aria-checked={sort === k} className={sort === k ? 'on' : ''} title={title} onClick={() => putSort(k)}>
                      {t}
                    </button>
                  ))}
                </span>
              </div>
              <div className="wk-need hr-list">
                {list.slice(0, LISTED).map((p) => {
                  const i = st.info.get(p.call);
                  const kit = i ? [i.rig, i.antenna, i.decoder].filter(Boolean).join(' · ') : '';
                  const two = heardHere.get(p.call);
                  return (
                    <button
                      key={p.call}
                      type="button"
                      data-call={p.call}
                      className={`hr-row${sel === p.call ? ' wk-on' : ''}${p.gotMs && now - p.gotMs < FRESH_MS ? ' hr-new' : ''}`}
                      style={{ ['--wk-c' as string]: colourOf(p) }}
                      title={`${p.e?.name ?? 'unknown country'}${p.grid ? ` · ${p.grid}` : ''}${p.km !== null ? ` · ${p.km.toLocaleString('en-GB')} km at ${p.deg}°` : ''} · ${p.n} spot${p.n === 1 ? '' : 's'}, last ${db(p.last)} dB ${ago(p.lastMs, now)} ago${two !== undefined ? `\nHeard here too: ${db(two)} dB` : ''}${kit ? `\n${kit}` : ''}`}
                      onClick={() => show(p.call)}
                    >
                      <span className="flag">{p.e ? cty.flag(p.e.iso2) : ''}</span>
                      <span className="wk-call">
                        {p.call}
                        {two !== undefined ? <b className="hr-two">⇄</b> : null}
                      </span>
                      <span className="hr-db">{db(p.best)}</span>
                      <span className="hr-km">{p.km === null ? '' : `${p.exact ? '' : '≈'}${p.km.toLocaleString('en-GB')}`}</span>
                      <span className="hr-dir">{p.deg === null ? '' : H.pointOf(p.deg)}</span>
                      <span className="hr-ago">{ago(p.lastMs, now)}</span>
                    </button>
                  );
                })}
                {list.length > LISTED && <p className="dim">{`and ${list.length - LISTED} more on the map`}</p>}
                {!list.length && (
                  <p className="dim">
                    {st.status === 'off'
                      ? 'Not connected.'
                      : st.back === 'waiting'
                        ? 'Asking PSK Reporter…'
                        : `Nobody has reported hearing ${me.call || 'me'} ${band ? `on ${bandText(band)} ` : ''}in this time.`}
                  </p>
                )}
              </div>
            </>
          )}
        </div>
      )}
      <div className="ftq-key">
        {look !== 'markers' && <CovKey look={look} unplaced={unplaced} />}
        {look === 'markers' && colour === 'snr' &&
          [...SNR_STEPS, { colour: NO_SNR, text: 'no report' }].map((s) => (
            <span key={s.text}>
              <i style={{ background: s.colour }} />
              {s.text}
            </span>
          ))}
        {look === 'markers' && colour === 'age' &&
          AGE_STEPS.map((s) => (
            <span key={s.text}>
              <i style={{ background: s.colour }} />
              {s.text}
            </span>
          ))}
        {look === 'markers' && colour === 'band' &&
          [...new Set(placed.flatMap((p) => p.bands))]
            .sort((a, b) => parseFloat(b) - parseFloat(a))
            .map((b) => (
              <span key={b}>
                <i style={{ background: bandColour(b) }} />
                {bandText(b)}
              </span>
            ))}
        {look === 'markers' && (
          <>
            <span>
              <i className="hr-ring" />
              Heard here too
            </span>
            <span>
              <i className="hollow dashed" />
              Placed by country
            </span>
          </>
        )}
        <span className="hr-credit" title="The spots of me, live">
          Data from PSK Reporter by Philip Gladstone. Live spots from mqtt.pskreporter.info by Tom Fanning M0LTE.
        </span>
        <button type="button" className="btn" title="Fit the map to what's shown" onClick={() => setFitNow((n) => n + 1)}>
          Fit
        </button>
      </div>
    </div>
  );
}

/** Receivers by bearing: a wedge each way, longer for more; the way heard most named. */
function Rose({ sectors, onPick }: { sectors: ReturnType<typeof H.sectors<H.Placed & { e: unknown }>>; onPick: (call: string) => void }) {
  const max = Math.max(1, ...sectors.map((s) => s.n));
  const total = sectors.reduce((a, s) => a + s.n, 0);
  const top = sectors.reduce((a, s) => (s.n > a.n ? s : a), sectors[0]!);
  const R = 52;
  const wedge = (i: number, r: number) => {
    const a0 = ((i * 22.5 - 10) * Math.PI) / 180;
    const a1 = ((i * 22.5 + 10) * Math.PI) / 180;
    const p = (a: number, rr: number) => `${(Math.sin(a) * rr).toFixed(2)} ${(-Math.cos(a) * rr).toFixed(2)}`;
    return `M ${p(a0, 5)} L ${p(a0, r)} A ${r} ${r} 0 0 1 ${p(a1, r)} L ${p(a1, 5)} A 5 5 0 0 0 ${p(a0, 5)} Z`;
  };
  return (
    <div className="hr-sec">
      <span className="hr-sec-h">
        Directions
        {total ? <em>{`most ${top.point} · ${Math.round((top.n / total) * 100)}%`}</em> : null}
      </span>
      <svg className="hr-rose" viewBox="-66 -66 132 132" role="img" aria-label={`Receivers by bearing: most toward ${top.point}`}>
        {[0.5, 1].map((f) => (
          <circle key={f} r={5 + (R - 5) * f} className="hr-rose-ring" />
        ))}
        {sectors.map((s, i) =>
          s.n ? (
            <path key={s.point} d={wedge(i, 5 + (R - 5) * Math.sqrt(s.n / max))} className="hr-rose-w" style={{ opacity: 0.45 + 0.55 * (s.n / max) }} onClick={() => s.far && onPick(s.far.call)}>
              <title>{`${s.point}: ${s.n} receiver${s.n === 1 ? '' : 's'}${s.best !== null ? `, best ${db(s.best)} dB` : ''}${s.far ? `, furthest ${s.far.call} ${s.far.km?.toLocaleString('en-GB')} km (click: show it)` : ''}`}</title>
            </path>
          ) : null,
        )}
        {(['N', 'E', 'S', 'W'] as const).map((t, i) => (
          <text key={t} className="hr-rose-t" x={[0, 61, 0, -61][i]} y={[-57, 3, 63, 3][i]}>
            {t}
          </text>
        ))}
      </svg>
    </div>
  );
}

/** Rows of bars: a label, a bar, a count; `trim`: empty rows at the ends left out. */
function Bars({ title, note, rows, trim }: { title: string; note: string; rows: { label: string; n: number; tip: string; colour: string }[]; trim?: boolean }) {
  let r = rows;
  if (trim) {
    const a = r.findIndex((x) => x.n > 0);
    const b = r.length - 1 - [...r].reverse().findIndex((x) => x.n > 0);
    r = a < 0 ? [] : r.slice(a, b + 1);
  }
  const max = Math.max(1, ...r.map((x) => x.n));
  return (
    <div className="hr-sec" title={note}>
      <span className="hr-sec-h">{title}</span>
      {r.map((x) => (
        <div key={x.label} className="hr-band hr-static" title={x.n ? `${x.label}: ${x.n} — ${x.tip}${x.n > 12 ? '…' : ''}` : `${x.label}: none`}>
          <span className="hr-band-n">{x.label}</span>
          <span className="hr-bar">
            <i style={{ width: `${(x.n / max) * 100}%`, background: x.colour }} />
          </span>
          <span className="hr-band-c">{x.n}</span>
        </div>
      ))}
    </div>
  );
}
