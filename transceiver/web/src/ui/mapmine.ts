// The station I'm working now (or calling, lined up for a QSO), on any of the FT maps (the QSO map, Heard, Worked): a
// pin in the transmit colour (red) labelled with its call and the QSO's stage, and its great circle from here, marching.

import L from 'leaflet';
import * as Q from '../engine/qrz';
import type { LatLon } from '../engine/maidenhead';
import type { Qso, Stage } from '../engine/ftqsos';

const WORKING = '#ff3b47';

const STAGE: Record<Stage, string> = { calling: 'calling', report: 'report sent', roger: 'roger', ending: 'RR73 / RRR', done: 'done' };

/** Each QSO of mine in hand (`working`) drawn into `g`, from `here` (my locator; none: the pin only); `skip` the calls
 *  already drawn. */
export function drawWorking(g: L.LayerGroup, working: Qso[], here: LatLon | null, placeOf: (call: string, grid: string) => { at: LatLon; exact: boolean } | null, skip: Set<string> = new Set()): void {
  for (const q of working) {
    if (skip.has(q.b)) continue;
    const p = placeOf(q.b, q.gridB ?? '');
    if (!p) continue;
    if (here) g.addLayer(L.polyline(Q.greatCircle(here, p.at), { color: WORKING, weight: 2.5, opacity: 0.95, dashArray: '6 6', className: 'mine-path', interactive: false }));
    const pin = L.marker([p.at.lat, p.at.lon], {
      icon: L.divIcon({ className: '', html: `<span class="wk-pin wk-mine${p.exact ? '' : ' wk-rough'}"><i></i></span>`, iconSize: [16, 16], iconAnchor: [8, 8] }),
      zIndexOffset: 9000,
    });
    pin.bindTooltip(`▶ ${q.b} · ${STAGE[q.stage]}`, { permanent: true, direction: 'top', className: 'qrz-tip mine-tip', offset: L.point(0, -10) });
    pin.on('click', () => Q.clicked(q.b));
    g.addLayer(pin);
  }
}
