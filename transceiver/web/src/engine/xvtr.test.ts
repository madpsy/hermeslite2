import { describe, expect, it } from 'vitest';
import { fresh, inUse, problem, shown, toIf, type Xvtr } from './xvtr';

const two: Xvtr = { name: '2m', rfHz: 144e6, ifHz: 28e6, widthHz: 2e6, rxOc: 0, txOc: 1, maxDrive: 4, pa: false };
const seventy: Xvtr = { name: '70cm', rfHz: 432e6, ifHz: 28e6, widthHz: 2e6, rxOc: 0, txOc: 2, maxDrive: 3, pa: false };

describe('transverters', () => {
  it('shows the RF while one is in use and the IF is in its window', () => {
    expect(shown([two], '2m', 28.174e6)).toBe(144.174e6);
    expect(shown([two], '', 28.174e6)).toBe(28.174e6);
    expect(shown([two], '2m', 14.074e6)).toBe(14.074e6);
    expect(inUse([two], '2m', 30.5e6)).toBeNull();
  });
  it('turns RF back into the IF', () => {
    expect(toIf([two, seventy], '', 144.3e6)).toEqual({ hz: 28.3e6, xvtr: '2m' });
    expect(toIf([two, seventy], '2m', 432.2e6)).toEqual({ hz: 28.2e6, xvtr: '70cm' });
    expect(toIf([two], '2m', 14.2e6)).toEqual({ hz: 14.2e6, xvtr: '' });
  });
  it('starts new ones sensibly and checks them', () => {
    expect(fresh([]).name).toBe('2m');
    expect(fresh([two]).name).toBe('XV2');
    expect(problem([two], 0)).toBe('');
    expect(problem([two, { ...two }], 1)).toMatch(/name/);
    expect(problem([{ ...two, ifHz: 37e6 }], 0)).toMatch(/IF/);
  });

  it('leaves the HL2 its own range unless a converter there is in use', () => {
    const lf: Xvtr = { name: 'LF', rfHz: 0.1e6, ifHz: 28.1e6, widthHz: 2e6, rxOc: 0, txOc: 0, maxDrive: 4, pa: false };
    expect(toIf([lf], '', 1.84e6)).toEqual({ hz: 1.84e6, xvtr: '' });
    expect(toIf([lf], 'LF', 1.84e6)).toEqual({ hz: 29.84e6, xvtr: 'LF' });
  });
});
