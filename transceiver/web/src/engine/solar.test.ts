import { describe, expect, it } from 'vitest';
import * as SW from './solar';

const solar: SW.Solar = {
  wwv: { k: 3.33, a: 8, sfi: 0 },
  forecast: null,
  flux: 152,
  sunspots: 103,
  bands: { day: ['Fair', 'Good', 'Good', 'Fair'], night: ['Good', 'Good', 'Fair', 'Poor'], geomagField: 'QUIET', signalNoise: 'S1-S2', solarWind: 412, xray: 'B6.2', vhfAurora: 'Band Closed', esNorthAmerica: 'Band Closed', esEurope: 'Band Open' },
  xray: 'C1.2',
  fetchedMs: 0,
  errors: [],
};

describe('space weather, as it reads', () => {
  it('grades each figure at the same thresholds', () => {
    expect([0, 2.99, 3, 4.99, 5, 9].map(SW.kLevel)).toEqual(['good', 'good', 'fair', 'fair', 'bad', 'bad']);
    expect([0, 14, 15, 29, 30].map(SW.aLevel)).toEqual(['good', 'good', 'fair', 'fair', 'bad']);
    expect([0, 1, 119, 120, 169, 170].map(SW.sfiLevel)).toEqual(['none', 'fair', 'fair', 'fine', 'fine', 'good']);
    expect([-1, 0, 74, 75, 149, 150].map(SW.sunspotLevel)).toEqual(['none', 'fair', 'fair', 'fine', 'fine', 'good']);
    expect(['', 'A3.0', 'B9.9', 'C1.0', 'M2.0', 'X1.1'].map(SW.xrayLevel)).toEqual(['none', 'good', 'good', 'fair', 'bad', 'bad']);
    expect(['Good', 'Fair', 'Poor', ''].map(SW.bandLevel)).toEqual(['good', 'fair', 'poor', 'none']);
    expect(['MAJOR STORM', 'ACTIVE', 'UNSETTLED', 'QUIET', ''].map(SW.geomagLevel)).toEqual(['bad', 'fair', 'fair', 'good', 'none']);
    expect(['S9+', 'S4-S5', 'S2-S3', 'S0-S1', ''].map(SW.noiseLevel)).toEqual(['poor', 'poor', 'fair', 'good', 'none']);
    expect([-1, 0, 499, 500, 649, 650].map(SW.windLevel)).toEqual(['none', 'none', 'good', 'fair', 'fair', 'poor']);
    expect([0, 9, 10, 29, 30].map(SW.chanceLevel)).toEqual(['good', 'good', 'fair', 'fair', 'bad']);
    expect(['Band Open', 'Band Closed', ''].map(SW.vhfLevel)).toEqual(['good', 'none', 'none']);
  });
  it('makes the cards: the solar flux the daily indices’ where WWV’s is missing, the GOES class before N0NBH’s', () => {
    const c = SW.cards(solar);
    expect(c.map((x) => x.title)).toEqual(['K index', 'A index', 'Solar flux', 'Sunspots', 'X-rays']);
    expect(c.map((x) => x.value)).toEqual(['3.33', '8', '152', '103', 'C1.2']);
    expect(c.map((x) => x.level)).toEqual(['fair', 'good', 'fine', 'fine', 'fair']);
    expect(SW.cards({ ...solar, wwv: { k: 1, a: 2, sfi: 180 }, xray: null })[2]!.value).toBe('180');
    expect(SW.cards({ ...solar, xray: null })[4]!.value).toBe('B6.2');
  });
  it('says nothing is known before anything is', () => {
    const c = SW.cards(null);
    expect(c.every((x) => x.value === '—' && x.level === 'none' && x.detail === 'Not known yet')).toBe(true);
  });
  it('joins the forecast’s reasons', () => {
    expect(SW.rationale(null)).toBe('');
    expect(SW.rationale({ geomagRationale: 'No G1.', blackoutRationale: 'There is a chance.' } as SW.Forecast)).toBe('No G1. There is a chance.');
  });
});
