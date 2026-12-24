// The Needed panel's data: who this page heard (watchctl tells every station heard or spotted), the spots, who
// reports hearing me, and the logbook's table, put together (engine/needed.ts) for the panel, and for a mark on a spot
// (`markOf`).

import * as cty from '../engine/cty';
import { DIALS, JS8_DIALS, type FtMode } from '../engine/decoders/spec';
import * as dxped from '../engine/dxped';
import * as grids from '../engine/grids';
import * as H from '../engine/hearing';
import * as hearrun from '../engine/hearrun';
import * as LB from '../engine/logbook';
import { between, toLatLon } from '../engine/maidenhead';
import * as N from '../engine/needed';
import * as never from '../engine/never';
import * as P from '../engine/prefs';
import * as states from '../engine/states';
import { loadStation } from '../engine/station';
import { useStore } from '../store';
import * as spotsctl from './spotsctl';

const L: N.Lookups = { entity: cty.lookup, grid: grids.gridOf, state: states.stateOf };
const onAir = new N.OnAir();

/** A station heard by a decoder or the skimmer (watchctl.ts; the spots are read where they're kept). */
export function heard(h: { call: string; hz: number; tuneHz: number; mode: string; snr: number | null; at: number; cq: boolean; grid: string; source: string; lowConfidence?: boolean }, toMe: boolean): void {
  if (h.source === 'spot' || h.lowConfidence) return;
  onAir.add({ call: h.call.toUpperCase(), hz: h.hz, tuneHz: h.tuneHz, mode: h.mode, snr: h.snr, at: h.at, cq: h.cq, toMe, grid: h.grid });
}

let tableKey = '';
let table: N.Table | null = null;
/** The logbook's table, for what's asked (kept until the logbook, the choice or the country table changes). */
export function tableNow(what: N.What): N.Table | null {
  const s = LB.useLog.getState();
  const b = LB.activeBook(s);
  if (!b || !cty.lookup('K1ABC')) return null;
  const k = `${b.id}|${s.version}|${s.lookup.idx.id.length}|${what}`;
  if (k !== tableKey) {
    tableKey = k;
    table = N.tableOf(s.lookup.idx, b.id, what, L);
  }
  return table;
}

/** How far a spotter is, km: by its square where one's known, else its country's middle; null not known. */
export function kmTo(spotter: string): number | null {
  const call = spotter.replace(/-(\d+|#)$/, '').toUpperCase();
  const me = toLatLon(loadStation().locator);
  if (!me || !call) return null;
  const at = toLatLon(grids.gridOf(call));
  const e = at ?? cty.lookup(call);
  return e ? between(me, { lat: e.lat, lon: e.lon }).km : null;
}

/** What's needed, now. Null: not known yet (no logbook, or the country table still to come). */
export function neededNow(cfg: N.NeededCfg, now = Date.now()): N.Result | null {
  const t = tableNow(cfg.what);
  if (!t) return null;
  const st = useStore.getState();
  const me = hearrun.ftCall();
  const xv = st.radios.find((r) => r.radioId === st.bound)?.transverters ?? [];
  const spans: [number, number][] = [dxped.HL2_HZ, ...xv.map((x): [number, number] => [x.rfHz, x.rfHz + x.widthHz])];
  return N.neededNow(
    t,
    cfg,
    {
      here: onAir.all(now),
      spots: st.spots,
      hearsMe: H.useHearing.getState().spots,
      kmTo,
      skip: (call) => H.isMine(call, me) || never.isNever(call),
      reachable: (hz) => spans.some(([lo, hi]) => hz >= lo && hz <= hi),
    },
    L,
    now,
  );
}

/** What a spot (or any call on a frequency) would fill of what the Needed panel is set to look for: null nothing. For
 *  a mark beside it: `badge` ("NEW", "40m"), and `text` why. */
export function markOf(s: { call: string; hz: number; mode: string }): ReturnType<typeof N.markOf> {
  const cfg = P.get('needed');
  return N.markOf(tableNow(cfg.what), cfg, s.call, s.hz, s.mode, L);
}

/** Where to tune for a station: an FT or JS8 one's dial, when it's within one's audio. */
export function tuneHzOf(s: { hz: number; mode: string }): number {
  const m = s.mode.toLowerCase();
  const k: FtMode | null = m === 'ft8' || m === 'ft4' || m === 'ft2' ? m : m === 'fst4' ? 'fst4-60' : null;
  const dials = k ? DIALS[k] : m === 'js8' ? JS8_DIALS : [];
  return dials.find((d) => s.hz >= d && s.hz < d + 3000) ?? s.hz;
}

/** The receiver to a station, as a click on its spot does. */
export function tuneTo(s: N.Station, now = Date.now()): void {
  spotsctl.tuneTo({ source: 'tci', call: s.call, hz: tuneHzOf({ hz: s.tuneHz, mode: s.mode }), mode: s.mode, comment: '', spotter: '', timeMs: now, expiresMs: now, argb: 0 });
}
