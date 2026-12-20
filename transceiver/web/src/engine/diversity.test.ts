import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import { DivAlign, DivAuto, DiversitySchema, DiversityStateSchema, DivLock, DivPartnerState, DivRef, DivSource, type DiversityState } from '../wire/gen/control_pb';
import * as D from './diversity';

const near = (a: number, b: number, eps = 1e-9) => expect(Math.abs(a - b)).toBeLessThan(eps);

describe('the settings and their defaults', () => {
  it('none: combined, Peak kept adjusting, 0.2 s, A the reference, Select 3 dB / 0.5 s / 2 s', () => {
    expect(D.settingsOf(undefined)).toEqual({
      on: false,
      partnerRadioId: 0,
      source: DivSource.DIV_COMBINED,
      auto: DivAuto.DIV_PEAK,
      hold: false,
      manual: false,
      manualGainDb: 0,
      manualPhaseDeg: 0,
      averagingS: 0.2,
      reference: DivRef.A,
      targetOn: false,
      targetLowHz: 0,
      targetHighHz: 0,
      selectMarginDb: 3,
      selectHoldS: 0.5,
      selectDwellS: 2,
    });
  });

  it('zeros read as the server reads them; an explicit dwell of 0 stays 0', () => {
    const d = D.settingsOf(create(DiversitySchema, { on: true }));
    expect([d.averagingS, d.selectMarginDb, d.selectHoldS, d.selectDwellS]).toEqual([0.2, 3, 0.5, 2]);
    expect(D.settingsOf(create(DiversitySchema, { selectDwellS: 0 })).selectDwellS).toBe(0);
  });

  it('a change sends the whole message over what the receiver has, in range', () => {
    const cur = create(DiversitySchema, { on: true, source: DivSource.DIV_STEREO, averagingS: 1, selectMarginDb: 6 });
    const p = D.divParams(cur, { auto: DivAuto.DIV_NULL, averagingS: 9, selectHoldS: 0.01, manualGainDb: 99, manualPhaseDeg: 270 });
    expect(p).toMatchObject({ on: true, source: DivSource.DIV_STEREO, auto: DivAuto.DIV_NULL, averagingS: 2, selectMarginDb: 6, selectHoldS: 0.1, manualGainDb: 40, manualPhaseDeg: -90 });
    expect(D.divParams(undefined, { on: true })).toEqual({ ...D.DEFAULTS, on: true });
    // (what's sent makes a valid message, every field kept)
    const m = create(DiversitySchema, p);
    expect(D.settingsOf(m)).toEqual(p);
  });
});

describe('the weight as gain and phase, or complex', () => {
  it('round trips', () => {
    for (const p of [
      { gainDb: 0, phaseDeg: 0 },
      { gainDb: -6, phaseDeg: 90 },
      { gainDb: 12.5, phaseDeg: -135 },
      { gainDb: 3, phaseDeg: 180 },
    ]) {
      const back = D.toPolar(D.toCx(p));
      near(back.gainDb, p.gainDb);
      near(back.phaseDeg, p.phaseDeg);
    }
  });

  it('known points', () => {
    const c = D.toCx({ gainDb: 20, phaseDeg: 90 });
    near(c.re, 0);
    near(c.im, 10);
    expect(D.toPolar({ re: -1, im: 0 })).toEqual({ gainDb: 0, phaseDeg: 180 });
    expect(D.toPolar({ re: 0, im: 0 })).toEqual({ gainDb: -Infinity, phaseDeg: 0 });
  });

  it('angles wrap into (−180, 180]', () => {
    expect([D.wrapDeg(190), D.wrapDeg(-190), D.wrapDeg(-180), D.wrapDeg(540), D.wrapDeg(0)]).toEqual([-170, 170, 180, 180, 0]);
  });

  it('a weight from the wire: absent is unknown', () => {
    expect(D.polarOf(undefined)).toBeNull();
    expect(D.polarOf({ gainDb: 1, phaseDeg: 2 } as never)).toEqual({ gainDb: 1, phaseDeg: 2 });
    expect(D.polarOf({ gainDb: NaN, phaseDeg: 2 } as never)).toBeNull();
  });
});

describe('the pad: how loud any weight would be', () => {
  const pad: D.Pad = { aa: 4, bb: 1, abRe: 1, abIm: -1, floor: 0.5 };

  it('aa + |w|² bb + 2 Re(conj(w) ab)', () => {
    expect(D.padLevel(pad, { re: 0, im: 0 })).toBe(4);
    // w = 1: 4 + 1 + 2·1
    expect(D.padLevel(pad, { re: 1, im: 0 })).toBe(7);
    // w = i: conj(i)·(1 − i) = −i·(1 − i) = −1 − i → Re −1: 4 + 1 − 2
    expect(D.padLevel(pad, { re: 0, im: 1 })).toBe(3);
    // against the complex arithmetic done longhand
    const w = { re: 0.3, im: -1.7 };
    const re = w.re * pad.abRe + w.im * pad.abIm; // Re(conj(w)·ab)
    near(D.padLevel(pad, w), pad.aa + (w.re ** 2 + w.im ** 2) * pad.bb + 2 * re);
  });

  it('against A: what’s heard (scaled as the output is, when B weighted is louder than A) over A alone; the well; the null is −ab/bb', () => {
    // w = 0: A alone, 0 dB
    near(D.againstA(pad, { re: 0, im: 0 }), 0);
    // w = 1 (B weighted under A: no scaling): 7/4
    near(D.againstA(pad, { re: 1, im: 0 }), 10 * Math.log10(7 / 4));
    // w = 2 (B weighted at A's level, |w|²·bb/aa = 1: still none): 4 + 4 + 4
    near(D.padHeard(pad, { re: 2, im: 0 }), 12);
    // w = 4 (B weighted 4× A's power: scaled by 1/4): (4 + 16 + 8) / 4
    near(D.padHeard(pad, { re: 4, im: 0 }), 7);
    near(D.againstA(pad, { re: 4, im: 0 }), 10 * Math.log10(7 / 4));
    const n = D.padNull(pad);
    expect(n).toEqual({ re: -1, im: 1 });
    near(D.padLevel(pad, n), 2); // aa − |ab|²/bb
    for (const w of [
      { re: -0.9, im: 1 },
      { re: -1, im: 1.1 },
      { re: 0, im: 0 },
    ])
      expect(D.padLevel(pad, w)).toBeGreaterThan(D.padLevel(pad, n));
    // the well: 1 − |ab|²/(aa·bb) = 1 − 2/4
    near(D.wellDb(pad), 10 * Math.log10(0.5));
    // a perfect null: held at −120 dB
    const deep: D.Pad = { aa: 1, bb: 1, abRe: -1, abIm: 0, floor: 1 };
    expect(D.againstA(deep, { re: 1, im: 0 })).toBe(-120);
    expect(D.wellDb(deep)).toBe(-120);
  });

  it('a state’s pad, or none until measured (the floor not needed)', () => {
    const s = create(DiversityStateSchema, { padAa: 4, padBb: 1, padAbRe: 1, padAbIm: -1, padFloor: 0.5 });
    expect(D.padOf(s)).toEqual(pad);
    expect(D.padOf(create(DiversityStateSchema, { padAa: 4, padBb: 1 }))?.floor).toBeNaN();
    expect(D.padOf(create(DiversityStateSchema, {}))).toBeNull();
    expect(D.padOf(undefined)).toBeNull();
  });

  it('the well’s colours: a dark ground at 0 dB, teal the deeper (full at −30), red louder than A (full at +9)', () => {
    expect(D.wellColour(0)).toEqual([9, 11, 19]);
    expect(D.wellColour(-30)).toEqual([40, 215, 175]);
    expect(D.wellColour(-90)).toEqual([40, 215, 175]);
    expect(D.wellColour(9)).toEqual([150, 44, 40]);
    expect(D.wellColour(4.5)).toEqual([80, 28, 30]);
    const half = D.wellColour(-15);
    const u = 0.5 ** 0.75;
    expect(half).toEqual([Math.round(9 + 31 * u), Math.round(11 + 204 * u), Math.round(19 + 156 * u)]);
  });

  it('the shading: the disc only, each pixel the colour of its weight against A, the well brightest at the null', () => {
    const n = 41;
    const px = D.shade(pad, n);
    expect(px.length).toBe(n * n * 4);
    expect(px[3]).toBe(0); // (a corner: outside)
    expect(px[(20 * n + 20) * 4 + 3]).toBe(255);
    // each pixel: its weight's colour; the brightest where the least is let through
    let best = -1;
    let bi = 0;
    let least = Infinity;
    let li = 0;
    for (let k = 0; k < n * n; k++) {
      if (!px[k * 4 + 3]) continue;
      const w = D.toCx(D.plotPolar((((k % n) + 0.5) / n) * 2 - 1, ((Math.floor(k / n) + 0.5) / n) * 2 - 1));
      const db = D.againstA(pad, w);
      expect([px[k * 4], px[k * 4 + 1], px[k * 4 + 2]]).toEqual(D.wellColour(db));
      if (px[k * 4 + 1]! > best) [best, bi] = [px[k * 4 + 1]!, k];
      if (db < least) [least, li] = [db, k];
    }
    expect(px[li * 4 + 1]).toBe(best);
    expect(bi).toBeGreaterThan(-1);
    // (that's under A: teal)
    expect(least).toBeLessThan(0);
  });

  it('how far to the null', () => {
    expect(D.toNull({ gainDb: 3, phaseDeg: 170 }, { gainDb: 1, phaseDeg: -170 })).toEqual({ gainDb: 2, phaseDeg: -20 });
  });
});

describe('the weight circle', () => {
  it('gain outwards, linear in dB, from −60 dB at the centre to +40 at the edge, held inside', () => {
    expect([D.radiusOf(-60), D.radiusOf(0), D.radiusOf(40), D.radiusOf(-99), D.radiusOf(99), D.radiusOf(-20)]).toEqual([0, 0.6, 1, 0, 1, 0.4]);
    expect([D.gainAt(0), D.gainAt(0.6), D.gainAt(1), D.gainAt(2)]).toEqual([-60, 0, 40, 40]);
  });

  it('phase round: 0° right, 90° up (y down as drawn), round trips', () => {
    const r = D.plotXY({ gainDb: 40, phaseDeg: 0 });
    near(r.x, 1);
    near(r.y, 0);
    const u = D.plotXY({ gainDb: 0, phaseDeg: 90 });
    near(u.x, 0);
    near(u.y, -0.6);
    const p = { gainDb: 7.5, phaseDeg: -120 };
    const xy = D.plotXY(p);
    const back = D.plotPolar(xy.x, xy.y);
    near(back.gainDb, p.gainDb);
    near(back.phaseDeg, p.phaseDeg);
    // (no gain at all: at the centre)
    expect(D.plotXY({ gainDb: -Infinity, phaseDeg: 45 })).toEqual({ x: 0, y: -0 });
  });

  it('a drag sets the manual weight (B against A): as drawn with A the reference, inverted with B', () => {
    // 0.6 out, straight up: 0 dB, 90°
    expect(D.dragToManual(0, -0.6, DivRef.A)).toEqual({ manualGainDb: 0, manualPhaseDeg: 90 });
    // three quarters out, to the left: +15 dB, 180°
    expect(D.dragToManual(-0.75, 0, DivRef.A)).toEqual({ manualGainDb: 15, manualPhaseDeg: 180 });
    // B the reference: the plot is A against B, so the manual weight is its inverse
    expect(D.dragToManual(-0.75, 0, DivRef.B)).toEqual({ manualGainDb: -15, manualPhaseDeg: 180 });
    expect(D.dragToManual(0.6 * Math.cos(Math.PI / 4), -0.6 * Math.sin(Math.PI / 4), DivRef.B)).toEqual({ manualGainDb: -0, manualPhaseDeg: -45 });
    // beyond the edge: on it; the centre: −60 dB
    expect(D.dragToManual(3, 0, DivRef.A)).toEqual({ manualGainDb: 40, manualPhaseDeg: 0 });
    expect(D.dragToManual(0, 0, DivRef.A).manualGainDb).toBe(-60);
    // to 0.1 dB and the degree
    const m = D.dragToManual(0.5123, -0.0101, DivRef.A);
    expect(m.manualGainDb * 10).toBe(Math.round(m.manualGainDb * 10));
    expect(Number.isInteger(m.manualPhaseDeg)).toBe(true);
  });

  it('the frames swap both ways', () => {
    const p = { gainDb: 4, phaseDeg: 30 };
    expect(D.swapFrame(p, DivRef.A)).toEqual(p);
    expect(D.swapFrame(D.swapFrame(p, DivRef.B), DivRef.B)).toEqual(p);
  });

  it('the arrow keys move the weight', () => {
    const p = { gainDb: 0, phaseDeg: 0 };
    expect(D.nudge(p, 'ArrowUp', false)).toEqual({ gainDb: 0.5, phaseDeg: 0 });
    expect(D.nudge(p, 'ArrowDown', true)).toEqual({ gainDb: -3, phaseDeg: 0 });
    expect(D.nudge(p, 'ArrowLeft', false)).toEqual({ gainDb: 0, phaseDeg: 2 });
    expect(D.nudge({ gainDb: 30, phaseDeg: -175 }, 'ArrowRight', true)).toEqual({ gainDb: 30, phaseDeg: 170 });
    expect(D.nudge({ gainDb: 39, phaseDeg: 0 }, 'ArrowUp', true)!.gainDb).toBe(40);
    expect(D.nudge(p, 'Enter', false)).toBeNull();
  });
});

describe('the slice’s spectrum', () => {
  it('one byte a bin: dB = min + v / 2', () => {
    expect([...D.decodeSpec(new Uint8Array([0, 1, 40, 255]), -140)]).toEqual([-140, -139.5, -120, -12.5]);
    expect(D.decodeSpec(undefined, -140).length).toBe(0);
    expect(D.decodeSpec(new Uint8Array(), -140).length).toBe(0);
  });

  it('bins across the span', () => {
    expect(D.binHz(0, 4, -2000, 2000)).toBe(-1500);
    expect(D.binHz(3, 4, -2000, 2000)).toBe(1500);
  });

  it('a state’s slice, or none while it sends none', () => {
    const s = create(DiversityStateSchema, { specLoHz: -24000, specHiHz: 24000, specDbMin: -150, specA: new Uint8Array([2, 4]), specB: new Uint8Array([6, 8]), specOut: new Uint8Array([10, 12]) });
    const sl = D.sliceOf(s)!;
    expect([sl.lo, sl.hi, [...sl.a], [...sl.b], [...sl.out]]).toEqual([-24000, 24000, [-149, -148], [-147, -146], [-145, -144]]);
    expect(D.sliceOf(create(DiversityStateSchema, {}))).toBeNull();
    expect(D.sliceOf(create(DiversityStateSchema, { specLoHz: -10, specHiHz: 10 }))).toBeNull();
    expect(D.sliceOf(undefined)).toBeNull();
  });
});

describe('the target band dragged across the spectrum', () => {
  it('x ↔ Hz, held inside', () => {
    expect(D.xToHz(0, 400, -2000, 2000)).toBe(-2000);
    expect(D.xToHz(200, 400, -2000, 2000)).toBe(0);
    expect(D.xToHz(-50, 400, -2000, 2000)).toBe(-2000);
    expect(D.xToHz(900, 400, -2000, 2000)).toBe(2000);
    expect(D.hzToX(1000, 400, -2000, 2000)).toBe(300);
  });

  it('either way, to 10 Hz; too short is a click', () => {
    expect(D.dragTarget(220, 300, 400, -2000, 2000)).toEqual({ targetLowHz: 200, targetHighHz: 1000 });
    expect(D.dragTarget(300, 220, 400, -2000, 2000)).toEqual({ targetLowHz: 200, targetHighHz: 1000 });
    expect(D.dragTarget(201.3, 266.6, 400, -2000, 2000)).toEqual({ targetLowHz: 10, targetHighHz: 670 });
    expect(D.dragTarget(200, 203, 400, -2000, 2000)).toBeNull();
    expect(D.dragTarget(-100, 1000, 400, -2000, 2000)).toEqual({ targetLowHz: -2000, targetHighHz: 2000 });
  });
});

describe('the words', () => {
  const st = (o: Parameters<typeof create<typeof DiversityStateSchema>>[1] = {}) =>
    create(DiversityStateSchema, { partner: DivPartnerState.DIV_PARTNER_RUNNING, partnerName: 'HL2 70', lock: DivLock.LOCKED, align: DivAlign.ALIGNED, combining: true, ...o });
  const on = { ...D.DEFAULTS, on: true };

  it('the toggle: off, starting, no partner, unavailable, clock, checking, locked, not locked', () => {
    expect(D.toggleStatus(D.DEFAULTS, st())).toBeNull();
    expect(D.toggleStatus(on, undefined)?.text).toBe('Starting');
    expect(D.toggleStatus(on, st({ partner: DivPartnerState.DIV_PARTNER_NONE }))).toMatchObject({ text: 'No partner', tone: 'bad' });
    expect(D.toggleStatus(on, st({ partner: DivPartnerState.DIV_PARTNER_UNAVAILABLE, partnerProblem: 'not answering' }))).toMatchObject({ text: 'Unavailable', tone: 'bad', title: "HL2 70 isn't available: not answering" });
    expect(D.toggleStatus(on, st({ partner: DivPartnerState.DIV_PARTNER_STARTING }))?.text).toBe('Starting');
    expect(D.toggleStatus(on, st({ clockProblem: 'HL2 70 lost its reference' }))).toMatchObject({ text: 'Clock', tone: 'bad', title: 'HL2 70 lost its reference' });
    expect(D.toggleStatus(on, st({ lock: DivLock.CHECKING, combining: false }))?.text).toBe('Checking');
    expect(D.toggleStatus(on, st())).toMatchObject({ text: 'Locked', tone: 'ok' });
    expect(D.toggleStatus(on, st({ lock: DivLock.NOT_LOCKED }))).toMatchObject({ text: 'Not locked', tone: 'warn' });
    // (not combining anyway: no warning)
    expect(D.toggleStatus({ ...on, source: DivSource.DIV_SELECT }, st({ lock: DivLock.NOT_LOCKED }))?.tone).toBe('dim');
  });

  it('an RSPduo’s two tuners: pairable by key, one clock, no filters, lined up by their shared count, the dual-tuner cost', () => {
    expect([D.usbPairable('sdrplay:2234ABCD:1'), D.usbPairable('sdrplay:2234ABCD:2')]).toEqual([true, true]);
    expect([D.usbPairable('sdrplay:1A0001:0'), D.usbPairable('airspyhf:3B5A'), D.usbPairable(undefined)]).toEqual([false, false, false]);
    const names = { a: 'RSPduo tuner 1', b: '' };
    const lines = D.statusLines(st({ oneDevice: true, partnerKey: 'sdrplay:2234ABCD:2', partnerName: 'RSPduo tuner 2', lock: DivLock.CHECKING, kTicks: 0 }), on, names).map((l) => l.text);
    expect(lines).toEqual([
      'Receiving on RSPduo tuner 1 (A) and RSPduo tuner 2 (B).',
      D.DUAL_TUNER_NOTE,
      '● One RSPduo: both tuners on its one clock; the phase between them being watched…',
      'Lined up by the sample count the two tuners share (to the sample, nothing to search for).',
      'A + B: Peak kept adjusting (the best signal).',
    ]);
    expect(D.toggleStatus(on, st({ oneDevice: true }))?.title).toBe('The RSPduo’s two tuners: one clock, the phase between them holding');
    // (B still starting: said, with what both tuners at once costs)
    const starting = D.statusLines(st({ oneDevice: true, partnerName: 'RSPduo tuner 2', partner: DivPartnerState.DIV_PARTNER_STARTING }), on, names).map((l) => l.text);
    expect(starting).toEqual(['Starting RSPduo tuner 2…', D.DUAL_TUNER_NOTE]);
  });

  it('the window’s sentences', () => {
    const names = { a: 'HL2 67', b: 'HL2 70' };
    expect(D.statusLines(st(), D.DEFAULTS, names)).toEqual([{ text: 'Diversity is off: you hear HL2 67 alone.', tone: 'dim' }]);
    expect(D.statusLines(undefined, on, names)[0]!.text).toBe('Starting…');
    const ok = D.statusLines(st({ turnHz: -0.0004, scatterDeg: 3.2, kTicks: 12, residualUs: 0.4, sdUs: 0.1 }), on, names).map((l) => l.text);
    expect(ok).toEqual([
      'Receiving on HL2 67 (A) and HL2 70 (B).',
      'Filters: matched (B uses A’s receive filters).',
      '● In step: one clock, the phase between them holding (scatter 3°).',
      'Lined up: B 12 ticks from A (residual 0.40 µs, scatter ±0.10 µs).',
      'A + B: Peak kept adjusting (the best signal).',
    ]);
    const bad = D.statusLines(st({ lock: DivLock.NOT_LOCKED, turnHz: 1.5, combining: false }), on, names);
    expect(bad[2]).toMatchObject({ tone: 'bad' });
    expect(bad[2]!.text).toContain('turns at 1.50 Hz');
    expect(bad[4]).toEqual({ text: 'A + B is paused: you hear A alone. It starts by itself once the two are in step and lined up.', tone: 'warn' });
    // (not linked, as wired: said so, not as a fault)
    expect(D.statusLines(st({ lock: DivLock.NOT_LOCKED, combining: false }), on, { ...names, wired: 'none' })[2]!.text).toContain('as wired');
    expect(D.statusLines(st({ partner: DivPartnerState.DIV_PARTNER_UNAVAILABLE, partnerProblem: 'in use by another user' }), on, names)[0]).toEqual({
      text: "HL2 70 isn't available: in use by another user. You hear HL2 67 alone.",
      tone: 'bad',
    });
    expect(D.statusLines(st({ partner: DivPartnerState.DIV_PARTNER_NONE }), on, names)).toHaveLength(1);
    expect(D.statusLines(st({ clockProblem: 'HL2 70 is on its crystal.' }), on, names)[1]).toEqual({ text: 'Clock: HL2 70 is on its crystal.', tone: 'bad' });
    const sel = D.statusLines(st({ selectedB: true, switches: 1, sinceSwitchS: 75 }), { ...on, source: DivSource.DIV_SELECT }, names);
    expect(sel[4]!.text).toBe('Highest SNR: Hearing B now · 1 switch, the last 1 min 15 s ago.');
    expect(D.statusLines(st({ stale: true }), { ...on, auto: DivAuto.DIV_OFF }, names).some((l) => l.text.includes('no longer applies'))).toBe(true);
    expect(D.statusLines(st({ bLate: 2n, bGaps: 1n }), on, names).at(-1)!.text).toBe("B's samples came late 2 times (A alone then) · 1 gap.");
  });

  it('the receive filters: matched, or the problem as a warning; the pins as a detail', () => {
    const names = { a: 'HL2 67', b: 'HL2 70' };
    const m = D.statusLines(st({ rxOcA: 0x41, rxOcB: 0x41 }), on, names)[1]!;
    expect(m).toEqual({ text: 'Filters: matched (B uses A’s receive filters).', tone: 'ok', detail: 'Filter pins: A 0x41, B 0x41' });
    expect(D.filterLine({ filterProblem: 'B is catching up', rxOcA: 0x41, rxOcB: 0x01 })).toEqual({ text: 'Filters: B is catching up.', tone: 'warn', detail: 'Filter pins: A 0x41, B 0x01' });
    expect(D.filterLine({ filterProblem: 'the boards differ.', rxOcA: 0, rxOcB: 0 }).text).toBe('Filters: the boards differ.');
    // (only once the partner runs)
    expect(D.statusLines(st({ partner: DivPartnerState.DIV_PARTNER_STARTING }), on, names).some((l) => l.text.startsWith('Filters'))).toBe(false);
    expect(D.statusLines(st({ turnHz: 0.25 }), on, names)[2]!.text).toContain('turning 0.250 Hz');
  });

  it('combining in words', () => {
    expect(D.combiningText({ auto: DivAuto.DIV_NULL, hold: true, manual: false })).toBe('Null, held');
    expect(D.combiningText({ auto: DivAuto.DIV_NULL, hold: false, manual: false })).toBe('Null kept adjusting (cancelling what both antennas hear)');
    expect(D.combiningText({ auto: DivAuto.DIV_OFF, hold: false, manual: true })).toBe('the weight set by hand');
    expect(D.combiningText({ auto: DivAuto.DIV_OFF, hold: false, manual: false })).toBe('the weight set once');
  });

  it('the improvement over the better receiver', () => {
    expect(D.improvementDb({ snrADb: 10, snrBDb: 14, snrOutDb: 17 })).toBe(3);
    expect(Number.isNaN(D.improvementDb({ snrADb: NaN, snrBDb: NaN, snrOutDb: 17 }))).toBe(true);
    expect(D.fmtSince(3725)).toBe('1 h 2 min');
    expect(D.selectText({ selectedB: false, switches: 0, sinceSwitchS: 0 })).toBe('Hearing A now · 0 switches');
  });
});

describe('waiting for A + B', () => {
  const st = (p: Omit<Partial<DiversityState>, '$typeName'>) => create(DiversityStateSchema, p);
  it('says nothing while combining or before a state', () => {
    expect(D.waitingText(undefined, null)).toBeNull();
    expect(D.waitingText(st({ combining: true }), 'Null')).toBeNull();
  });
  it('says what it waits for, in order: the clocks, lining up, the lock', () => {
    expect(D.waitingText(st({ clockProblem: '.70: checking' }), null)).toContain('the radios’ clocks are checked');
    expect(D.waitingText(st({ align: DivAlign.ACQUIRING }), null)).toContain('A and B are lined up');
    expect(D.waitingText(st({ align: DivAlign.ALIGNED, lock: DivLock.CHECKING }), null)).toContain('seen on one clock');
    expect(D.waitingText(st({ align: DivAlign.ALIGNED, lock: DivLock.NOT_LOCKED }), null)).toContain('back on one clock');
  });
  it('a press while waiting is said to be done then', () => {
    expect(D.waitingText(st({ align: DivAlign.ACQUIRING }), 'Null')).toBe('Null: done once A and B are lined up, when A + B starts.');
    expect(D.waitingText(st({ align: DivAlign.ACQUIRING }), null)).toMatch(/pressed now act then/);
  });
});

describe('combining before the phase is seen holding', () => {
  const st = (p: Omit<Partial<DiversityState>, '$typeName'>) =>
    create(DiversityStateSchema, { partner: DivPartnerState.DIV_PARTNER_RUNNING, lock: DivLock.CHECKING, align: DivAlign.ALIGNED, ...p });
  const on = D.settingsOf(create(DiversitySchema, { on: true }));
  it('the chip and the line say it combines, not that it checks', () => {
    expect(D.toggleStatus(on, st({ combining: true }))).toMatchObject({ text: 'On', tone: 'ok' });
    expect(D.toggleStatus(on, st({ combining: false }))).toMatchObject({ text: 'Checking', tone: 'dim' });
    const lines = (c: boolean) => D.statusLines(st({ combining: c }), on, { a: 'A', b: 'B' }).map((l) => l.text);
    expect(lines(true).some((t) => t.startsWith('● One clock, as both radios show'))).toBe(true);
    expect(lines(false)).toContain('Checking that the two radios are on one clock…');
  });
});
