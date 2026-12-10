import { describe, expect, it } from 'vitest';
import { bandName, pinsText, txFilter, withBand, workedOut } from './oc';

describe('OC pins', () => {
  it('names bands', () => {
    expect([bandName(14.074e6), bandName(27.185e6), bandName(9.5e6)]).toEqual(['20m', '11m', 'gen']);
  });
  it('works out what the server does', () => {
    expect(txFilter('n2adr', 14.2e6)).toBe(0x08);
    expect(txFilter('n2adr', 33e6)).toBeNull();
    expect(txFilter('none', 33e6)).toBe(0);
    expect(workedOut('n2adr', 'auto', '20m')).toEqual({ rx: 0x48, tx: 0x08 });
    expect(workedOut('n2adr', 'band', '160m')).toEqual({ rx: 0x01, tx: 0x01 });
    expect(workedOut('n2adr', 'off', '40m')).toEqual({ rx: 0, tx: 0x04 });
    expect(workedOut('none', 'auto', '40m')).toEqual({ rx: 0, tx: 0 });
    expect(workedOut('n2adr', 'auto', 'gen')).toEqual({ rx: 0, tx: null });
  });
  it('edits the band list', () => {
    let l = withBand([], '20m', { rx: 1 });
    expect(l).toEqual([{ band: '20m', rx: 1, tx: -1, antRx: 0, antTx: 0 }]);
    l = withBand(l, '40m', { tx: 0x24 });
    l = withBand(l, '20m', { antTx: 2 });
    expect(l.find((b) => b.band === '20m')).toEqual({ band: '20m', rx: 1, tx: -1, antRx: 0, antTx: 2 });
    l = withBand(l, '20m', { rx: -1, antTx: 0 });
    expect(l).toEqual([{ band: '40m', rx: -1, tx: 0x24, antRx: 0, antTx: 0 }]);
    expect([pinsText(0x49), pinsText(0)]).toEqual(['1 4 7', 'none']);
  });
});
