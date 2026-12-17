import { describe, expect, it } from 'vitest';
import { angle, barOf, cleanOpts, estimatedAmp, levelOf, logAt, METER_DEFAULTS, MF, nextTx, pivot, twinPower, txScale, txSecond, wattLabel } from './smeter';
import { along } from './analog';
import type { TxStatus } from '../wire/gen/control_pb';

const st = (p: Partial<TxStatus>) => ({ maxPowerW: 5, fwdW: 0, revW: 0, swr: 1, swrBackoff: 2, swrTrip: 3, alcDb: 0, compressorDb: 0, micDbfs: -120, rehearse: false, ...p }) as TxStatus;

describe('the meter panel', () => {
  it('keeps its options whole: a bad or missing one is the default', () => {
    expect(cleanOpts(null)).toBeUndefined();
    expect(cleanOpts({})).toEqual(METER_DEFAULTS);
    expect(cleanOpts({ peak: false, speed: 'slow', face: 'lamp', tx: 'swr', vfoBar: true })).toEqual({ peak: false, speed: 'slow', face: 'lamp', tx: 'swr', vfoBar: true });
    expect(cleanOpts({ speed: 'warp', tx: 'volts', peak: 'yes' })).toEqual(METER_DEFAULTS);
  });

  it('reads power on a square-root scale, its limit a warning zone', () => {
    const s = txScale('pwr', st({ fwdW: 1.5 }), true);
    expect(s.name).toBe('PO');
    expect(s.text).toBe('1.50 W');
    expect(s.frac).toBeCloseTo(Math.sqrt(1.5 / 6));
    expect(s.zones[0]!.from).toBeCloseTo(Math.sqrt(5 / 6));
    expect(s.ticks.at(-1)).toEqual({ at: 1, label: '6' });
    expect(levelOf(s)).toBe('');
    expect(levelOf(txScale('pwr', st({ fwdW: 5.5 }), true))).toBe('warn');
  });

  it('rests while not keyed, and shows SWR only with power going out', () => {
    expect(txScale('pwr', st({ fwdW: 4 }), false).frac).toBe(0);
    expect(txScale('swr', st({ fwdW: 0.01, swr: 2.5 }), true).text).toBe('—');
    const s = txScale('swr', st({ fwdW: 4, swr: 3.2 }), true);
    expect(s.text).toBe('3.20:1');
    expect(levelOf(s)).toBe('alarm');
    expect(levelOf(txScale('swr', st({ fwdW: 4, swr: 2.2 }), true))).toBe('warn');
  });

  it('reads ALC and compression as gain reduction, the mic while rehearsing too', () => {
    expect(txScale('alc', st({ alcDb: -3 }), true)).toMatchObject({ frac: 0.3, text: '3.0 dB' });
    expect(txScale('comp', st({ compressorDb: -10 }), true)).toMatchObject({ frac: 0.5, text: '10.0 dB' });
    expect(txScale('mic', st({ micDbfs: -10, rehearse: true }), false)).toMatchObject({ frac: 0.75, text: '-10.0 dB' });
    expect(txScale('mic', st({ micDbfs: -10 }), false).text).toBe('—');
  });

  it('draws both scales on the face: their ends inside it, the pivot out of sight below', () => {
    expect(pivot.y).toBeGreaterThan(MF.H);
    for (const f of [0, 1]) {
      for (const r of [MF.R, MF.R2]) {
        const p = along(pivot, angle(f), r);
        expect(p.x).toBeGreaterThan(0);
        expect(p.x).toBeLessThan(MF.W);
        expect(p.y).toBeGreaterThan(0);
        expect(p.y).toBeLessThan(MF.H - 30);
      }
    }
    expect(angle(0.5)).toBe(90);
    expect(angle(-1)).toBe(angle(0));
  });

  it('with an amplifier in line: its output and the drive on one log scale, the gap its gain', () => {
    const amp = { w: 121, ratedW: 700, maxW: 800, est: false, model: 'ACOM 700S' };
    const t = twinPower(st({ fwdW: 2.1, maxPowerW: 5 }), true, amp);
    // (0.1 W to 1 kW: four decades)
    expect(logAt(0.1, 1000)).toBe(0);
    expect(logAt(10, 1000)).toBeCloseTo(0.5);
    expect(logAt(1000, 1000)).toBe(1);
    expect(t.frac).toBeCloseTo(logAt(121, 1000));
    expect(t.frac2).toBeCloseTo(logAt(2.1, 1000));
    expect(t.text).toBe('121 W');
    expect(t.sub).toBe('IN 2.10 W · +17.6 dB');
    expect(levelOf(t)).toBe('');
    expect(t.zones).toEqual([
      { from: logAt(700, 1000), to: logAt(800, 1000), level: 'warn' },
      { from: logAt(800, 1000), to: 1, level: 'alarm' },
    ]);
    expect(t.marks).toEqual([{ at: logAt(5, 1000), title: "The radio's limit, 5 W" }]);
    // labels where there's room, each tick at its place
    const labels = t.ticks.filter((x) => x.label).map((x) => x.label);
    expect(labels).toEqual(['.1', '.5', '1', '5', '10', '50', '100', '500', '1k']);
    expect(t.ticks.length).toBe(13);
    expect(levelOf(twinPower(st({ fwdW: 5 }), true, { ...amp, w: 750 }))).toBe('warn');
    expect(levelOf(twinPower(st({ fwdW: 5 }), true, { ...amp, w: 850 }))).toBe('alarm');
    // at rest unkeyed; through txScale; an estimate marked
    expect(twinPower(st({ fwdW: 2 }), false, amp)).toMatchObject({ frac: 0, frac2: 0 });
    expect(txScale('pwr', st({ fwdW: 2 }), true, amp).frac2).toBeDefined();
    expect(txScale('pwr', st({ fwdW: 2 }), true, null).frac2).toBeUndefined();
    const e = estimatedAmp(st({ fwdW: 2, maxPowerW: 5 }), 20);
    expect(e).toMatchObject({ w: 200, ratedW: 500, est: true });
    expect(twinPower(st({ fwdW: 2, maxPowerW: 5 }), true, e).text).toBe('≈200 W');
    expect(estimatedAmp(st({ fwdW: 2, maxPowerW: 5 }), 20, 400)).toMatchObject({ w: 200, ratedW: 400 });
    expect(estimatedAmp(st({ fwdW: 2, maxPowerW: 5 }), 20, 400).maxW).toBeCloseTo(460);
    expect(wattLabel(2000)).toBe('2k');
    expect(wattLabel(0.2)).toBe('.2');
  });
});

describe("the VFO's bar on transmit", () => {
  it('steps through the readings, round again', () => {
    expect(['pwr', 'swr', 'alc', 'comp', 'mic'].map((k) => nextTx(k as never))).toEqual(['swr', 'alc', 'comp', 'mic', 'pwr']);
  });
  it('colours the bar by its zones, only as far as the reading', () => {
    // SWR 2.5 with the back-off at 2 and the trip at 3: the bar's own colour to 2, amber after
    const t = txScale('swr', st({ fwdW: 4, swr: 2.5 }), true);
    const b = barOf(t);
    expect(b.pieces.map((p) => p.level)).toEqual(['', 'warn']);
    expect(b.pieces[0]!.to).toBeCloseTo(t.zones[0]!.from);
    expect(b.pieces.at(-1)!.to).toBeCloseTo(t.frac);
    expect(b.marks.length).toBe(2);
    // past the trip: red as well
    expect(barOf(txScale('swr', st({ fwdW: 4, swr: 5 }), true)).pieces.map((p) => p.level)).toEqual(['', 'warn', 'alarm']);
    // low: one piece, the bar's own
    expect(barOf(txScale('alc', st({ alcDb: -2 }), true)).pieces).toEqual([{ from: 0, to: 0.2, level: '' }]);
    // nothing: no pieces
    expect(barOf(txScale('pwr', st({}), false)).pieces).toEqual([]);
  });
  it('a zone that ends before the top gives the bar its own colour back', () => {
    const b = barOf({ show: 'alc', name: '', frac: 1, text: '', short: '', ticks: [], zones: [{ from: 0.5, to: 0.7, level: 'warn' }] });
    expect(b.pieces.map((p) => [p.from, p.to, p.level])).toEqual([[0, 0.5, ''], [0.5, 0.7, 'warn'], [0.7, 1, '']]);
  });
  it('shows beside it what the needle meter does', () => {
    const s = st({ fwdW: 4, swr: 1.4, alcDb: -3 });
    expect(txSecond('pwr', s, true)).toEqual({ label: 'SWR', value: '1.40' });
    expect(txSecond('alc', s, true)).toEqual({ label: 'PO', value: '4.00 W' });
    const amp = { w: 400, ratedW: 500, maxW: 600, est: false, model: 'X' };
    expect(txSecond('pwr', s, true, amp)).toEqual({ label: 'IN', value: '4.00 W' });
    expect(txSecond('swr', s, true, amp)).toEqual({ label: 'PO', value: '400 W' });
  });
});
