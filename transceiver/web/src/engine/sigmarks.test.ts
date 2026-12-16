import { describe, expect, it } from 'vitest';
import { cleanSig, CONFIRM_GRACE_MS, markColour, marksParams, SIG_DEFAULTS, Smart, toSpots, tuneHz } from './sigmarks';
import { load } from './bandplan';
import { Mode, type SignalMarker } from '../wire/gen/control_pb';
import type { Spot } from './spots';

const mk = (p: Partial<SignalMarker>): SignalMarker => ({ hz: 14_200_000, peakDbm: -90, usb: true, widthHz: 2700, qrm: false, voiceOnQrm: false, label: 'S7', ...p }) as SignalMarker;
const spot = (p: Partial<Spot>): Spot => ({ source: 'cluster', call: 'DL1ABC', hz: 14_200_000, mode: 'USB', comment: '', spotter: '', timeMs: 0, expiresMs: 1, argb: 0, ...p });

describe('signal marker settings', () => {
  it('are made whole and kept in range', () => {
    expect(cleanSig(null)).toEqual(SIG_DEFAULTS);
    expect(cleanSig({ signals: true, lifetimeS: 9999, qrmGateS: 1, colours: { signals: '#ABCDEF', qrm: 'red' }, smartOpacity: -5, smartDelayS: '20', smartMatchHz: 50, snap: 'yes' })).toEqual({
      ...SIG_DEFAULTS,
      signals: true,
      lifetimeS: 300,
      qrmGateS: 3,
      colours: { signals: '#abcdef', qrm: '#ff0000' },
      smartOpacity: 0,
      smartDelayS: 20,
      smartMatchHz: 100,
    });
  });

  it('go to the server with the phone segments and the sideband; smart filtering asks for voice markers', () => {
    const plan = load(1);
    const p = marksParams({ ...SIG_DEFAULTS, qrm: true }, plan, Mode.LSB);
    expect(p).toMatchObject({ signals: false, qrm: true, lifetimeS: 60, qrmGateS: 6, sideband: 2 });
    expect(p.voice).toContainEqual({ lowHz: 14_112_000, highHz: 14_350_000 });
    expect(p.voice.length).toBe(plan.bands.flatMap((b) => b.segments).filter((s) => s.kind === 'phone').length);
    expect(marksParams({ ...SIG_DEFAULTS, smart: true }, plan, Mode.USB)).toMatchObject({ signals: true, sideband: 1 });
    expect(marksParams(SIG_DEFAULTS, plan, Mode.AM).sideband).toBe(0);
  });
});

describe('markers as labels', () => {
  it('voice and QRM as their switches show them, in their colours', () => {
    const ms = [mk({}), mk({ hz: 14_180_000, qrm: true, label: 'QRM9', widthHz: 60 }), mk({ voiceOnQrm: true, usb: false })];
    const all = toSpots(ms, { ...SIG_DEFAULTS, signals: true, qrm: true }, 5);
    expect(all.map((s) => [s.source, s.call, s.mode])).toEqual([
      ['signal', 'S7', 'USB'],
      ['qrm', 'QRM9', ''],
      ['signal', 'S7', 'LSB'],
    ]);
    expect(all[2]!.comment).toBe('Voice on a QRM channel, 2700 Hz wide');
    expect(toSpots(ms, { ...SIG_DEFAULTS, qrm: true, smart: true }, 5).map((s) => s.source)).toEqual(['qrm']);
    expect(toSpots(ms, SIG_DEFAULTS, 5)).toEqual([]);
    expect(markColour(all[0]!, SIG_DEFAULTS)).toBe('#ffc800');
    expect(markColour(all[1]!, SIG_DEFAULTS)).toBe('#ff0000');
    expect(markColour(spot({}), SIG_DEFAULTS)).toBeNull();
  });

  it('a click snaps to the step when asked', () => {
    expect(tuneHz(14_200_049, SIG_DEFAULTS, 100)).toBe(14_200_049);
    expect(tuneHz(14_200_049, { ...SIG_DEFAULTS, snap: true }, 100)).toBe(14_200_000);
    expect(tuneHz(14_200_049, { ...SIG_DEFAULTS, snap: true }, 0)).toBe(14_200_049);
  });
});

describe('smart spot filtering', () => {
  const c = { ...SIG_DEFAULTS, smart: true, smartDelayS: 30 };
  it('dims voice spots with no signal near, after the delay; leaves CW, digital and markers alone', () => {
    const sm = new Smart();
    sm.on = 0;
    const far = spot({ hz: 14_250_000 });
    expect(sm.alpha(far, [14_200_000], c, 10_000)).toBe(1); // (within the delay)
    expect(sm.alpha(far, [14_200_000], c, 40_000)).toBeCloseTo(0.2);
    expect(sm.alpha(far, [], c, 40_000)).toBe(1); // (nothing marked anywhere: nothing to go by)
    expect(sm.alpha(spot({ hz: 14_200_900 }), [14_200_000], c, 40_000)).toBe(1);
    expect(sm.alpha(spot({ call: 'G4XYZ', hz: 14_201_100 }), [14_200_000], c, 40_000)).toBeCloseTo(0.2);
    for (const mode of ['CW', 'FT8', 'RTTY', 'PSK31', 'JS8', 'WSPR']) expect(sm.alpha(spot({ hz: 14_250_000, mode }), [14_200_000], c, 40_000)).toBe(1);
    expect(sm.alpha(spot({ source: 'signal', hz: 14_250_000 }), [14_200_000], c, 40_000)).toBe(1);
    expect(sm.alpha(spot({ source: 'eibi', mode: 'AM', hz: 14_250_000 }), [14_200_000], c, 40_000)).toBe(1);
    expect(sm.alpha(far, [14_200_000], { ...c, smartOpacity: 100 }, 40_000)).toBe(0);
    expect(sm.alpha(far, [14_200_000], { ...c, smart: false }, 40_000)).toBe(1);
  });

  it('a confirmed spot stays bright for two minutes after its signal goes', () => {
    const sm = new Smart();
    const s = spot({});
    expect(sm.alpha(s, [14_200_000], c, 60_000)).toBe(1);
    expect(sm.alpha(s, [14_100_000], c, 60_000 + CONFIRM_GRACE_MS - 1)).toBe(1);
    expect(sm.alpha(s, [14_100_000], c, 60_000 + CONFIRM_GRACE_MS)).toBeCloseTo(0.2);
    sm.prune(60_000 + CONFIRM_GRACE_MS);
    expect(sm.alpha(s, [14_100_000], c, 60_000 + 10)).toBeCloseTo(0.2);
  });
});
