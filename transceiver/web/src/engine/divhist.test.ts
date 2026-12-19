import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import { DivAuto, DiversityStateSchema } from '../wire/gen/control_pb';
import * as H from './divhist';

const sample = (t: number, o: Partial<H.Sample> = {}): H.Sample => ({ t, a: -90, b: -92, out: -89, sa: 10, sb: 8, so: 12, null: null, well: NaN, w: null, late: 0, ...o });

describe('the last minute', () => {
  it('a sample from a state: levels, SNRs, the null, the well, the weight, B late', () => {
    const s = create(DiversityStateSchema, {
      levelADbm: -90,
      levelBDbm: -95,
      levelOutDbm: -88,
      snrADb: 12,
      snrBDb: 9,
      snrOutDb: 14,
      nullPoint: { gainDb: 3, phaseDeg: 120 },
      weight: { gainDb: 1, phaseDeg: -10 },
      padAa: 4,
      padBb: 1,
      padAbRe: 1,
      padAbIm: -1,
      bLate: 7n,
    });
    const h = H.sampleOf(s, 12.5);
    expect(h).toMatchObject({ t: 12.5, a: -90, b: -95, out: -88, sa: 12, sb: 9, so: 14, null: { gainDb: 3, phaseDeg: 120 }, w: { gainDb: 1, phaseDeg: -10 }, late: 7 });
    expect(h.well).toBeCloseTo(10 * Math.log10(0.5), 9);
    // (nothing measured yet)
    const e = H.sampleOf(create(DiversityStateSchema, {}), 1);
    expect([e.null, e.w, Number.isNaN(e.well)]).toEqual([null, null, true]);
  });

  it('a minute kept: five a second, the oldest let go', () => {
    const ring: H.Sample[] = [];
    for (let i = 0; i <= 400; i++) H.push(ring, sample(i * 0.2));
    expect(ring.at(-1)!.t).toBeCloseTo(80, 9);
    expect(ring[0]!.t).toBeGreaterThanOrEqual(80 - H.SPAN_S - 1e-9);
    expect(ring.length).toBe(301);
  });
});

describe('the meters and the figures', () => {
  it('the bars’ scale: 10 dB under the quietest to 3 over the loudest, in 10 dB steps', () => {
    expect(H.barScale([-90, -95, -88])).toEqual({ lo: -110, hi: -80 });
    expect(H.barScale([-71, NaN])).toEqual({ lo: -90, hi: -60 });
    expect(H.barScale([NaN])).toEqual({ lo: -140, hi: -60 });
    expect(H.barFill(-95, { lo: -110, hi: -80 })).toBeCloseTo(0.5, 9);
    expect([H.barFill(-200, { lo: -110, hi: -80 }), H.barFill(0, { lo: -110, hi: -80 }), H.barFill(NaN, { lo: -110, hi: -80 })]).toEqual([0, 1, 0]);
  });

  it('SNR out vs the better of A and B: green from +1, plain to −1, amber under; muted while nulling', () => {
    const f = (so: number, auto = DivAuto.DIV_PEAK, out = -88) => H.snrGain({ snrADb: 10, snrBDb: 12, snrOutDb: so, levelADbm: -90, levelOutDbm: out }, auto);
    expect(f(14)).toEqual({ db: 2, tone: 'ok' });
    expect(f(13)).toEqual({ db: 1, tone: 'ok' });
    expect(f(11.5).tone).toBe('plain');
    expect(f(10)).toEqual({ db: -2, tone: 'warn' });
    expect(f(5, DivAuto.DIV_NULL).tone).toBe('muted');
    // (what's heard more than 10 dB under A: a null, whatever the setting)
    expect(f(5, DivAuto.DIV_OFF, -105).tone).toBe('muted');
    expect(f(NaN).tone).toBe('muted');
  });

  it('level out vs A: green under −20, amber under −6', () => {
    expect(H.levelVsA({ levelADbm: -80, levelOutDbm: -105 })).toEqual({ db: -25, tone: 'ok' });
    expect(H.levelVsA({ levelADbm: -80, levelOutDbm: -90 })).toEqual({ db: -10, tone: 'warn' });
    expect(H.levelVsA({ levelADbm: -80, levelOutDbm: -77 })).toEqual({ db: 3, tone: 'plain' });
  });

  it('alike: green from 99 %, amber from 90 %; the null it allows (90 % ≈ 10 dB, 99 % ≈ 20, 99.9 % ≈ 30)', () => {
    expect([H.alikeTone(0.995), H.alikeTone(0.95), H.alikeTone(0.5)]).toEqual(['ok', 'warn', 'plain']);
    expect(H.nullFromCoherence(0.9)).toBeCloseTo(-10, 6);
    expect(H.nullFromCoherence(0.99)).toBeCloseTo(-20, 6);
    expect(H.nullFromCoherence(0.999)).toBeCloseTo(-30, 6);
    expect(H.nullFromCoherence(1)).toBe(-120);
  });
});

describe('the charts', () => {
  it('the SNR gain where all three are known', () => {
    const g = H.gainSeries([sample(1), sample(2, { sb: NaN }), sample(3, { so: 7 })]);
    expect(g).toEqual([
      [1, 2],
      [3, -3],
    ]);
  });

  it('the gain chart’s halves: zero in the middle, each half to its furthest point (3 dB at least), in 3 dB steps', () => {
    expect(H.gainHalves([1, -2])).toEqual({ hi: 3, lo: -3 });
    expect(H.gainHalves([4, -13])).toEqual({ hi: 6, lo: -15 });
    expect(H.gainHalves([])).toEqual({ hi: 3, lo: -3 });
    const h = { hi: 6, lo: -15 };
    expect([H.gainY(0, h), H.gainY(3, h), H.gainY(9, h), H.gainY(-7.5, h), H.gainY(-30, h)]).toEqual([0, 0.5, 1, -0.5, -1]);
  });

  it('the level chart: 30 dB at least around what was seen, in 10 dB steps; none without levels', () => {
    expect(H.levelScale([sample(1, { a: -90, b: -92, out: -89 })])).toEqual({ lo: -110, hi: -70 });
    expect(H.levelScale([sample(1, { a: -60, b: -110, out: -80 })])).toEqual({ lo: -120, hi: -50 });
    expect(H.levelScale([sample(1, { a: NaN, b: -300, out: NaN })])).toBeNull();
    expect(H.levelScale([])).toBeNull();
  });

  it('time across: now at the right, a minute ago at the left', () => {
    expect([H.timeX(100, 100, 600), H.timeX(40, 100, 600), H.timeX(70, 100, 600)]).toEqual([600, 0, 300]);
  });

  it('the null’s trail: its last ten seconds, fading with age', () => {
    const p = { gainDb: 0, phaseDeg: 0 };
    const t = H.trail([sample(80, { null: p }), sample(91, { null: p }), sample(95, { null: p }), sample(98), sample(100, { null: p })]);
    expect(t.map((x) => x.alpha)).toEqual([(1 - 0.9) ** 2 * 0.9, (1 - 0.5) ** 2 * 0.9, 0.9]);
    expect(H.trail([])).toEqual([]);
  });

  it('the phase chart: the null’s dots (brighter the deeper), the phase in use broken where it wraps', () => {
    const ps = H.phaseSeries([
      sample(1, { null: { gainDb: 0, phaseDeg: 30 }, well: -30, w: { gainDb: 0, phaseDeg: 170 } }),
      sample(2, { null: { gainDb: 0, phaseDeg: 31 }, well: -2, w: { gainDb: 0, phaseDeg: 178 } }),
      sample(3, { w: { gainDb: 0, phaseDeg: -178 } }),
      sample(4, { w: { gainDb: 0, phaseDeg: -170 } }),
    ]);
    expect(ps.dots).toEqual([
      [1, 30, 1],
      [2, 31, 0.2],
    ]);
    expect(ps.runs).toEqual([
      [
        [1, 170],
        [2, 178],
      ],
      [
        [3, -178],
        [4, -170],
      ],
    ]);
  });

  it('B late over the last ten seconds, from the growing counter', () => {
    expect(H.lateRecently([sample(80, { late: 3 }), sample(91, { late: 5 }), sample(100, { late: 9 })])).toBe(4);
    expect(H.lateRecently([sample(100, { late: 9 })])).toBe(0);
    expect(H.lateRecently([])).toBe(0);
  });
});
