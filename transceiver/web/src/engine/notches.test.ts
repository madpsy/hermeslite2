import { describe as group, expect, it } from 'vitest';
import { Mode } from '../wire/gen/control_pb';
import * as n from './notches';

const L = (...hz: number[]): n.NotchItem[] => hz.map((h) => ({ hz: h, width: 60, on: true }));

group('notches', () => {
  it('adds a notch, rounded, unless one already covers the frequency', () => {
    expect(n.add([], 14_201_000.4, 60)).toEqual([{ hz: 14_201_000, width: 60, on: true }]);
    expect(n.add(L(14_201_000), 14_201_025, 60)).toBeNull(); // inside the first's half width
    expect(n.add(L(14_201_000), 14_201_040, 60)).toHaveLength(2);
  });

  it('holds at most sixteen', () => {
    const full = L(...Array.from({ length: 16 }, (_, i) => 14e6 + i * 1000));
    expect(n.add(full, 15e6, 60)).toBeNull();
  });

  it('limits widths to 10..3000 Hz', () => {
    expect(n.add([], 1e6, 2)![0]!.width).toBe(10);
    expect(n.setWidth(L(1e6), 0, 9999)[0]!.width).toBe(3000);
  });

  it('steps widths on round numbers, both ways, and stops at the limits', () => {
    expect(n.widthStep(60, 1)).toBe(75);
    expect(n.widthStep(75, -1)).toBe(60);
    expect(n.widthStep(400, 1)).toBe(500);
    expect(n.widthStep(10, -1)).toBe(10);
    expect(n.widthStep(3000, 1)).toBe(3000);
    // Up and back down lands near where it started.
    let w = 60;
    for (let i = 0; i < 5; i++) w = n.widthStep(w, 1);
    for (let i = 0; i < 5; i++) w = n.widthStep(w, -1);
    expect(Math.abs(w - 60)).toBeLessThanOrEqual(10);
  });

  it('moves, toggles and removes by index, leaving the others alone', () => {
    const l = L(1e6, 2e6, 3e6);
    expect(n.move(l, 1, 2_000_123.6).map((x) => x.hz)).toEqual([1e6, 2_000_124, 3e6]);
    expect(n.toggle(l, 2).map((x) => x.on)).toEqual([true, true, false]);
    expect(n.remove(l, 0).map((x) => x.hz)).toEqual([2e6, 3e6]);
  });

  it('finds the notch under the pointer: its width or the slop, the nearest', () => {
    // 10 Hz a pixel from 14.2 MHz: a 60 Hz notch is 6 px wide.
    const l: n.NotchItem[] = [
      { hz: 14_200_500, width: 60, on: true },
      { hz: 14_200_600, width: 300, on: true },
    ];
    expect(n.notchAt(50, 14.2e6, 10, l, 4)).toBe(0);
    expect(n.notchAt(54, 14.2e6, 10, l, 4)).toBe(0); // in the slop
    expect(n.notchAt(48, 14.2e6, 10, l, 1)).toBe(0); // within its half width (3 px)
    expect(n.notchAt(70, 14.2e6, 10, l, 4)).toBe(1); // inside the wide one
    expect(n.notchAt(90, 14.2e6, 10, l, 4)).toBe(-1);
    expect(n.notchAt(50, 14.2e6, 10, [], 4)).toBe(-1);
  });

  it('goes to the wire and back unchanged (millihertz)', () => {
    const s: n.NotchState = { on: true, anf: true, list: [{ hz: 7_074_123, width: 45, on: false }] };
    const w = n.toWire(s);
    expect(w.list[0]!.freqMhz).toBe(7_074_123_000n);
    expect(n.fromWire(w)).toEqual(s);
    expect(n.fromWire(undefined)).toEqual({ on: false, anf: false, list: [] });
  });

  it('narrower by default in CW', () => {
    expect(n.defaultWidth(Mode.CWU)).toBeLessThan(n.defaultWidth(Mode.USB));
  });

  it('describes a notch against the dial', () => {
    expect(n.describe({ hz: 14_201_240, width: 60, on: true }, 14_200_000)).toBe('+1,240 Hz · 60 Hz wide');
    expect(n.describe({ hz: 14_199_100, width: 25, on: true }, 14_200_000)).toBe('−900 Hz · 25 Hz wide');
  });
});
