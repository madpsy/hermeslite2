// The skimmer's map, in a window of its own: one dot a station, by the band it was last heard on, drawn on a canvas
// and only what changed redrawn, every two seconds at most and not while the window can't be seen. Or the stations as
// a table, newest first. (The QSOs window has the great circles and who works whom.)

import { useEffect, useMemo, useRef, useState } from 'react';
import L from 'leaflet';
import * as cty from '../engine/cty';
import * as P from '../engine/prefs';
import * as Q from '../engine/qrz';
import * as grids from '../engine/grids';
import * as windows from '../engine/windows';
import { fromStation, toLatLon } from '../engine/maidenhead';
import type { Heard } from '../engine/skim/heard';
import { BANDS, MODES, MODE } from '../engine/skim/modes';
import { skimmer } from '../engine/skim/skimmer';
import { useStation } from '../engine/station';
import { Call, placeOf } from './FtQsos';
import { useLeaflet } from './leafmap';
import { useCtyIn } from './PlaceFilters';

export const SKIM_WIN = 'skimmap';

export function openSkimMap(): void {
  windows.open(SKIM_WIN, { size: { w: 900, h: 640 }, at: P.get('skimMapWin'), onMoved: (g) => P.put('skimMapWin', g) });
}

const SPANS = [15, 30, 60, 120, 240, 720, 1440];
const spanText = (m: number) => (m < 60 ? `${m} min` : `${m / 60} h`);
const hhmm = (ms: number) => new Date(ms).toISOString().slice(11, 16);
const REDRAW_MS = 2000;
const ROWS = 500;

/** A colour a band (the map's key, which switches them). */
export const BAND_COLOUR: Record<string, string> = {
  '160': '#b8a7ff',
  '80': '#7b6cf0',
  '60': '#2f6fd0',
  '40': '#58a8ff',
  '30': '#2fc4c4',
  '20': '#e8c23a',
  '17': '#6fcf5a',
  '15': '#d08a4a',
  '12': '#f2766b',
  '10': '#f070c0',
};

/** A station: its records (a band and mode each), newest first. */
export interface Station {
  call: string;
  by: Heard[];
}

/** The records within the time, on the bands and in the modes wanted, by station, newest first. */
export function stations(all: readonly Heard[], from: number, not: readonly string[]): Station[] {
  const m = new Map<string, Station>();
  for (const h of all) {
    if (h.at < from || not.includes(h.band) || not.includes(h.mode)) continue;
    const s = m.get(h.call);
    if (s) s.by.push(h);
    else m.set(h.call, { call: h.call, by: [h] });
  }
  for (const s of m.values()) s.by.sort((a, b) => b.at - a.at);
  return [...m.values()].sort((a, b) => b.by[0]!.at - a.by[0]!.at);
}

export function SkimMapWindow() {
  const box = useRef<HTMLDivElement>(null);
  const [view, setView] = useState(() => P.get('skimMapView'));
  const [span, setSpan] = useState(() => P.get('skimMapSpan'));
  const [not, setNot] = useState(() => P.get('skimMapNot'));
  const [seen, setSeen] = useState(0);
  useCtyIn();
  // (looked at every two seconds: redrawn if anyone new was heard, or every 20 s for those too old by now)
  useEffect(() => {
    let was = skimmer().heard.version;
    let at = Date.now();
    const t = window.setInterval(() => {
      const v = skimmer().heard.version;
      if (box.current?.ownerDocument.visibilityState === 'hidden') return;
      if (v === was && Date.now() - at < 20_000) return;
      was = v;
      at = Date.now();
      setSeen((n) => n + 1);
    }, REDRAW_MS);
    return () => window.clearInterval(t);
  }, []);
  const from = Date.now() - span * 60_000;
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const list = useMemo(() => stations(skimmer().heard.all(), from, not), [seen, span, not]);
  const counts = useMemo(() => {
    const c: Record<string, number> = {};
    const modes = not.filter((x) => !BANDS.includes(x));
    for (const s of stations(skimmer().heard.all(), from, modes)) for (const b of new Set(s.by.map((h) => h.band))) c[b] = (c[b] ?? 0) + 1;
    return c;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [seen, span, not]);
  const flip = (k: string) => {
    const n = not.includes(k) ? not.filter((x) => x !== k) : [...not, k];
    P.put('skimMapNot', n);
    setNot(n);
  };
  return (
    <div className="ftq" ref={box}>
      <div className="ftq-bar">
        <div className="seg" role="radiogroup" aria-label="Show">
          {(
            [
              ['map', 'Map', 'The stations heard, by the band they were last heard on'],
              ['table', 'Stations', 'The stations heard, newest first'],
            ] as const
          ).map(([k, t, title]) => (
            <button key={k} type="button" role="radio" aria-checked={view === k} className={`btn ${view === k ? 'on' : ''}`} title={title} onClick={() => (P.put('skimMapView', k), setView(k))}>
              {t}
            </button>
          ))}
        </div>
        <label className="ftq-field" title="How far back to look">
          Last
          <select value={span} onChange={(e) => (P.put('skimMapSpan', Number(e.target.value)), setSpan(Number(e.target.value)))}>
            {(SPANS.includes(span) ? SPANS : [...SPANS, span].sort((a, b) => a - b)).map((m) => (
              <option key={m} value={m}>
                {spanText(m)}
              </option>
            ))}
          </select>
        </label>
        {MODES.map((m) => (
          <label key={m.id} className="dec-check" title={`Stations heard in ${m.name}`}>
            <input type="checkbox" checked={!not.includes(m.id)} onChange={() => flip(m.id)} />
            {m.name}
          </label>
        ))}
        <span className="ftq-count">{`${list.length.toLocaleString('en-GB')} station${list.length === 1 ? '' : 's'}`}</span>
      </div>
      <div className="ftq-key">
        <div className="skim-bands" role="group" aria-label="Bands">
          {BANDS.map((b) => (
            <button key={b} type="button" aria-pressed={!not.includes(b)} title={`${not.includes(b) ? 'Show' : 'Leave out'} ${b} m`} onClick={() => flip(b)}>
              <i style={{ background: BAND_COLOUR[b] }} />
              {b} m · {counts[b] ?? 0}
            </button>
          ))}
        </div>
      </div>
      {list.length === 0 && <p className="dim ftq-empty">{skimmer().get().state === 'off' ? 'The skimmer is off (its panel, on the left, turns it on).' : 'No stations heard in this time.'}</p>}
      {view === 'table' ? <Table list={list} /> : <Dots list={list} />}
    </div>
  );
}

const where = (h: Heard) => h.grid || grids.gridOf(h.call);

function tipOf(s: Station): string {
  const h = s.by[0]!;
  const e = cty.lookup(s.call);
  const g = s.by.map(where).find(Boolean) ?? '';
  const p = g ? fromStation(g) : null;
  return [
    `<b>${s.call}</b>${e ? ` · ${e.name}` : ''}${g ? ` · ${g}` : ' · placed by country'}${p ? ` · ${Math.round(p.km).toLocaleString('en-GB')} km` : ''}`,
    ...s.by.slice(0, 8).map((x) => `${x.band} m ${MODE[x.mode].name} · ${x.snr} dB${x.best > x.snr ? ` (best ${x.best})` : ''} · ${hhmm(x.at)} · ${x.count}×`),
    ...(s.by.length > 8 ? [`and ${s.by.length - 8} more`] : []),
  ].join(h ? '<br>' : '');
}

function Dots({ list }: { list: Station[] }) {
  const box = useRef<HTMLDivElement>(null);
  const map = useLeaflet(box);
  const me = useStation();
  // The dots there are, and what each was drawn from: only those that changed are touched.
  const drawn = useRef(new Map<string, { m: L.CircleMarker; as: string; s: { now: Station } }>());
  const layer = useRef<{ g: L.LayerGroup; r: L.Canvas } | null>(null);
  const fitted = useRef(false);
  useEffect(() => {
    if (!map) return;
    const r = L.canvas({ padding: 0.3 });
    layer.current = { g: L.layerGroup().addTo(map), r };
    drawn.current = new Map();
    fitted.current = false;
    return () => void (layer.current = null);
  }, [map]);
  useEffect(() => {
    const l = layer.current;
    if (!map || !l) return;
    const pts: [number, number][] = [];
    const want = new Set<string>();
    // (the oldest first, the newest on top)
    for (let i = list.length - 1; i >= 0; i--) {
      const s = list[i]!;
      const grid = s.by.map(where).find(Boolean) ?? '';
      const p = placeOf(s.call, grid);
      if (!p) continue;
      want.add(s.call);
      const at: [number, number] = [p.at.lat, p.at.lon];
      pts.push(at);
      const colour = BAND_COLOUR[s.by[0]!.band]!;
      const as = `${at[0]},${at[1]},${colour},${p.exact}`;
      const had = drawn.current.get(s.call);
      if (had && had.as === as) {
        had.s.now = s;
        continue;
      }
      if (had) l.g.removeLayer(had.m);
      const cur = { now: s };
      const m = L.circleMarker(at, { renderer: l.r, radius: 4.5, color: p.exact ? '#0b0d0f' : colour, weight: 1.5, fillColor: colour, fillOpacity: p.exact ? 0.95 : 0.2 });
      m.bindTooltip(() => tipOf(cur.now), { direction: 'top', className: 'qrz-tip', offset: L.point(0, -4) });
      m.on('click', () => Q.clicked(s.call));
      l.g.addLayer(m);
      drawn.current.set(s.call, { m, as, s: cur });
    }
    for (const [call, d] of drawn.current) {
      if (want.has(call)) continue;
      l.g.removeLayer(d.m);
      drawn.current.delete(call);
    }
    // (fitted once, to the first stations there are; then it's the operator's)
    const here = me.locator ? toLatLon(me.locator) : null;
    if (!fitted.current) {
      if (pts.length) {
        fitted.current = true;
        map.fitBounds(L.latLngBounds(here ? [...pts, [here.lat, here.lon]] : pts), { padding: [30, 30], maxZoom: 6 });
      } else map.setView(here ? [here.lat, here.lon] : [30, 0], 2);
    }
  }, [map, list, me.locator]);
  // Here.
  useEffect(() => {
    const at = me.locator ? toLatLon(me.locator) : null;
    if (!map || !at) return;
    const c = L.circleMarker([at.lat, at.lon], { radius: 6, color: '#0b0d0f', weight: 2, fillColor: '#ffffff', fillOpacity: 1 });
    c.bindTooltip(me.call || 'You', { direction: 'top', className: 'qrz-tip' });
    c.addTo(map);
    return () => void c.remove();
  }, [map, me.locator, me.call]);
  return (
    <div className="ftq-mapwrap">
      <div ref={box} className="qrz-map ftq-map" aria-label="A map of the stations the skimmer has heard" />
      <div className="ftq-key">
        <span>
          <i style={{ background: '#ffffff' }} />
          You
        </span>
        <span>
          <i className="hollow" />
          Placed by country (no grid heard)
        </span>
      </div>
    </div>
  );
}

function Table({ list }: { list: Station[] }) {
  return (
    <div className="ftq-list">
      <table className="dec-table ftq-table">
        <thead>
          <tr>
            <th>Last</th>
            <th className="ftq-pair">Call</th>
            <th className="dec-cty">Country</th>
            <th>Grid</th>
            <th className="num" title="Distance from this station's locator, km">
              km
            </th>
            <th>Band</th>
            <th>Mode</th>
            <th className="num" title="The newest SNR, dB (in 2.5 kHz)">
              dB
            </th>
            <th className="num" title="Times heard, on every band and mode shown">
              Heard
            </th>
            <th className="ftq-pair" title="The other bands and modes it was heard on in the time shown">
              Also
            </th>
          </tr>
        </thead>
        <tbody>
          {list.slice(0, ROWS).map((s) => {
            const h = s.by[0]!;
            const g = s.by.map(where).find(Boolean) ?? '';
            const p = g ? fromStation(g) : null;
            return (
              <tr key={s.call}>
                <td>{hhmm(h.at)}</td>
                <td className="ftq-pair">
                  <Call call={s.call} heard />
                </td>
                <td className="dec-cty">{cty.lookup(s.call)?.name ?? ''}</td>
                <td>{g}</td>
                <td className="num">{p ? Math.round(p.km) : ''}</td>
                <td>{h.band} m</td>
                <td>{MODE[h.mode].name}</td>
                <td className="num">{h.snr}</td>
                <td className="num">{s.by.reduce((n, x) => n + x.count, 0)}</td>
                <td className="ftq-pair">
                  {s.by
                    .slice(1)
                    .map((x) => `${x.band} ${MODE[x.mode].name}`)
                    .join(', ')}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
      {list.length > ROWS && <p className="dim ftq-empty">{`The newest ${ROWS} of ${list.length.toLocaleString('en-GB')}.`}</p>}
    </div>
  );
}
