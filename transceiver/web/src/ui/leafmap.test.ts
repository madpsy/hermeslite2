import { describe, expect, it, vi } from 'vitest';

// (Leaflet wants a browser to load in; the map here is a stand-in)
vi.mock('leaflet', () => ({ default: {} }));
import type L from 'leaflet';
import { STILL, still } from './leafmap';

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
