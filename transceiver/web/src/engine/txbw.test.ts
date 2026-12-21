import { describe, expect, it } from 'vitest';
import { TxModeKind } from '../wire/gen/control_pb';
import { current, presets } from './txbw';

describe('common TX bandwidths', () => {
  it('has each mode its own, and none for CW', () => {
    expect(presets(TxModeKind.TX_USB)).toBe(presets(TxModeKind.TX_LSB));
    expect(presets(TxModeKind.TX_DIGU).map((b) => b.label)).toEqual(['2.4k', '2.9k', '3.9k']);
    expect(presets(TxModeKind.TX_AM).map((b) => b.label)).toEqual(['5k', '6k', '8k', '10k']);
    expect(presets(TxModeKind.TX_FM).every((b) => b.dev !== undefined)).toBe(true);
    expect(presets(TxModeKind.TX_CW)).toEqual([]);
    expect(presets(null)).toEqual([]);
  });

  it('has SSB widths that are what they say, within the chain’s limits (30 Hz – 6 kHz)', () => {
    for (const b of presets(TxModeKind.TX_USB)) {
      expect(b.lo).toBeGreaterThanOrEqual(30);
      expect(b.hi).toBeLessThanOrEqual(6_000);
      expect(Math.abs((b.hi - b.lo) / 1000 - parseFloat(b.label))).toBeLessThanOrEqual(0.06);
    }
  });

  it('matches the profiles’ own passbands, so the button lights after a profile', () => {
    // Full 50–3050, ESSB 50–4000, rag-chew 100–2900, DX 300–2700, Contest 350–2500; Data 100–3000 (dsp/src/tx.rs).
    expect(current(TxModeKind.TX_USB, 50, 3_050, 0)?.label).toBe('3.0k');
    expect(current(TxModeKind.TX_USB, 50, 4_000, 0)?.label).toBe('4.0k');
    expect(current(TxModeKind.TX_LSB, 100, 2_900, 0)?.label).toBe('2.8k');
    expect(current(TxModeKind.TX_USB, 300, 2_700, 0)?.label).toBe('2.4k');
    expect(current(TxModeKind.TX_DIGU, 100, 3_000, 0)?.label).toBe('2.9k');
    expect(current(TxModeKind.TX_USB, 350, 2_500, 0)?.label).toBe('2.1k');
    expect(current(TxModeKind.TX_USB, 200, 2_500, 0)).toBeNull();
  });

  it('goes by the top alone in AM, and with the deviation in FM', () => {
    expect(current(TxModeKind.TX_AM, 50, 3_000, 0)?.label).toBe('6k');
    expect(current(TxModeKind.TX_FM, 50, 3_000, 5_000)?.label).toBe('FM 25');
    expect(current(TxModeKind.TX_FM, 50, 3_000, 3_000)).toBeNull();
  });
});
