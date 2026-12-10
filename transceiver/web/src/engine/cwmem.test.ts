import { describe, expect, it } from 'vitest';
import { clamp, cleanRst, empty, expand, slotForKey, SLOTS } from './cwmem';
import { cleanCall, cleanLocator } from './station';

const ctx = { myCall: 'M9PSY', call: 'G4ABC', rst: '599', nr: 7, cut: false };

describe('CW memories', () => {
  it('expands the macros', () => {
    expect(expand('CQ DE {MYCALL} {mycall} K', ctx)).toEqual({ text: 'CQ DE M9PSY M9PSY K', inc: false, missing: [] });
    expect(expand('{CALL} {RST} {NR} {INC}', ctx)).toEqual({ text: 'G4ABC 599 007', inc: true, missing: [] });
    expect(expand('{NR}', { ...ctx, nr: 1234 }).text).toBe('1234');
  });

  it('cut numbers: 0 as T and 9 as N in the report and serial only', () => {
    expect(expand('{CALL} {RST} {NR}', { ...ctx, cut: true, call: 'W9XYZ', nr: 90 }).text).toBe('W9XYZ 5NN TNT');
  });

  it('reports what it could not fill in', () => {
    const e = expand('{CALL} DE {MYCALL} {QTH}', { ...ctx, call: '', myCall: '' });
    expect(e.missing).toEqual(['CALL', 'MYCALL', 'QTH']);
    expect(e.text).toBe('DE');
  });

  it('keys: F1–F8 and Alt+1–8', () => {
    const k = (key: string, code: string, altKey = false) => slotForKey({ key, code, altKey, ctrlKey: false, metaKey: false });
    expect(k('F1', 'F1')).toBe(0);
    expect(k('F8', 'F8')).toBe(7);
    expect(k('F9', 'F9')).toBe(-1);
    expect(k('1', 'Digit1', true)).toBe(0);
    expect(k('1', 'Digit1')).toBe(-1);
    expect(slotForKey({ key: 'F5', code: 'F5', altKey: false, ctrlKey: true, metaKey: false })).toBe(-1);
  });

  it('stored settings are limited, missing ones filled', () => {
    const m = clamp({ list: [{ label: 'A very long label here', text: 'X' }, null], nr: -4, rst: '5nn!', cut: 'y' });
    expect(m.list.length).toBe(SLOTS);
    expect(m.list[0]).toEqual({ label: 'A very long ', text: 'X' });
    expect(m.list[1]).toEqual(empty().list[1]);
    expect([m.nr, m.rst, m.cut]).toEqual([1, '5NN', false]);
    expect(cleanRst('59+')).toBe('59');
  });

  it('station call and locator are cleaned', () => {
    expect(cleanCall(' m9psy/p ')).toBe('M9PSY/P');
    expect(cleanLocator('io75tv')).toBe('IO75tv');
    expect(cleanLocator('IO75')).toBe('IO75');
    expect(cleanLocator('ZZ99')).toBe('');
  });
});
