// The coverage looks drawn on a Leaflet map (engine/coverage.ts): the grid squares, and the heat map's canvas.

import L from 'leaflet';
import { toLatLon } from '../engine/maidenhead';
import { gridBounds } from '../engine/worked';
import { CELL, covColour, covRgb, heatAlpha, heatField, SPREAD_KM, SPREAD_MAX_PX, SPREAD_MIN_PX, squaresOf, type CovPoint, type HeatSpot } from '../engine/coverage';

const db = (v: number | null) => (v === null ? 'no report' : `${v > 0 ? '+' : ''}${v} dB`);

/** The squares drawn into `g` (the weakest under, the best on top); a click on one picks its best station. */
export function drawSquares(g: L.LayerGroup, pts: readonly CovPoint[], onPick: (call: string) => void, labels: boolean): number {
  const { squares, unplaced } = squaresOf(pts);
  for (const s of [...squares].reverse()) {
    const b = gridBounds(s.sq);
    if (!b) continue;
    const c = covColour(s.best);
    const r = L.rectangle(b, { color: c, weight: 1, opacity: 0.95, fillColor: c, fillOpacity: 0.62, className: 'cov-sq' });
    const list = s.calls.slice(0, 8).map((x) => `${x.call} ${db(x.snr)}`);
    const more = s.calls.length > 8 ? `<br>and ${s.calls.length - 8} more` : '';
    const text = `<b>${s.sq}</b> · ${s.calls.length} station${s.calls.length === 1 ? '' : 's'} · best ${db(s.best)}<br>${list.join('<br>')}${more}`;
    r.bindTooltip(labels ? s.sq : text, { sticky: !labels, permanent: labels, direction: labels ? 'center' : 'top', className: labels ? 'cov-sq-label' : 'qrz-tip' });
    if (labels) r.on('mouseover', () => r.setTooltipContent(text)).on('mouseout', () => r.setTooltipContent(s.sq));
    r.on('click', () => onPick(s.calls[0]!.call));
    g.addLayer(r);
  }
  return unplaced;
}

/** The heat map: a canvas under the markers, drawn again after each pan and zoom. */
export class HeatLayer extends L.Layer {
  private cv: HTMLCanvasElement | null = null;
  private pts: CovPoint[] = [];
  private at: L.Map | null = null;

  setPoints(pts: CovPoint[]): this {
    this.pts = pts;
    this.draw();
    return this;
  }

  override onAdd(map: L.Map): this {
    this.at = map;
    const pane = map.getPane('covHeat') ?? map.createPane('covHeat');
    pane.style.zIndex = '350';
    pane.style.pointerEvents = 'none';
    this.cv = L.DomUtil.create('canvas', 'cov-heat', pane);
    map.on('moveend zoomend resize viewreset', this.draw, this);
    map.on('zoomstart', this.hide, this);
    this.draw();
    return this;
  }

  override onRemove(map: L.Map): this {
    map.off('moveend zoomend resize viewreset', this.draw, this);
    map.off('zoomstart', this.hide, this);
    this.cv?.remove();
    this.cv = null;
    this.at = null;
    return this;
  }

  private hide(): void {
    if (this.cv) this.cv.style.visibility = 'hidden';
  }

  private draw(): void {
    const m = this.at;
    const cv = this.cv;
    if (!m || !cv) return;
    const size = m.getSize();
    L.DomUtil.setPosition(cv, m.containerPointToLayerPoint([0, 0]));
    cv.width = size.x;
    cv.height = size.y;
    cv.style.visibility = '';
    const ctx = cv.getContext('2d');
    if (!ctx || !size.x || !size.y) return;
    const spots: HeatSpot[] = [];
    for (const p of this.pts) {
      const ll = p.grid ? toLatLon(p.grid) : null;
      if (!ll) continue;
      const a = m.latLngToContainerPoint([ll.lat, ll.lon]);
      const b = m.latLngToContainerPoint([Math.min(85, ll.lat + SPREAD_KM / 111.2), ll.lon]);
      spots.push({ x: a.x, y: a.y, sigma: Math.max(SPREAD_MIN_PX, Math.min(SPREAD_MAX_PX, Math.abs(a.y - b.y))), snr: p.snr });
    }
    if (!spots.length) return;
    const gw = Math.ceil(size.x / CELL);
    const gh = Math.ceil(size.y / CELL);
    const f = heatField(spots, gw, gh, CELL);
    const img = new ImageData(gw, gh);
    const grey: [number, number, number] = [154, 160, 166];
    for (let n = 0; n < gw * gh; n++) {
      const wt = f.w[n]!;
      if (wt < 0.01) continue;
      const rgb = f.c[n]! > 0.02 ? covRgb(f.s[n]! / f.c[n]!) : grey;
      const o = n * 4;
      img.data[o] = rgb[0];
      img.data[o + 1] = rgb[1];
      img.data[o + 2] = rgb[2];
      img.data[o + 3] = Math.round(255 * heatAlpha(wt));
    }
    const small = cv.ownerDocument.createElement('canvas');
    small.width = gw;
    small.height = gh;
    small.getContext('2d')!.putImageData(img, 0, 0);
    ctx.imageSmoothingEnabled = true;
    ctx.imageSmoothingQuality = 'high';
    ctx.drawImage(small, 0, 0, gw * CELL, gh * CELL);
  }
}

