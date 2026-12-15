import { describe, expect, it } from 'vitest';
import type { FtDecode } from './decoders/ft';
import { callsOf, hitLabel, lastCycle, layersFor, layoutSlot, slotRows, type FtCall } from './ftcalls';

let id = 0;
const dec = (message: string, snr: number, freq: number, periodMs = 15_000): FtDecode => ({
  id: ++id,
  periodMs,
  mode: 'ft8',
  snr,
  dt: 0.1,
  freq,
  dialHz: 14_074_000,
  message,
  lowConfidence: false,
  ap: 0,
});

describe('callsigns on the waterfall', () => {
  it('labels each decode with its sender, on air at the dial plus its audio', () => {
    const c = callsOf(1, [dec('CQ DL1ABC JO62', -5, 1200), dec('MM3NDH G4XYZ IO91', 3, 800), dec('G4XYZ DL1ABC -10', -12, 1500), dec('CQ MM3NDH IO86', 0, 900)], 'MM3NDH', 20_000);
    expect(c.map((x) => [x.call, x.kind, x.rf])).toEqual([
      ['DL1ABC', 'other', 14_075_500],
      ['G4XYZ', 'me', 14_074_800],
      ['DL1ABC', 'cq', 14_075_200],
    ]);
    expect(c[0]!.periodLen).toBe(15_000);
    // only the newest ten minutes
    expect(callsOf(1, [dec('CQ DL1ABC JO62', 0, 1000, 0)], '', 11 * 60_000)).toEqual([]);
  });

  it("takes the last cycle's decodes", () => {
    const a = [dec('CQ A1AA FN20', 0, 500, 0), dec('CQ B1BB FN20', 0, 600, 15_000), dec('CQ C1CC FN20', 0, 700, 15_000)];
    expect(lastCycle(a, 15_000).map((d) => d.message)).toEqual(['CQ B1BB FN20', 'CQ C1CC FN20']);
    expect(lastCycle(a, 0).map((d) => d.message)).toEqual(['CQ A1AA FN20']);
    // a cycle that decoded nothing: nothing (not the one before)
    expect(lastCycle(a, 30_000)).toEqual([]);
    expect(lastCycle(a, undefined)).toEqual([]);
  });

  it('finds the rows a slot spans (newest row at age 0)', () => {
    // a row every 100 ms, the newest at 31 s
    const at = (a: number) => (a < 300 ? 31_000 - a * 100 : 0);
    // the slot 15–30 s: rows of 29.9 s (age 11) down to 15.0 s (age 160)
    expect(slotRows(15_000, 15_000, 300, at)).toEqual([11, 160]);
    // the slot 30–45 s: the newest rows
    expect(slotRows(30_000, 15_000, 300, at)).toEqual([0, 10]);
    // a slot older than every row shown
    expect(slotRows(0, 15_000, 120, at)).toBeNull();
    // none yet
    expect(slotRows(30_000, 15_000, 300, () => 0)).toBeNull();
  });

  it('lays a slot out in up to three rows, the weakest left out, a call to me always in', () => {
    const mk = (call: string, snr: number, rf: number, kind: FtCall['kind'] = 'other'): FtCall => ({ rx: 1, rf, call, snr, periodMs: 0, periodLen: 15_000, kind, decode: dec('x', snr, 0) });
    // five labels 50 px wide all at the same place: three rows, the two weakest out; but the one to me is in
    const calls = [mk('A', 10, 100), mk('B', 5, 100), mk('C', 0, 100), mk('D', -20, 100, 'me'), mk('E', -5, 100)];
    const p = layoutSlot(
      calls,
      () => 10,
      () => 50,
      2,
      3,
      500,
    );
    expect(p.map((x) => x.c.call)).toEqual(['D', 'A', 'B']);
    expect(p.map((x) => x.y)).toEqual([2, 15, 28]);
    // apart: all in the first row
    const q = layoutSlot(
      calls,
      (c) => c.rf + calls.indexOf(c) * 60,
      () => 50,
      0,
      3,
      1000,
    );
    expect(q.every((x) => x.y === 0)).toBe(true);
    expect(q.length).toBe(5);
    // off the pane: left out; the same call twice: once (the stronger)
    expect(
      layoutSlot(
        [mk('A', 0, 100)],
        () => -80,
        () => 50,
        0,
        3,
        500,
      ),
    ).toEqual([]);
    // at an edge: slid inside the pane
    expect(layoutSlot([mk('A', 0, 100)], () => 480, () => 50, 0, 3, 500).map((x) => x.x)).toEqual([450]);
    expect(layoutSlot([mk('A', 0, 100)], () => -20, () => 50, 0, 3, 500).map((x) => x.x)).toEqual([0]);
    const twice = layoutSlot(
      [mk('A', -3, 100), mk('A', 7, 900)],
      (c) => c.rf,
      () => 30,
      0,
      3,
      1000,
    );
    expect(twice.map((x) => x.c.snr)).toEqual([7]);
    // no two labels touch
    for (const r of [0, 13, 26]) {
      const row = p.filter((x) => x.y - 2 === r).sort((a, b) => a.x - b.x);
      for (let i = 1; i < row.length; i++) expect(row[i]!.x).toBeGreaterThanOrEqual(row[i - 1]!.x + row[i - 1]!.w + 4);
    }
    expect(hitLabel(p, 30, 20)?.call).toBe('A');
    expect(hitLabel(p, 300, 20)).toBeNull();
    expect([layersFor(5), layersFor(26), layersFor(400)]).toEqual([1, 2, 3]);
  });
});
