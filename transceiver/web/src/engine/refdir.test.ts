import { describe, expect, it } from 'vitest';
import * as RD from './refdir';

describe('reference fields', () => {
  it("POTA's two-fers: the one typed is the last, a pick replaces it", () => {
    expect(RD.refsIn('pota', ' us-0001 , us-0002,')).toEqual(['US-0001', 'US-0002']);
    expect(RD.typing('pota', 'US-0001,us-00')).toBe('US-00');
    expect(RD.withPicked('pota', 'US-0001, us-00', 'US-0002')).toBe('US-0001,US-0002');
    expect(RD.refsIn('sota', 'g/ld-001')).toEqual(['G/LD-001']);
    expect(RD.typing('sota', 'G/LD-0')).toBe('G/LD-0');
    expect(RD.withPicked('sota', 'G/LD-0', 'G/LD-001')).toBe('G/LD-001');
  });
  it('a reference said', () => {
    expect(RD.said({ ref: 'US-0001', name: 'Acadia National Park', place: 'US-ME', grid: 'FN54vh', active: true })).toBe('Acadia National Park (US-ME)');
    expect(RD.said({ ref: 'G/LD-999', name: 'Old', place: '', grid: '', active: false })).toBe('Old, retired');
  });
});
