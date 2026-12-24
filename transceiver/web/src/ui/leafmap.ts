// A Leaflet map drawn by the main window into a box (in its own window or a popout): OpenStreetMap's tiles (no key,
// darkened by the page's styles), resized with its box, the night side shaded over them (a Day/night button on each
// map switches it for them all). The lookup window's map and the FT/WSPR map windows'.
//
// In a popout the map pans itself: Leaflet's drag follows the pointer on the main window's document (its moves and
// release would have to be copied there from the popout's), and that left the map stuck to the pointer with the
// button up. Here the box takes the pointer once it moves (pointer capture: the release comes to it, wherever it
// is), pans by each move, and stops at the release, or at any move without the button down. Zooming (the wheel,
// a double-click, the buttons), the markers and their tooltips are Leaflet's own, on the box itself.

import { useEffect, useState, type RefObject } from 'react';
import L from 'leaflet';
import * as P from '../engine/prefs';
import { HEIGHT, MAX_LAT, nightImage, WIDTH } from '../engine/terminator';
import * as rot from './rotctl';

export const TILES = 'https://tile.openstreetmap.org/{z}/{x}/{y}.png';
export const ATTRIBUTION = '&copy; <a href="https://www.openstreetmap.org/copyright" target="_blank" rel="noreferrer">OpenStreetMap</a> contributors';

/** A map's options for no animation. */
export const STILL = { fadeAnimation: false, zoomAnimation: false, markerZoomAnimation: false, inertia: false } as const;

/** Every move of `m` at once: a view set, a pan, a flight. */
export function still(m: L.Map): void {
  const setView = m.setView.bind(m);
  const panBy = m.panBy.bind(m);
  m.setView = (c, z, o) => setView(c, z, (o as unknown) === true ? o : { ...o, animate: false });
  m.panBy = (off, o) => panBy(off, { ...o, animate: false });
  m.flyTo = (c, z) => m.setView(c, z ?? m.getZoom());
  m.flyToBounds = (b, o) => m.fitBounds(b, o);
}

/** A press that moves less than this (px) is a click, not a pan. */
const CLICK_PX = 4;

/** The map in `box` (null until it's made). */
export function useLeaflet(box: RefObject<HTMLDivElement | null>): L.Map | null {
  const [map, setMap] = useState<L.Map | null>(null);
  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const doc = el.ownerDocument;
    const win = doc.defaultView ?? window;
    const popout = doc !== document;
    // (in a popout nothing animated: Leaflet times its animations by the main window's frames, which stop while that
    // window is minimised or covered; a tile came in invisible and waited there for a fade that never ran, the map
    // went blank under its markers, and a move or a zoom stopped half-way)
    const m = L.map(el, { worldCopyJump: true, trackResize: false, attributionControl: true, zoomSnap: 0.5, dragging: !popout, boxZoom: !popout, ...(popout ? STILL : {}) });
    if (popout) still(m);
    L.tileLayer(TILES, { maxZoom: 18, attribution: ATTRIBUTION }).addTo(m);
    const offNight = addNight(m);
    const offMenu = addPlaceMenu(m);
    // (no browser drag of a tile's image, nor text selected, by a press and a move)
    const prevent = (e: Event) => e.preventDefault();
    el.addEventListener('dragstart', prevent);
    el.addEventListener('selectstart', prevent);
    const offPan = popout ? panByPointer(el, win, m) : () => {};
    const RO = (win as unknown as { ResizeObserver?: typeof ResizeObserver }).ResizeObserver ?? ResizeObserver;
    const ro = new RO(() => m.invalidateSize());
    ro.observe(el);
    setMap(m);
    return () => {
      ro.disconnect();
      offPan();
      offNight();
      offMenu();
      el.removeEventListener('dragstart', prevent);
      el.removeEventListener('selectstart', prevent);
      // (a map's removal never takes the window down with it: a pan cut short could leave Leaflet half-way)
      try {
        m.remove();
      } catch (e) {
        console.warn('map removal:', e);
      }
      setMap(null);
    };
  }, [box]);
  return map;
}

/** Panning `m` by the pointer, in the box's own window. Gives a function that stops it. */
export function panByPointer(el: HTMLElement, win: Window, m: L.Map): () => void {
  let at: { id: number; x: number; y: number } | null = null;
  let panning = false;
  let panned = false;
  const end = () => {
    if (at && panning && el.hasPointerCapture?.(at.id)) el.releasePointerCapture(at.id);
    if (panning) el.classList.remove('lmap-panning');
    at = null;
    panning = false;
  };
  const down = (e: PointerEvent) => {
    if (e.button !== 0 || e.shiftKey) return;
    // (not on the zoom buttons or the attribution's links)
    if ((e.target as Element | null)?.closest?.('.leaflet-control')) return;
    at = { id: e.pointerId, x: e.clientX, y: e.clientY };
    panning = false;
    panned = false;
  };
  const move = (e: PointerEvent) => {
    if (!at || e.pointerId !== at.id) return;
    // (the button up without a release seen: the pan is over, it never follows a pointer with no button down)
    if ((e.buttons & 1) === 0) return end();
    const dx = e.clientX - at.x;
    const dy = e.clientY - at.y;
    if (!panning) {
      if (Math.abs(dx) + Math.abs(dy) < CLICK_PX) return;
      panning = true;
      panned = true;
      el.setPointerCapture(e.pointerId);
      el.classList.add('lmap-panning');
    }
    e.preventDefault();
    m.panBy([-dx, -dy], { animate: false });
    at.x = e.clientX;
    at.y = e.clientY;
  };
  // (the click that ends a pan isn't a click on what's under it)
  const click = (e: MouseEvent) => {
    if (!panned) return;
    panned = false;
    e.stopPropagation();
    e.preventDefault();
  };
  el.addEventListener('pointerdown', down);
  el.addEventListener('pointermove', move);
  el.addEventListener('pointerup', end);
  el.addEventListener('pointercancel', end);
  el.addEventListener('lostpointercapture', end);
  el.addEventListener('click', click, true);
  win.addEventListener('blur', end);
  return () => {
    end();
    el.removeEventListener('pointerdown', down);
    el.removeEventListener('pointermove', move);
    el.removeEventListener('pointerup', end);
    el.removeEventListener('pointercancel', end);
    el.removeEventListener('lostpointercapture', end);
    el.removeEventListener('click', click, true);
    win.removeEventListener('blur', end);
  };
}

// ---------------------------------------------------------------------------------------------------------------
// The night: one picture of it for every map (engine/terminator.ts), drawn again each minute while a map shows it.

const nightMaps = new Set<(url: string) => void>();
const nightSwitch = new Set<(on: boolean) => void>();
let nightUrl = '';
let nightOld = '';
let nightTimer = 0;

function drawNight(): void {
  const c = document.createElement('canvas');
  c.width = WIDTH;
  c.height = HEIGHT;
  const ctx = c.getContext('2d');
  if (!ctx) return;
  ctx.putImageData(new ImageData(nightImage(Date.now()) as Uint8ClampedArray<ArrayBuffer>, WIDTH, HEIGHT), 0, 0);
  c.toBlob((b) => {
    if (!b) return;
    // (the one before last let go: a map may still be loading the last)
    if (nightOld) URL.revokeObjectURL(nightOld);
    nightOld = nightUrl;
    nightUrl = URL.createObjectURL(b);
    for (const f of nightMaps) f(nightUrl);
  }, 'image/png');
}

/** `f` told the night's picture now and each minute, until the function given back is called. */
function followNight(f: (url: string) => void): () => void {
  nightMaps.add(f);
  if (nightMaps.size === 1) {
    drawNight();
    nightTimer = window.setInterval(drawNight, 60_000);
  } else if (nightUrl) f(nightUrl);
  return () => {
    nightMaps.delete(f);
    if (nightMaps.size) return;
    window.clearInterval(nightTimer);
  };
}

/** The night shaded on `m` (each world copy it may show), and its Day/night button. Gives the function that takes
 * them away. */
export function addNight(m: L.Map): () => void {
  const pane = m.createPane('night');
  // (over the tiles, under the markers, paths and heat)
  pane.style.zIndex = '250';
  pane.style.pointerEvents = 'none';
  let overlays: L.ImageOverlay[] = [];
  let shown = P.get('mapNight');
  let unfollow: (() => void) | null = null;
  const place = (url: string) => {
    if (overlays.length) return overlays.forEach((o) => o.setUrl(url));
    for (let k = -2; k <= 2; k++) overlays.push(L.imageOverlay(url, [[-MAX_LAT, -180 + 360 * k], [MAX_LAT, 180 + 360 * k]], { pane: 'night', interactive: false }).addTo(m));
  };
  const show = (on: boolean) => {
    shown = on;
    btn.classList.toggle('on', on);
    btn.setAttribute('aria-pressed', String(on));
    if (on && !unfollow) unfollow = followNight(place);
    if (!on) {
      unfollow?.();
      unfollow = null;
      for (const o of overlays) o.remove();
      overlays = [];
    }
  };
  const box = L.DomUtil.create('div', 'leaflet-bar lmap-night');
  const btn = L.DomUtil.create('button', '', box);
  btn.type = 'button';
  btn.textContent = 'Day/night';
  btn.title = 'The night side shaded, the greyline at its edge (every map)';
  L.DomEvent.disableClickPropagation(box);
  btn.addEventListener('click', () => {
    const on = !shown;
    P.put('mapNight', on);
    for (const f of nightSwitch) f(on);
  });
  const Ctl = L.Control.extend({ onAdd: () => box });
  const ctl = new Ctl({ position: 'topright' }).addTo(m);
  nightSwitch.add(show);
  show(shown);
  return () => {
    nightSwitch.delete(show);
    unfollow?.();
    ctl.remove();
  };
}

/** Shows the openings to a place (set by ui/Openings.tsx: a map is no part of it). */
export const openings: { fn: ((at: { lat: number; lon: number }) => void) | null } = { fn: null };

/** A right-click (a long press on a touch screen) on `m` offers what can be done with the place: its openings, and the
 * rotator pointed there when this page may move it. Gives the function that stops it. */
export function addPlaceMenu(m: L.Map): () => void {
  const menu = (e: L.LeafletMouseEvent) => {
    const at = { lat: e.latlng.lat, lon: ((((e.latlng.lng + 180) % 360) + 360) % 360) - 180 };
    const div = document.createElement('div');
    div.className = 'map-rot';
    const pop = L.popup({ closeButton: false, className: 'map-rot-pop' }).setLatLng(e.latlng).setContent(div);
    const item = (text: string, title: string, act: (() => void) | null) => {
      const btn = document.createElement('button');
      btn.className = 'btn';
      btn.textContent = text;
      btn.title = title;
      btn.disabled = !act;
      btn.onclick = () => {
        act?.();
        m.closePopup(pop);
      };
      div.appendChild(btn);
    };
    if (openings.fn) item('Openings to here', 'Which bands are open to here now, and when the others open', () => openings.fn?.(at));
    if (rot.canPoint()) {
      const b = rot.bearingTo(at);
      item(b === null ? 'Set your locator to point the rotator' : `⇧ Point the rotator: ${Math.round(b)}°`, '', b === null ? null : () => void rot.pointAt(at, "the map's point"));
    }
    if (div.childNodes.length) pop.openOn(m);
  };
  m.on('contextmenu', menu);
  return () => void m.off('contextmenu', menu);
}
