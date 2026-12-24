import { describe, expect, it, vi } from 'vitest';

// (Leaflet wants a browser to load in; the map here is a stand-in)
const popup = vi.hoisted(() => ({ opened: 0, closed: 0, content: null as null | { childNodes: { textContent: string; disabled: boolean; onclick: () => void }[] } }));
vi.mock('leaflet', () => {
  const pop = { setLatLng: () => pop, setContent: (c: never) => ((popup.content = c), pop), openOn: () => void popup.opened++ };
  return { default: { popup: () => pop } };
});
import type L from 'leaflet';
import { addPlaceMenu, openings, STILL, still } from './leafmap';
import * as rot from './rotctl';

describe('a map in a popout', () => {
  it('has nothing animated, and moves at once however it is moved', () => {
    expect(STILL).toEqual({ fadeAnimation: false, zoomAnimation: false, markerZoomAnimation: false, inertia: false });
    const calls: unknown[][] = [];
    const m = {
      setView(...a: unknown[]) {
        calls.push(['setView', ...a]);
        return m;
      },
      panBy(...a: unknown[]) {
        calls.push(['panBy', ...a]);
        return m;
      },
      fitBounds(...a: unknown[]) {
        calls.push(['fitBounds', ...a]);
        return m;
      },
      getZoom: () => 4,
      flyTo: () => m,
      flyToBounds: () => m,
    } as unknown as L.Map;
    still(m);
    m.setView([1, 2], 5);
    m.setView([1, 2], 5, { animate: true, duration: 2 });
    m.setView([1, 2], 5, true as unknown as L.ZoomPanOptions);
    m.panBy([3, 4]);
    m.flyTo([5, 6], 7, { duration: 0.8 });
    m.flyTo([5, 6]);
    m.flyToBounds([[0, 0], [1, 1]] as unknown as L.LatLngBounds, { padding: [3, 3] });
    expect(calls).toEqual([
      ['setView', [1, 2], 5, { animate: false }],
      ['setView', [1, 2], 5, { animate: false, duration: 2 }],
      ['setView', [1, 2], 5, true],
      ['panBy', [3, 4], { animate: false }],
      ['setView', [5, 6], 7, { animate: false }],
      ['setView', [5, 6], 4, { animate: false }],
      ['fitBounds', [[0, 0], [1, 1]], { padding: [3, 3] }],
    ]);
  });
});

describe('a right-click on a map', () => {
  const at = (lat: number, lng: number) => {
    let menu: (e: unknown) => void = () => {};
    const m = { on: (_: string, f: typeof menu) => void (menu = f), off: () => {}, closePopup: () => void popup.closed++ };
    vi.stubGlobal('document', { createElement: () => ({ childNodes: [] as unknown[], appendChild(this: { childNodes: unknown[] }, c: unknown) { this.childNodes.push(c); } }) });
    addPlaceMenu(m as unknown as L.Map);
    popup.opened = 0;
    menu({ latlng: { lat, lng } });
    return popup.opened ? popup.content!.childNodes : null;
  };
  it('offers the openings to there, and the rotator when it can be turned', () => {
    const asked: unknown[] = [];
    vi.spyOn(rot, 'canPoint').mockReturnValue(false);
    expect(at(10, 20)).toBeNull();
    openings.fn = (p) => void asked.push(p);
    const b = at(10, 200)!;
    expect(b.map((x) => x.textContent)).toEqual(['Openings to here']);
    b[0]!.onclick();
    // (the world's copy to the east: the same place)
    expect(asked).toEqual([{ lat: 10, lon: -160 }]);
    vi.spyOn(rot, 'canPoint').mockReturnValue(true);
    vi.spyOn(rot, 'bearingTo').mockReturnValue(null);
    expect(at(10, 20)!.map((x) => [x.textContent, x.disabled])).toEqual([['Openings to here', false], ['Set your locator to point the rotator', true]]);
    vi.spyOn(rot, 'bearingTo').mockReturnValue(123.4);
    const point = vi.spyOn(rot, 'pointAt').mockResolvedValue(undefined as never);
    const c = at(10, 20)!;
    expect(c[1]!.textContent).toBe('⇧ Point the rotator: 123°');
    c[1]!.onclick();
    expect(point).toHaveBeenCalledWith({ lat: 10, lon: 20 }, "the map's point");
    openings.fn = null;
  });
});
