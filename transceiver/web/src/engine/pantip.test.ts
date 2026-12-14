import { describe, expect, it } from 'vitest';
import { tipHz, tipLevel, tipPlace } from './pantip';

describe('the tooltip at the pointer', () => {
  it('gives the frequency to what a pixel tells apart', () => {
    expect(tipHz(7_153_512, 33)).toBe('7.15351 MHz');
    expect(tipHz(7_153_512, 3)).toBe('7.153512 MHz');
    expect(tipHz(7_153_512, 0.5)).toBe('7.153512 MHz');
    expect(tipHz(14_074_000, 24_000)).toBe('14.074 MHz');
    expect(tipHz(472_500, 200)).toBe('0.4725 MHz');
  });

  it('gives the level, or a dash before there is one', () => {
    expect(tipLevel(-101.26)).toBe('-101.3 dBm');
    expect(tipLevel(null)).toBe('\u2014 dBm');
    expect(tipLevel(-Infinity)).toBe('\u2014 dBm');
  });

  it('sits below and right of the pointer, and on the other side at the edges', () => {
    expect(tipPlace(100, 50, 90, 36, 800, 400)).toEqual([114, 64]);
    expect(tipPlace(790, 50, 90, 36, 800, 400)).toEqual([686, 64]);
    expect(tipPlace(100, 390, 90, 36, 800, 400)).toEqual([114, 340]);
    expect(tipPlace(790, 390, 90, 36, 800, 400)).toEqual([686, 340]);
  });

  it('is above a finger, unless there is no room', () => {
    expect(tipPlace(100, 200, 90, 36, 800, 400, true)).toEqual([114, 136]);
    expect(tipPlace(100, 20, 90, 36, 800, 400, true)).toEqual([114, 48]);
  });

  it('never leaves a pane smaller than it needs', () => {
    expect(tipPlace(50, 10, 90, 36, 100, 40)).toEqual([0, 0]);
  });
});
