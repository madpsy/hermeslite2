import { describe, expect, it } from 'vitest';
import { antenna, limits, rated } from './acom';
import type { TxStatus } from '../wire/gen/control_pb';

describe('ACOM', () => {
  it("knows each model's meter limits by its name", () => {
    expect(limits('ACOM 700S')).toEqual({ fwd: 700, fwdMax: 800, rev: 129, revMax: 170, hotC: 65 });
    expect(limits('ACOM 1200S')?.fwdMax).toBe(1400);
    expect(limits('ACOM 600S')?.rev).toBe(114);
    expect(limits('ACOM (model 9)')).toBeNull();
    expect(rated('ACOM 700S')).toBe(700);
  });

  it("takes the antenna's readings from the amplifier only while it transmits", () => {
    const st = (mode: number) =>
      ({ fwdW: 4.8, revW: 0.1, swr: 1.1, acom: { link: 'up', mode, model: 'ACOM 700S', fwdW: 650, revW: 12, swr: 1.3 } }) as unknown as TxStatus;
    expect(antenna(st(7))).toEqual({ fwd: 650, rev: 12, swr: 1.3, amp: 'ACOM 700S' });
    expect(antenna(st(6))).toEqual({ fwd: 4.8, rev: 0.1, swr: 1.1, amp: '' });
  });
});
