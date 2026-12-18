import { describe, expect, it } from 'vitest';
import { fromHamlib, toHamlib } from './cat';
import { Mode } from '../wire/gen/control_pb';

describe('CAT modes', () => {
  it('maps every mode both ways', () => {
    for (const [m, d] of [
      [Mode.USB, false],
      [Mode.USB, true],
      [Mode.LSB, false],
      [Mode.LSB, true],
      [Mode.CWU, false],
      [Mode.CWL, false],
      [Mode.AM, false],
      [Mode.SAM, false],
      [Mode.FM, false],
    ] as [Mode, boolean][]) {
      expect(fromHamlib(toHamlib(m, d))).toEqual({ mode: m, data: d });
    }
    expect(toHamlib(Mode.USB, true)).toBe('PKTUSB');
    expect(toHamlib(Mode.CWL, false)).toBe('CWR');
    // (data only means something on SSB)
    expect(toHamlib(Mode.FM, true)).toBe('FM');
    // RADE: digital on USB, data or not (and it's PKTUSB that keeps it: catctl)
    expect(toHamlib(Mode.RADE, false)).toBe('PKTUSB');
    expect(toHamlib(Mode.RADE, true)).toBe('PKTUSB');
    expect(toHamlib(Mode.RADE, false, true)).toBe('PKTLSB');
    expect(fromHamlib('pktlsb')).toEqual({ mode: Mode.LSB, data: true });
    expect(fromHamlib('RTTY')).toBeNull();
  });
});
