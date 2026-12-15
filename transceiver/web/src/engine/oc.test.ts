import { describe, expect, it } from 'vitest';
import { bandName, boardPins, cutBy, filtersIn, HPF_CORNER_HZ, pinsText, rxFilterText, txFilter, txLpf, withBand, workedOut } from './oc';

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
    expect(workedOut('n2adr', 'manual', '20m', 0x40)).toEqual({ rx: 0x40, tx: 0x08 });
  });
  it('names the transmit low-pass', () => {
    expect(txLpf('n2adr', 0x04)).toBe('60/40');
    expect(txLpf('n2adr', 0x01)).toBe('160');
    expect(txLpf('n2adr', 0x20)).toBe('12/10');
    expect(txLpf('n2adr', txFilter('n2adr', 14.074e6)!)).toBe('30/20');
    expect(txLpf('n2adr', 0)).toBe('');
    expect(txLpf('none', 0x04)).toBeNull();
    expect(txLpf('', 0)).toBeNull();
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
  it('names the receive filters and finds the receivers they cut', () => {
    expect(rxFilterText('n2adr', 0x48)).toBe('HPF + 30/20 m LPF');
    expect(rxFilterText('n2adr', 0x40)).toBe('HPF only');
    expect(rxFilterText('n2adr', 0x01)).toBe('160 m LPF only');
    expect(rxFilterText('n2adr', 0)).toBe('no filter (bypass)');
    expect(rxFilterText('none', 0)).toBe('no filter board');
    expect(filtersIn('n2adr', 0x44)).toEqual({ hpf: true, lpf: '60/40' });
    expect(filtersIn('n2adr', 0x01)).toEqual({ hpf: false, lpf: '160' });
    expect(filtersIn('n2adr', 0)).toEqual({ hpf: false, lpf: null });
    expect(filtersIn('none', 0x44)).toBeNull();
    expect(filtersIn('', 0)).toBeNull();
    expect(boardPins('n2adr')).toBe(0x7f);
    expect(boardPins('none')).toBe(0);
    const rx = [
      { id: 1, hz: 14.074e6 },
      { id: 2, hz: 1.84e6 },
      { id: 3, hz: 21.074e6 },
    ];
    expect(cutBy(rx, HPF_CORNER_HZ, 14.35e6)).toEqual([
      { id: 2, hz: 1.84e6, side: 'below' },
      { id: 3, hz: 21.074e6, side: 'above' },
    ]);
    expect(cutBy(rx, 0, 0)).toEqual([]);
  });
});
