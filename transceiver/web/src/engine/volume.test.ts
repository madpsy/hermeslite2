import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as P from './prefs';
import * as V from './volume';

describe('the receive audio’s mute', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    const m = new Map<string, string>();
    vi.stubGlobal('localStorage', { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v), removeItem: (k: string) => void m.delete(k) });
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it('mutes to 0 and back to the volume it had', () => {
    expect(V.toggled(0.6)).toBe(0);
    expect(V.toggled(0)).toBe(0.6);
  });

  it('a volume dragged down to 0 unmutes to where it stood, not to what it passed', () => {
    V.changed(0.7);
    vi.advanceTimersByTime(5000);
    for (const v of [0.5, 0.3, 0.1, 0.01]) {
      V.changed(v);
      vi.advanceTimersByTime(30);
    }
    V.changed(0);
    vi.advanceTimersByTime(5000);
    expect(V.toggled(0)).toBe(0.7);
  });

  it('a volume kept a second is the one unmuting brings back; nothing kept yet: the default', () => {
    expect(V.toggled(0)).toBe(P.PREFS.volumeLoud.def);
    V.changed(0.4);
    vi.advanceTimersByTime(1000);
    V.changed(0);
    expect(V.toggled(0)).toBe(0.4);
  });
});
