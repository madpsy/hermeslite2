import { describe, expect, it } from 'vitest';
import * as DB from './driveband';

class Mem {
  m = new Map<string, string>();
  getItem(k: string) {
    return this.m.get(k) ?? null;
  }
  setItem(k: string, v: string) {
    this.m.set(k, v);
  }
}

describe('drive per band', () => {
  const now = { drive4: 15, driveDb: -6 };
  it('starts for all bands: nothing recalled, nothing remembered', () => {
    const d = DB.load(new Mem(), 'r');
    expect(d.perBand).toBe(false);
    expect(DB.recall(DB.remember(d, '20m', now), '20m')).toBeUndefined();
  });
  it('per band: the band in use starts at the drive now; each band keeps its own', () => {
    let d = DB.setPerBand(DB.DEFAULT, true, '20m', now);
    expect(DB.recall(d, '20m')).toEqual(now);
    expect(DB.recall(d, '40m')).toBeUndefined();
    d = DB.remember(d, '40m', { drive4: 12, driveDb: -10.5 });
    expect(DB.recall(d, '40m')).toEqual({ drive4: 12, driveDb: -10.5 });
    expect(DB.recall(d, '20m')).toEqual(now);
    // (off: all bands at the drive in use; the bands' kept for when it is on again)
    const off = DB.setPerBand(d, false, '40m', now);
    expect(DB.recall(off, '40m')).toBeUndefined();
    expect(DB.recall({ ...off, perBand: true }, '40m')).toEqual({ drive4: 12, driveDb: -10.5 });
  });
  it('keeps them for each radio, and cleans what it reads', () => {
    const st = new Mem();
    DB.save(st, 'a', DB.remember(DB.setPerBand(DB.DEFAULT, true, '20m', now), '15m', { drive4: 99, driveDb: -100.3 }));
    expect(DB.load(st, 'a')).toEqual({ perBand: true, bands: { '20m': now, '15m': { drive4: 15, driveDb: -40 } } });
    expect(DB.load(st, 'b')).toEqual(DB.DEFAULT);
    st.setItem('hl2trx.driveband.c', '{bad');
    expect(DB.load(st, 'c')).toEqual(DB.DEFAULT);
  });
  it('the band: the HL2 band, or the transverter in use', () => {
    expect(DB.bandKey(14.2e6, '')).toBe('20m');
    expect(DB.bandKey(28.2e6, '2m')).toBe('xvtr:2m');
    expect(DB.bandKey(28.2e6, '')).toBe('10m');
  });
});
