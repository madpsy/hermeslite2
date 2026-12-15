import { describe, expect, it } from 'vitest';
import { GIVE_UPS, HARD_CAP, RunMemory, WINDOW_MS } from './ftrun';

const store = () => {
  const m = new Map<string, string>();
  return { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v) };
};

describe("the run's memory", () => {
  it('survives the page loaded again (a new memory on the same storage)', () => {
    let t = 1_000_000;
    const st = store();
    const a = new RunMemory('k', () => t, st);
    a.gaveUpOn('40m', 'K1ABC');
    a.over('40m', 'K1ABC', t);
    const b = new RunMemory('k', () => t, st);
    expect(b.mayCall('40m', 'K1ABC', 10 * 60_000)).toBe(false);
    expect(b.oversTo('40m', 'K1ABC')).toBe(1);
    t += 10 * 60_000;
    expect(b.mayCall('40m', 'K1ABC', 10 * 60_000)).toBe(true);
  });
  it('keeps bands apart', () => {
    const m = new RunMemory('k', () => 0, store());
    m.initiated('40m', 'K1ABC');
    expect(m.mayCall('40m', 'K1ABC', 60_000)).toBe(false);
    expect(m.mayCall('80m', 'K1ABC', 60_000)).toBe(true);
  });
  it(`blocks a caller only after ${GIVE_UPS} give-ups within the wait`, () => {
    let t = 0;
    const m = new RunMemory('k', () => t, store());
    m.gaveUpOn('40m', 'K1ABC');
    expect(m.blocked('40m', 'K1ABC', 10 * 60_000)).toBe(false);
    t += 60_000;
    m.gaveUpOn('40m', 'K1ABC');
    expect(m.blocked('40m', 'K1ABC', 10 * 60_000)).toBe(true);
    t += 10 * 60_000;
    expect(m.blocked('40m', 'K1ABC', 10 * 60_000)).toBe(false);
  });
  it('logs a QSO once within the window (its last message again), again after it', () => {
    let t = 0;
    const m = new RunMemory('k', () => t, store());
    expect(m.logged('40m', 'K1ABC', 'FT8')).toBe(true);
    expect(m.logged('40m', 'K1ABC', 'FT8')).toBe(false);
    expect(m.logged('40m', 'K1ABC', 'FT4')).toBe(true);
    t += WINDOW_MS;
    expect(m.logged('40m', 'K1ABC', 'FT8')).toBe(true);
  });
  it('counts overs to a station in the window, each slot once', () => {
    let t = 0;
    const m = new RunMemory('k', () => t, store());
    for (let i = 0; i < HARD_CAP; i++) m.over('40m', 'K1ABC', i * 30_000);
    m.over('40m', 'K1ABC', 0);
    t = 7 * 30_000;
    expect(m.oversTo('40m', 'K1ABC')).toBe(HARD_CAP);
    t = WINDOW_MS + 30_000;
    expect(m.oversTo('40m', 'K1ABC')).toBe(HARD_CAP - 2);
  });
  it('unreadable storage: starts empty', () => {
    const st = store();
    st.setItem('k', '{nope');
    expect(new RunMemory('k', () => 0, st).mayCall('40m', 'K1ABC', 1)).toBe(true);
  });
});
