// The Heard map's board: the stations heard here (decoded) in the time chosen: how many, in how many countries, the
// furthest; the best and median signal, how many calling CQ; the continents, the bands, and the countries (the most
// and the fewest). A click on a country shows its furthest station.

import { useMemo, useState } from 'react';
import * as cty from '../engine/cty';
import * as grids from '../engine/grids';
import * as LF from '../engine/logfields';
import * as MS from '../engine/mapstats';
import * as P from '../engine/prefs';
import { between, type LatLon } from '../engine/maidenhead';
import { WAC } from '../engine/worked';
import type { Heard } from '../engine/ftqsos';
import { CountryRanks } from './CountryRanks';

interface Placed {
  h: Heard;
  e: cty.Entity | null;
  km: number | null;
}

const db = (v: number | null) => (v === null ? '—' : `${v > 0 ? '+' : ''}${v}`);
const bandText = (b: string) => b.replace(/(c?m)$/, ' $1');

export function HeardBoard({ heard, here, placeOf, show }: { heard: Heard[]; here: LatLon | null; placeOf: (call: string, grid: string) => { at: LatLon; exact: boolean } | null; show: (call: string) => void }) {
  const [on, setOn] = useState(() => P.get('heardBoard'));
  const putOn = (v: boolean) => (P.put('heardBoard', v), setOn(v));
  const placed = useMemo<Placed[]>(
    () =>
      heard.map((h) => {
        const p = here ? placeOf(h.call, h.grid || grids.gridOf(h.call)) : null;
        return { h, e: cty.lookup(h.call), km: p?.exact && here ? Math.round(between(here, p.at).km) : null };
      }),
    [heard, here, placeOf],
  );
  const ranked = useMemo(() => MS.rankCountries(placed, { entity: (p) => p.e, best: (p) => p.h.best, km: (p) => p.km }), [placed]);
  if (!on)
    return (
      <button type="button" className="btn hr-board-show" title="Show the board: the figures, the countries" onClick={() => putOn(true)}>
        Board
      </button>
    );
  const far = placed.reduce<Placed | null>((a, p) => (p.km !== null && (!a || p.km > a.km!) ? p : a), null);
  const best = placed.reduce<Placed | null>((a, p) => (!a || p.h.best > a.h.best ? p : a), null);
  const med = MS.median(placed.map((p) => p.h.best));
  const cq = placed.filter((p) => /^CQ\b/.test(p.h.last)).length;
  const conts = new Map<string, number>();
  for (const p of placed) if (p.e) conts.set(p.e.continent, (conts.get(p.e.continent) ?? 0) + 1);
  const bands = new Map<string, number>();
  for (const p of placed) {
    const b = LF.bandOf(p.h.dialHz);
    if (b) bands.set(b, (bands.get(b) ?? 0) + 1);
  }
  return (
    <div className="wk-board hr-board hd-board">
      <div className="wk-head">
        <span className="wk-title hr-title">
          Heard here
          <span className="hr-tools">
            <button type="button" className="hr-tool" title="Hide the board (the map alone)" onClick={() => putOn(false)}>
              ✕
            </button>
          </span>
        </span>
        <span className="wk-sub">Decoded here, in the time chosen</span>
      </div>
      <div className="wk-stats">
        <div title="Stations heard">
          <b>{placed.length}</b>
          <span>Stations</span>
        </div>
        <div title={ranked.map((c) => c.name).join(', ')}>
          <b>{ranked.length}</b>
          <span>Countries</span>
        </div>
        <div title={far ? `${far.h.call}${far.e ? `, ${far.e.name}` : ''}: click to show it` : 'No station with a locator'} onClick={far ? () => show(far.h.call) : undefined} style={far ? { cursor: 'pointer' } : undefined}>
          <b>{far ? MS.kmTile(far.km!) : '—'}</b>
          <span>Furthest km</span>
        </div>
      </div>
      {placed.length > 0 && (
        <div className="hr-facts">
          {best && (
            <span title="The strongest heard (its best report)">
              Best <b>{db(best.h.best)}</b> {best.h.call}
            </span>
          )}
          {med !== null && (
            <span title="Half the stations were heard better than this (each at its best)">
              Median <b>{db(med)}</b>
            </span>
          )}
          {cq > 0 && (
            <span title="Stations whose newest message was a CQ">
              Calling CQ <b>{cq}</b>
            </span>
          )}
        </div>
      )}
      <div className="wk-conts" title="Continents heard (lit), with how many stations">
        {WAC.map((c) => (
          <span key={c} className={conts.has(c) ? 'on' : ''} title={`${cty.CONTINENTS[c]}: ${conts.get(c) ?? 0}`}>
            {c}
            {conts.has(c) ? <sub>{conts.get(c)}</sub> : null}
          </span>
        ))}
      </div>
      {bands.size > 1 && (
        <div className="hr-facts" title="Stations heard on each band">
          {[...bands].sort((a, b) => b[1] - a[1]).map(([b, n]) => (
            <span key={b}>
              {bandText(b)} <b>{n}</b>
            </span>
          ))}
        </div>
      )}
      <CountryRanks title="Countries" ranked={ranked} unit="stations" extra={(c) => db(c.best)} extraTip="the best report" onPick={(c) => show(c.pick.h.call)} pickTip={(c) => `Click: ${c.pick.h.call}${c.pick.km !== null ? `, ${c.pick.km.toLocaleString('en-GB')} km` : ''}`} />
    </div>
  );
}
