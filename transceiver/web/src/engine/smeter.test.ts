import { describe, expect, it } from 'vitest';
import { angle, cleanOpts, levelOf, METER_DEFAULTS, MF, pivot, txScale } from './smeter';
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
});
