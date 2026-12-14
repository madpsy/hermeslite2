import { describe, expect, it } from 'vitest';
import { duration, extension, fileName, pickMime, size } from './recorder';

describe('recorder', () => {
  it('records in what the browser can', () => {
    expect(pickMime((m) => m === 'audio/webm;codecs=opus')).toBe('audio/webm;codecs=opus');
    expect(pickMime((m) => m.startsWith('audio/mp4'))).toBe('audio/mp4;codecs=mp4a.40.2');
    expect(pickMime(() => false)).toBeNull();
    expect([extension('audio/webm;codecs=opus'), extension('audio/ogg;codecs=opus'), extension('audio/mp4')]).toEqual(['webm', 'ogg', 'm4a']);
  });
  it('names files by when and where', () => {
    expect(fileName({ startedMs: Date.UTC(2026, 11, 10, 2, 15), label: '14.074 MHz USB', mime: 'audio/webm;codecs=opus' })).toBe('hl2trx-20261210-0215Z-14.074MHz-USB.webm');
    expect(fileName({ startedMs: Date.UTC(2026, 0, 2, 3, 4), label: '', mime: 'audio/mp4' })).toBe('hl2trx-20260102-0304Z.m4a');
  });
  it('says how long and how big', () => {
    expect([duration(42_000), duration(723_000), duration(3_723_000)]).toEqual(['0:42', '12:03', '1:02:03']);
    expect([size(500), size(48_000), size(12_345_678)]).toEqual(['1 kB', '48 kB', '12.3 MB']);
  });
});
