import { describe, expect, it } from 'vitest';
import { started, stopped } from './decmute';
import { clean, specFor, type AnyMode, type DecoderSpec } from './decoders/spec';

const on = (m: AnyMode, muted = false): DecoderSpec => ({ ...specFor(m), ...(muted ? { muted: true as const } : {}) });

describe('a receiver muted while it decodes', () => {
  it('every digital mode mutes it and gives the sound back; CW is listened to', () => {
    for (const m of ['ft8', 'ft4', 'wspr', 'rtty', 'sstv', 'jtty', 'js8', 'packet'] as const) {
      expect(started(m, undefined, false), m).toEqual({ mute: true, muted: true });
      expect(stopped(on(m, true), true), m).toBe(false);
    }
    expect(started('cw', undefined, false)).toEqual({ mute: false, muted: false });
    expect(stopped(on('cw'), false)).toBe(false);
  });
  it('one muted before stays muted after', () => {
    const s = started('ft8', undefined, true);
    expect(s).toEqual({ mute: true, muted: false });
    expect(stopped(on('ft8', s.muted), true)).toBe(true);
    expect(started('cw', undefined, true)).toEqual({ mute: true, muted: false });
  });
  it('unmuted by hand while decoding: heard, through a change of mode and after', () => {
    expect(started('ft4', on('ft8', true), false)).toEqual({ mute: false, muted: true });
    expect(stopped(on('ft4', true), false)).toBe(false);
  });
  it('from one mode to another it still knows it was heard before', () => {
    expect(started('wspr', on('ft8', true), true)).toEqual({ mute: true, muted: true });
    expect(started('cw', on('ft8', true), true)).toEqual({ mute: false, muted: false });
    expect(started('cw', on('ft8'), true)).toEqual({ mute: true, muted: false });
    expect(started('rtty', on('cw'), false)).toEqual({ mute: true, muted: true });
  });
  it('is kept with the decoder, for after a reload', () => {
    expect(clean(JSON.parse(JSON.stringify(on('ft8', true))))?.muted).toBe(true);
    expect(clean(JSON.parse(JSON.stringify(on('ft8'))))).not.toHaveProperty('muted');
    expect(clean({ ...on('ft8'), muted: 'yes' })).not.toHaveProperty('muted');
  });
});
