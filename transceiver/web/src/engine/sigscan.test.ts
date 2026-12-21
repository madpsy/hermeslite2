import { describe, expect, it } from 'vitest';
import { cleanSig, CONFIRM_GRACE_MS, isVoice, scanBands, markColour, qrmShown, SIG_DEFAULTS, Smart, toSpots, tuneHz, uncovered, voiceOnSpots, voiceShown, wanted } from './sigscan';
import { load } from './bandplan';
import { ScanSignal_Kind as K, type ScanSignal, type SignalScan } from '../wire/gen/control_pb';
import type { Spot } from './spots';

const NOW = 1_000_000;
const sig = (p: Partial<ScanSignal>): ScanSignal =>
  ({ id: 1, kind: K.VOICE, hz: 14_200_000, rawHz: 14_200_020, usb: true, widthHz: 2600, levelDbm: -79, snrDb: 20, firstMs: BigInt(NOW - 30_000), lastMs: BigInt(NOW - 1000), heldMs: 0, bestHeldMs: 0, label: 'S8', ...p }) as ScanSignal;
const scan = (signals: ScanSignal[], covered: [number, number][] = [[13_900_000, 14_500_000]]): SignalScan =>
  ({ signals, covered: covered.map(([lowHz, highHz]) => ({ lowHz, highHz })), nowMs: BigInt(NOW) }) as SignalScan;
const spot = (p: Partial<Spot>): Spot => ({ source: 'cluster', call: 'DL1ABC', hz: 14_200_000, mode: 'USB', comment: '', spotter: '', timeMs: 0, expiresMs: 1, argb: 0, ...p });
const plan = load(1);

describe('signal scan settings', () => {
  it('are made whole and kept in range; the old signal markers’ colour is Voice’s', () => {
    expect(cleanSig(null)).toEqual(SIG_DEFAULTS);
    expect(cleanSig({ signals: true, lifetimeS: 9999, voiceLifetimeS: 5, qrmGateS: 1, minSnrDb: 99, phoneOnly: false, colours: { signals: '#ABCDEF', qrm: 'red' }, smartOpacity: -5, smartDelayS: '20', smartMatchHz: 50, snap: 'yes' })).toEqual({
      ...SIG_DEFAULTS,
      lifetimeS: 300,
      voiceLifetimeS: 30,
      qrmGateS: 3,
      minSnrDb: 30,
      phoneOnly: false,
      colours: { voice: '#abcdef', qrm: '#ff0000' },
      smartOpacity: 0,
      smartDelayS: 20,
      smartMatchHz: 100,
    });
  });

  it('the scan is asked for while anything uses it', () => {
    expect(wanted(true, SIG_DEFAULTS, false)).toBe(true);
    expect(wanted(false, SIG_DEFAULTS, false)).toBe(false);
    expect(wanted(false, { ...SIG_DEFAULTS, qrm: true }, false)).toBe(true);
    expect(wanted(false, { ...SIG_DEFAULTS, smart: true }, false)).toBe(true);
    expect(wanted(false, SIG_DEFAULTS, true)).toBe(true);
  });
});

describe('what is shown', () => {
  it('voice: SSB and AM, within the amateur bands, heard within the lifetime, over the least SNR, in the phone segments', () => {
    const r = scan([
      sig({ id: 1 }),
      sig({ id: 2, kind: K.AM, hz: 3_750_000 }),
      sig({ id: 3, hz: 14_210_000, snrDb: 4 }),
      sig({ id: 4, hz: 14_220_000, lastMs: BigInt(NOW - 181_000) }),
      // (the CW segment: not shown; a carrier isn't voice)
      sig({ id: 5, hz: 14_030_000 }),
      sig({ id: 6, kind: K.CARRIER, hz: 14_240_000, bestHeldMs: 30_000 }),
      // (outside the amateur bands: never)
      sig({ id: 7, hz: 8_100_000 }),
    ]);
    expect(voiceShown(r, SIG_DEFAULTS, plan).map((s) => s.id)).toEqual([1, 2]);
    expect(voiceShown(r, { ...SIG_DEFAULTS, minSnrDb: 0, voiceLifetimeS: 200, phoneOnly: false }, plan).map((s) => s.id)).toEqual([1, 2, 3, 4, 5]);
    expect(isVoice(r.signals[1]!) && !isVoice(r.signals[5]!)).toBe(true);
  });

  it('QRM: held for the gate at some time, within the lifetime; narrow ones not in the digital or beacon segments', () => {
    const r = scan([
      sig({ id: 1, kind: K.CARRIER, hz: 14_240_000, widthHz: 50, bestHeldMs: 8000 }),
      sig({ id: 2, kind: K.CARRIER, hz: 14_241_000, widthHz: 50, bestHeldMs: 4000 }),
      // (FT8's segment: a data signal holds there)
      sig({ id: 3, kind: K.STEADY, hz: 14_075_500, widthHz: 300, bestHeldMs: 60_000 }),
      sig({ id: 4, kind: K.WIDEBAND, hz: 14_075_000, widthHz: 12_000, bestHeldMs: 60_000 }),
      sig({ id: 5, kind: K.CARRIER, hz: 14_243_000, bestHeldMs: 60_000, lastMs: BigInt(NOW - 70_000) }),
      sig({ id: 6 }),
    ]);
    expect(qrmShown(r, SIG_DEFAULTS, plan).map((s) => s.id)).toEqual([1, 4]);
  });
});

describe('marks as labels', () => {
  it('Voice spots with their S-meter reading, and QRM markers, as their switches show them', () => {
    const r = scan([sig({}), sig({ id: 2, kind: K.AM, hz: 7_100_000, widthHz: 8000, label: 'S9+10' }), sig({ id: 3, kind: K.CARRIER, hz: 14_240_000, widthHz: 50, bestHeldMs: 8000, label: 'S7' })]);
    const all = toSpots(r, true, { ...SIG_DEFAULTS, qrm: true }, plan, [], 5);
    expect(all.map((s) => [s.source, s.call, s.mode, s.hz])).toEqual([
      ['voice', 'Voice S8', 'USB', 14_200_000],
      ['voice', 'Voice S9+10', 'AM', 7_100_000],
      ['qrm', 'QRM7', '', 14_240_000],
    ]);
    expect(all[0]!.comment).toBe('Voice USB, 2.6 kHz wide, 20 dB over the noise');
    expect(all[2]!.comment).toBe('QRM: carrier, 50 Hz wide, held 8 s');
    expect(toSpots(r, false, { ...SIG_DEFAULTS, qrm: true }, plan, [], 5).map((s) => s.source)).toEqual(['qrm']);
    expect(toSpots(r, true, SIG_DEFAULTS, plan, [], 5).map((s) => s.source)).toEqual(['voice', 'voice']);
    expect(toSpots(null, true, SIG_DEFAULTS, plan, [], 5)).toEqual([]);
    expect(markColour(all[0]!, SIG_DEFAULTS)).toBe('#ffc800');
    expect(markColour(all[2]!, SIG_DEFAULTS)).toBe('#ff0000');
    expect(markColour(spot({}), SIG_DEFAULTS)).toBeNull();
  });

  it('a spotted station with voice on it carries the mark instead of a Voice spot beside it (not a broadcaster’s)', () => {
    const r = scan([sig({}), sig({ id: 2, hz: 14_250_000 })]);
    const near = spot({ hz: 14_201_200 });
    const eibi = spot({ source: 'eibi', hz: 14_250_500, mode: 'AM' });
    const marks = toSpots(r, true, SIG_DEFAULTS, plan, [near, eibi], 5);
    expect(marks.map((s) => s.hz)).toEqual([14_250_000]);
    expect([...voiceOnSpots(r, true, SIG_DEFAULTS, plan, [near, eibi, spot({ hz: 14_230_000 })])]).toEqual([near]);
    expect(voiceOnSpots(r, false, SIG_DEFAULTS, plan, [near]).size).toBe(0);
  });

  it('a click snaps to the step when asked', () => {
    expect(tuneHz(14_200_049, SIG_DEFAULTS, 100)).toBe(14_200_049);
    expect(tuneHz(14_200_049, { ...SIG_DEFAULTS, snap: true }, 100)).toBe(14_200_000);
    expect(tuneHz(14_200_049, { ...SIG_DEFAULTS, snap: true }, 0)).toBe(14_200_049);
  });

  it('the scan looks for voice in the plan’s bands, to their edges', () => {
    const b = scanBands(plan);
    expect(b.length).toBe(plan.bands.length);
    expect(b).toContainEqual({ lowHz: 7_000_000, highHz: 7_200_000 });
  });

  it('the bands not covered now', () => {
    const u = uncovered(scan([], [[6_990_000, 7_400_000], [14_000_000, 14_100_000]]), plan);
    expect(u).not.toContain('40');
    expect(u).not.toContain('20');
    expect(u).toContain('80');
    expect(uncovered(null, plan)).toEqual(plan.bands.map((b) => b.name));
  });
});

describe('smart spot filtering', () => {
  const c = { ...SIG_DEFAULTS, smart: true, smartDelayS: 30 };
  it('dims voice spots with no voice near, after the delay; leaves CW, digital and the marks alone', () => {
    const sm = new Smart();
    sm.on = 0;
    const far = spot({ hz: 14_250_000 });
    expect(sm.alpha(far, [14_200_000], c, 10_000)).toBe(1);
    expect(sm.alpha(far, [14_200_000], c, 40_000)).toBeCloseTo(0.2);
    expect(sm.alpha(far, [], c, 40_000)).toBe(1);
    expect(sm.alpha(spot({ hz: 14_200_900 }), [14_200_000], c, 40_000)).toBe(1);
    for (const mode of ['CW', 'FT8', 'RTTY', 'PSK31', 'JS8', 'WSPR']) expect(sm.alpha(spot({ hz: 14_250_000, mode }), [14_200_000], c, 40_000)).toBe(1);
    expect(sm.alpha(spot({ source: 'voice', hz: 14_250_000 }), [14_200_000], c, 40_000)).toBe(1);
    expect(sm.alpha(spot({ source: 'eibi', mode: 'AM', hz: 14_250_000 }), [14_200_000], c, 40_000)).toBe(1);
    expect(sm.alpha(far, [14_200_000], { ...c, smartOpacity: 100 }, 40_000)).toBe(0);
    expect(sm.alpha(far, [14_200_000], { ...c, smart: false }, 40_000)).toBe(1);
  });

  it('a confirmed spot stays bright for two minutes after its voice goes', () => {
    const sm = new Smart();
    const s = spot({});
    expect(sm.alpha(s, [14_200_000], c, 40_000)).toBe(1);
    expect(sm.alpha(s, [14_300_000], c, 40_000 + CONFIRM_GRACE_MS - 1)).toBe(1);
    expect(sm.alpha(s, [14_300_000], c, 40_000 + CONFIRM_GRACE_MS)).toBeCloseTo(0.2);
  });
});
