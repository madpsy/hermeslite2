import { describe, expect, it } from 'vitest';
import { modeItems, modePasses } from './modes';

describe("the RADE panel's Mode filter", () => {
  it('none chosen passes everything; chosen passes those modes only', () => {
    expect(modePasses([], 'RADEV1')).toBe(true);
    expect(modePasses([], '')).toBe(true);
    expect(modePasses(['RADEV2'], 'RADEV2')).toBe(true);
    expect(modePasses(['RADEV2'], 'RADEV1')).toBe(false);
    expect(modePasses(['RADEV1', 'RADEV2'], 'RADEV1')).toBe(true);
    expect(modePasses(['RADEV1'], 'radev1')).toBe(true);
    // (a station that hasn't transmitted has no mode: not one of those asked for)
    expect(modePasses(['RADEV1'], '')).toBe(false);
    expect(modePasses(['RADEV1'], '700D')).toBe(false);
  });

  it('offers RADEV1 and RADEV2 always, other RADE modes on the list, and what was chosen', () => {
    expect(modeItems([], []).map((i) => i.key)).toEqual(['RADEV1', 'RADEV2']);
    expect(modeItems(['RADEV1', '700D', '', 'RADEV3', 'radev3'], []).map((i) => i.key)).toEqual(['RADEV1', 'RADEV2', 'RADEV3']);
    expect(modeItems([], ['RADEV9']).map((i) => i.key)).toEqual(['RADEV1', 'RADEV2', 'RADEV9']);
    expect(modeItems([], [])[0]).toEqual({ key: 'RADEV1', label: 'RADEV1' });
  });
});
