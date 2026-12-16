import { describe, expect, it, vi } from 'vitest';

// (Leaflet wants a browser to load in; the page's storage and window are stand-ins)
vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {} });
  g.document = { addEventListener: () => {}, visibilityState: 'visible' };
});

import { useStore } from '../store';
import * as P from '../engine/prefs';
import * as rec from './recctl';

const tx = (keyed: boolean) => useStore.setState({ tx: { freq: 14_200_000, lo: 0, hi: 3000, keyed, refused: false } });

describe('recording on its own, in the page', () => {
  it('follows the transmitter’s keying when chosen, saying once why it can’t record', () => {
    tx(false);
    useStore.setState({ notice: null, rxAudio: null } as never);
    const stop = rec.runAuto();
    tx(true);
    // (off unless chosen)
    expect(useStore.getState().notice).toBeNull();
    tx(false);
    P.put('recAuto', true);
    tx(true);
    expect(useStore.getState().notice?.text).toBe('Not recorded: Start the audio first (click the spectrum)');
    const n = useStore.getState().notice!.n;
    tx(false);
    tx(true);
    expect(useStore.getState().notice!.n).toBe(n);
    stop();
    P.put('recAuto', false);
  });
});
