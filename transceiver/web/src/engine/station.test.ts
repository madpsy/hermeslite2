import { beforeEach, describe, expect, it, vi } from 'vitest';
import { callProblem, loadStation, onStation, saveStation } from './station';

describe('the station', () => {
  beforeEach(() => {
    const m = new Map<string, string>();
    vi.stubGlobal('localStorage', { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => m.set(k, v) });
  });

  it('is kept clean and tells its listeners', () => {
    let n = 0;
    const off = onStation(() => n++);
    saveStation({ call: 'm0abc', locator: 'io91WM' });
    expect(loadStation()).toEqual({ call: 'M0ABC', locator: 'IO91wm' });
    expect(n).toBe(1);
    off();
    saveStation({ call: 'G4XYZ', locator: 'nonsense' });
    expect(n).toBe(1);
    expect(loadStation()).toEqual({ call: 'G4XYZ', locator: '' });
  });

  it('warns of a call FT8 can’t send as a standard one', () => {
    expect(callProblem('M0ABC')).toBeNull();
    expect(callProblem('PJ4/K1ABC')).toBeNull();
    expect(callProblem('K1ABC/P')).toBeNull();
    expect(callProblem('3DA0XYZ')).toBeNull();
    expect(callProblem('')).toBe('no callsign set');
    expect(callProblem('ABCDEFG')).not.toBeNull();
  });
});
