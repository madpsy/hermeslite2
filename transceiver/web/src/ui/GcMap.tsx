// The rotator's great-circle map: azimuthal equidistant, centred on the station, north up, so each straight line from
// the middle is a great circle (its direction the bearing, its length the distance) and the rim is the antipode.
// Natural Earth's countries (110 m, shipped with the page), range rings, the night side (soft across the greyline),
// the sun's bearing, the beam (the antenna's width, the long path faint), where it was asked, a preview, the park
// heading, where the rotator can't go; a compass on the rim. The map zooms (the wheel, the buttons; on the station:
// an azimuthal map is true only from its middle) inside the rim, which stays. A click turns there (Shift: the long
// path); the arrow keys nudge it, Esc stops it. Loaded on its own (d3-geo, the world) when the window first opens.

import { useEffect, useMemo, useRef, useState } from 'react';
import { geoAzimuthalEquidistant, geoCircle, geoContains, geoGraticule10, geoPath } from 'd3-geo';
import { feature } from 'topojson-client';
import type { Feature, FeatureCollection, Geometry } from 'geojson';
import type { Topology } from 'topojson-specification';
import worldUrl from 'world-atlas/countries-110m.json?url';
import * as G from '../engine/gcmap';
import type { LatLon } from '../engine/maidenhead';
import { subsolar } from '../engine/wsprhop';
import { elevationDot } from '../engine/terminator';

export interface MapLabel {
  key: string;
  text: string;
  where: LatLon;
  kind: 'country' | 'spot' | 'place';
}

export interface Props {
  me: LatLon;
  heading: number | null;
  target?: number;
  /** A bearing shown without turning (a row hovered, a Turn-to found). */
  preview?: number | null;
  beam: number;
  min: number;
  max: number;
  park?: number;
  labels: MapLabel[];
  moving: boolean;
  /** Clicks turn the long path (Shift the other). */
  long: boolean;
  /** Switch short/long path (L). */
  onWay?: () => void;
  /** Turn there (null: this page may not). */
  onPick: ((deg: number, long: boolean) => void) | null;
  onNudge: ((by: number) => void) | null;
  onStop: (() => void) | null;
}

type World = Feature<Geometry, { name: string }>[];
let world: Promise<World> | null = null;
function loadWorld(): Promise<World> {
  world ??= fetch(worldUrl)
    .then((r) => r.json() as Promise<Topology>)
    .then((t) => (feature(t, t.objects.countries!) as unknown as FeatureCollection<Geometry, { name: string }>).features);
  return world;
}

const RIM = 30; // the compass's band outside the map, px
const ZMAX = 8;
const at = (c: number, r: number, deg: number) => [c + r * Math.sin((deg * Math.PI) / 180), c - r * Math.cos((deg * Math.PI) / 180)] as const;

/** A wedge from the middle to radius `r`, `w`° wide about `deg`. */
function wedge(c: number, r: number, deg: number, w: number): string {
  const [x1, y1] = at(c, r, deg - w / 2);
  const [x2, y2] = at(c, r, deg + w / 2);
  return `M${c},${c} L${x1},${y1} A${r},${r} 0 ${w > 180 ? 1 : 0} 1 ${x2},${y2} Z`;
}

/** An arc band on the rim from `a` to `b` (clockwise, degrees), between radii r1 and r2. */
function band(c: number, r1: number, r2: number, a: number, b: number): string {
  const large = b - a > 180 ? 1 : 0;
  const [ax, ay] = at(c, r2, a);
  const [bx, by] = at(c, r2, b);
  const [cx, cy] = at(c, r1, b);
  const [dx, dy] = at(c, r1, a);
  return `M${ax},${ay} A${r2},${r2} 0 ${large} 1 ${bx},${by} L${cx},${cy} A${r1},${r1} 0 ${large} 0 ${dx},${dy} Z`;
}

/** The heading drawn: unwrapped, so a turn through north animates the short way. */
function useUnwrapped(deg: number | null): number | null {
  const prev = useRef<number | null>(null);
  if (deg === null) return (prev.current = null);
  prev.current = prev.current === null ? deg : prev.current + G.diff(prev.current, deg);
  return prev.current;
}

export default function GcMap(p: Props) {
  const box = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState(0);
  const [zoom, setZoom] = useState(1);
  const [countries, setCountries] = useState<World | null>(null);
  const [now, setNow] = useState(() => Date.now());
  const [hover, setHover] = useState<{ x: number; y: number; deg: number; km: number | null; where: LatLon | null; name: string } | null>(null);

  useEffect(() => {
    let live = true;
    loadWorld().then((w) => live && setCountries(w), () => live && setCountries([]));
    const t = setInterval(() => setNow(Date.now()), 60_000);
    return () => {
      live = false;
      clearInterval(t);
    };
  }, []);

  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setSize(Math.max(0, Math.floor(Math.min(el.clientWidth, el.clientHeight)))));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const c = size / 2;
  const R = Math.max(0, c - RIM);
  const proj = useMemo(
    () =>
      geoAzimuthalEquidistant()
        .rotate([-p.me.lon, -p.me.lat])
        .clipAngle(179.9)
        .scale((R / Math.PI) * zoom)
        .translate([c, c])
        .precision(0.3),
    [p.me.lat, p.me.lon, R, c, zoom],
  );
  const path = useMemo(() => geoPath(proj), [proj]);
  const land = useMemo(() => (countries ? countries.map((f) => ({ key: String(f.id ?? f.properties.name), d: path(f) ?? '' })) : []), [countries, path]);
  const grat = useMemo(() => path(geoGraticule10()) ?? '', [path]);
  const kmPx = (R * zoom) / G.HALF_KM;
  const rings = useMemo(() => G.rings(zoom).filter((d) => d * kmPx < R - 4), [zoom, kmPx, R]);
  const sun = useMemo(() => subsolar(now), [now]);
  const night = useMemo(() => {
    const anti: [number, number] = [sun.lon + 180, -sun.lat];
    // (layered: soft across the terminator, darkest past astronomical twilight)
    return [96, 93, 90, 87, 84].map((r) => path(geoCircle().center(anti).radius(r)()) ?? '');
  }, [sun, path]);
  const greyline = useMemo(() => path(geoCircle().center([sun.lon, sun.lat]).radius(90)()) ?? '', [sun, path]);
  const sunDeg = useMemo(() => G.paths(p.me, sun).sp.deg, [p.me, sun]);
  const sunUp = elevationDot(p.me.lat, p.me.lon, sun) > 0;
  const shown = useUnwrapped(p.heading);
  const dead = G.deadArc(p.min, p.max);

  const pick = p.onPick;
  const local = (e: React.MouseEvent) => {
    const b = e.currentTarget.getBoundingClientRect();
    return [((e.clientX - b.left) * size) / b.width, ((e.clientY - b.top) * size) / b.height] as const;
  };
  const bearingAt = (x: number, y: number) => G.norm((Math.atan2(x - c, c - y) * 180) / Math.PI);
  const onMove = (e: React.MouseEvent) => {
    const [x, y] = local(e);
    const deg = bearingAt(x, y);
    const r = Math.hypot(x - c, y - c);
    let km: number | null = null;
    let where: LatLon | null = null;
    let name = '';
    if (r <= R) {
      const ll = proj.invert?.([x, y]);
      if (ll && Number.isFinite(ll[0]) && Number.isFinite(ll[1])) {
        where = { lon: ll[0], lat: ll[1] };
        km = G.paths(p.me, where).sp.km;
        name = countries?.find((f) => geoContains(f, ll))?.properties.name ?? '';
      }
    }
    setHover({ x, y, deg, km, where, name });
  };
  const wheel = (e: React.WheelEvent) => {
    setZoom((z) => Math.min(ZMAX, Math.max(1, z * Math.exp(-e.deltaY * 0.0015))));
  };
  // (the wheel zooms the map, not the page)
  useEffect(() => {
    const el = box.current?.querySelector('svg');
    if (!el) return;
    const stop = (e: WheelEvent) => e.preventDefault();
    el.addEventListener('wheel', stop, { passive: false });
    return () => el.removeEventListener('wheel', stop);
  }, [size]);

  const ticks = useMemo(() => {
    const t: { d: number; len: number }[] = [];
    for (let d = 0; d < 360; d += 5) t.push({ d, len: d % 90 === 0 ? 10 : d % 30 === 0 ? 7 : 4 });
    return t;
  }, []);

  const reach = (deg: number) => G.reaches(deg, p.min, p.max);
  // Where the labels go: in the order given (the most wanted first), each one's text only where it doesn't cover
  // one already placed or the station (its dot always: zooming in makes room).
  const marks = useMemo(() => {
    const taken: [number, number, number, number][] = [[c - 10, c - 10, c + 10, c + 10]];
    const out: { l: MapLabel; x: number; y: number; left: boolean; text: boolean }[] = [];
    for (const l of p.labels) {
      const xy = proj([l.where.lon, l.where.lat]);
      if (!xy || Math.hypot(xy[0] - c, xy[1] - c) > R - 2) continue;
      const [x, y] = xy;
      const left = x > c + R * 0.25;
      const w = l.text.length * (l.kind === 'spot' ? 6.1 : 6.3) + 4;
      const box: [number, number, number, number] = left ? [x - 6 - w, y - 7, x, y + 7] : [x, y - 7, x + 6 + w, y + 7];
      const near = l.kind === 'spot' && Math.hypot(x - c, y - c) < 1500 * kmPx;
      const free = !near && !taken.some((t) => box[0] < t[2] && box[2] > t[0] && box[1] < t[3] && box[3] > t[1]);
      if (free) taken.push(box);
      out.push({ l, x, y, left, text: free });
    }
    return out;
  }, [p.labels, proj, c, R, kmPx]);

  return (
    <div className="gc" ref={box}>
      {size > 0 && (
        <svg
          className={`gc-svg ${pick ? 'pick' : ''}`}
          width={size}
          height={size}
          viewBox={`0 0 ${size} ${size}`}
          role="application"
          tabIndex={0}
          aria-label={`Great-circle map from this station${p.heading !== null ? `, the antenna at ${Math.round(G.norm(p.heading))}°` : ''}${pick ? '. Click to turn there (Shift: the other path; L switches short and long), arrow keys to nudge, Escape to stop' : ''}`}
          onMouseMove={onMove}
          onMouseLeave={() => setHover(null)}
          onWheel={wheel}
          onDoubleClick={() => setZoom(1)}
          onClick={(e) => {
            if (!pick) return;
            const [x, y] = local(e);
            const deg = Math.round(bearingAt(x, y));
            const lp = e.shiftKey !== p.long;
            const want = lp ? G.norm(deg + 180) : deg;
            if (reach(want)) pick(want, lp);
          }}
          onKeyDown={(e) => {
            if (e.key === 'Escape' && p.onStop) {
              e.preventDefault();
              p.onStop();
            } else if ((e.key === 'ArrowLeft' || e.key === 'ArrowRight') && p.onNudge) {
              e.preventDefault();
              p.onNudge((e.key === 'ArrowLeft' ? -1 : 1) * (e.shiftKey ? 10 : 1));
            } else if ((e.key === 'l' || e.key === 'L') && p.onWay) p.onWay();
            else if (e.key === '+' || e.key === '=') setZoom((z) => Math.min(ZMAX, z * 1.5));
            else if (e.key === '-') setZoom((z) => Math.max(1, z / 1.5));
          }}
        >
          <defs>
            <clipPath id="gc-clip">
              <circle cx={c} cy={c} r={R} />
            </clipPath>
            <radialGradient id="gc-sea">
              <stop offset="0%" className="gc-sea-0" />
              <stop offset="100%" className="gc-sea-1" />
            </radialGradient>
          </defs>
          <circle cx={c} cy={c} r={R} fill="url(#gc-sea)" />
          <g clipPath="url(#gc-clip)">
            <path d={grat} className="gc-grat" />
            {land.map((l) => (
              <path key={l.key} d={l.d} className="gc-land" />
            ))}
            {night.map((d, i) => (
              <path key={i} d={d} className="gc-night" />
            ))}
            <path d={greyline} className="gc-grey" />
            {rings.map((d) => (
              <circle key={d} cx={c} cy={c} r={d * kmPx} className="gc-ring" />
            ))}
            {rings.map((d) => (
              <text key={`t${d}`} x={c + 3} y={c - d * kmPx - 3} className="gc-ring-t">
                {d >= 1000 ? `${(d / 1000).toLocaleString()}k` : d} km
              </text>
            ))}
            {/* the beam: the long path's faint, then the short path's */}
            {shown !== null && (
              <g className="gc-beam-g" style={{ transform: `rotate(${shown}deg)`, transformOrigin: `${c}px ${c}px` }}>
                <path d={wedge(c, R, 180, p.beam)} className="gc-beam lp" />
                <path d={wedge(c, R, 0, p.beam)} className={`gc-beam ${p.moving ? 'moving' : ''}`} />
                <line x1={c} y1={c} x2={c} y2={c - R} className="gc-head" />
              </g>
            )}
            {p.target !== undefined && (() => {
              const [x, y] = at(c, R, p.target);
              return <line x1={c} y1={c} x2={x} y2={y} className="gc-target" />;
            })()}
            {p.preview != null && (() => {
              const [x, y] = at(c, R, p.preview);
              return <line x1={c} y1={c} x2={x} y2={y} className="gc-preview" />;
            })()}
            {/* (labels on the right half read leftwards, so they stay inside the rim; a spot near the station is a dot
                alone, its call in the list: they crowd there) */}
            {marks.map(({ l, x, y, left, text }) => (
              <g key={l.key} className={`gc-lab ${l.kind}`} transform={`translate(${x},${y})`}>
                <circle r={l.kind === 'place' ? 4.5 : l.kind === 'spot' ? 2.5 : 3} />
                {text && (
                  <text x={left ? -6 : 6} y={4} textAnchor={left ? 'end' : 'start'}>
                    {l.text}
                  </text>
                )}
                <title>{l.text}</title>
              </g>
            ))}
          </g>
          {/* the rim: the compass */}
          <circle cx={c} cy={c} r={R} className="gc-edge" />
          {dead && <path d={band(c, R, R + 11, dead[0], dead[1])} className="gc-dead" />}
          {ticks.map(({ d, len }) => {
            const [x1, y1] = at(c, R, d);
            const [x2, y2] = at(c, R + len, d);
            return <line key={d} x1={x1} y1={y1} x2={x2} y2={y2} className={`gc-tick ${len >= 7 ? 'major' : ''}`} />;
          })}
          {[0, 30, 60, 90, 120, 150, 180, 210, 240, 270, 300, 330].map((d) => {
            const [x, y] = at(c, R + 20, d);
            const card = ({ 0: 'N', 90: 'E', 180: 'S', 270: 'W' } as Record<number, string>)[d];
            return (
              <text key={d} x={x} y={y} className={`gc-deg ${card ? 'card' : ''}`} textAnchor="middle" dominantBaseline="central">
                {card ?? d}
              </text>
            );
          })}
          {p.park !== undefined && (() => {
            const [x, y] = at(c, R + 6, p.park);
            return (
              <g className="gc-park" transform={`translate(${x},${y})`}>
                <title>{`Park: ${Math.round(p.park)}°`}</title>
                <circle r={6} />
                <text textAnchor="middle" dominantBaseline="central">
                  P
                </text>
              </g>
            );
          })()}
          {(() => {
            const [x, y] = at(c, R + 6, sunDeg);
            return (
              <g className={`gc-sun ${sunUp ? '' : 'down'}`} transform={`translate(${x},${y})`}>
                <title>{`The sun: ${Math.round(sunDeg)}°${sunUp ? '' : ' (below the horizon)'}`}</title>
                <circle r={5} />
              </g>
            );
          })()}
          {shown !== null && (
            <g className="gc-beam-g" style={{ transform: `rotate(${shown}deg)`, transformOrigin: `${c}px ${c}px` }}>
              <path d={`M${c},${c - R - 1} l-6,-11 l12,0 Z`} className="gc-needle" />
            </g>
          )}
          {p.target !== undefined && (() => {
            const [x, y] = at(c, R + 5, p.target);
            return <circle cx={x} cy={y} r={3.5} className="gc-target-dot" />;
          })()}
          <circle cx={c} cy={c} r={4.5} className="gc-me" />
          {hover && Math.hypot(hover.x - c, hover.y - c) <= R + RIM && pick && (() => {
            const aim = p.long ? G.norm(hover.deg + 180) : hover.deg;
            const [x, y] = at(c, R, aim);
            return <line x1={c} y1={c} x2={x} y2={y} className={`gc-aim ${reach(aim) ? '' : 'no'}`} />;
          })()}
        </svg>
      )}
      {hover && size > 0 && (
        <div className="gc-tip" style={{ left: Math.min(hover.x + 14, size - 190), top: Math.min(hover.y + 14, size - 74) }}>
          {(() => {
            const sp = { deg: hover.deg, km: hover.km };
            const lp = { deg: G.norm(hover.deg + 180), km: hover.km === null ? null : 2 * G.HALF_KM - hover.km };
            const [a, b] = p.long ? [lp, sp] : [sp, lp];
            return (
              <>
                <div>
                  <span className="dim">{p.long ? 'LP ' : 'SP '}</span>
                  <b>{Math.round(a.deg)}°</b>
                  {a.km !== null && <> · {Math.round(a.km).toLocaleString()} km</>}
                  {!reach(a.deg) && <span className="warn-text"> · out of reach</span>}
                </div>
                {b.km !== null && (
                  <div className="dim">
                    {p.long ? 'SP' : 'LP'} {Math.round(b.deg)}° · {Math.round(b.km).toLocaleString()} km
                  </div>
                )}
              </>
            );
          })()}
          {hover.where && (
            <div>
              {hover.name && <>{hover.name} · </>}
              <span className="mono">{G.locatorOf(hover.where)}</span>
            </div>
          )}
        </div>
      )}
      <div className="gc-zoom" role="group" aria-label="Zoom">
        <button className="btn" title="Zoom in (+)" aria-label="Zoom in" onClick={() => setZoom((z) => Math.min(ZMAX, z * 1.5))}>
          +
        </button>
        <button className="btn" title="Zoom out (−)" aria-label="Zoom out" disabled={zoom <= 1} onClick={() => setZoom((z) => Math.max(1, z / 1.5))}>
          −
        </button>
        <button className="btn" title="The whole world (double-click the map)" aria-label="Whole world" disabled={zoom <= 1} onClick={() => setZoom(1)}>
          ⌂
        </button>
      </div>
      {countries === null && <div className="gc-loading dim">Loading the map…</div>}
    </div>
  );
}
