import { describe, expect, it } from 'vitest';
import { clock, durationOf, withDuration } from './recorder';

/** A WebM as the browser's recorder writes it: EBML header, a Segment of unknown size, Info without a Duration
 * (TimecodeScale 1 ms, a MuxingApp), Tracks, a Cluster. */
function recorderWebm(): Uint8Array {
  const bytes = [
    ...[0x1a, 0x45, 0xdf, 0xa3, 0x84, 0x42, 0x86, 0x81, 0x01],
    ...[0x18, 0x53, 0x80, 0x67, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff],
    ...[0x15, 0x49, 0xa9, 0x66, 0x8b],
    ...[0x2a, 0xd7, 0xb1, 0x83, 0x0f, 0x42, 0x40],
    ...[0x4d, 0x80, 0x81, 0x43],
    ...[0x16, 0x54, 0xae, 0x6b, 0x83, 0xae, 0x81, 0x00],
    ...[0x1f, 0x43, 0xb6, 0x75, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xe7, 0x81, 0x00],
  ];
  return new Uint8Array(bytes);
}

describe('the recording player', () => {
  it('shows the time as m:ss, h:mm:ss from an hour, and an unknown one as 0:00', () => {
    expect(clock(0)).toBe('0:00');
    expect(clock(65.9)).toBe('1:05');
    expect(clock(3725)).toBe('1:02:05');
    expect(clock(Infinity)).toBe('0:00');
    expect(clock(-3)).toBe('0:00');
  });

  it('writes a WebM’s length in, keeping everything else, and leaves one that has it alone', () => {
    const w = recorderWebm();
    expect(durationOf(w)).toBeNull();
    const f = withDuration(w, 754_321);
    expect(durationOf(f)).toBe(754_321);
    // (the MuxingApp kept, the Tracks and Cluster after it unchanged)
    const tail = w.subarray(w.length - 23);
    expect(Array.from(f.subarray(f.length - 23))).toEqual(Array.from(tail));
    expect(f.length).toBe(w.length + 11 + 7);
    expect(withDuration(f, 1)).toBe(f);
    // (not a WebM: the same bytes)
    const ogg = new Uint8Array([0x4f, 0x67, 0x67, 0x53, 0, 2]);
    expect(withDuration(ogg, 1000)).toBe(ogg);
  });

  it('writes over Chrome’s 0 placeholder in place, the file’s size and offsets unchanged', () => {
    // (as Chrome writes it: a SeekHead, then Info with TimecodeScale and Duration 0.0)
    const w = new Uint8Array([
      ...[0x1a, 0x45, 0xdf, 0xa3, 0x84, 0x42, 0x86, 0x81, 0x01],
      ...[0x18, 0x53, 0x80, 0x67, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff],
      ...[0x11, 0x4d, 0x9b, 0x74, 0x82, 0xec, 0x80],
      ...[0x15, 0x49, 0xa9, 0x66, 0x92],
      ...[0x2a, 0xd7, 0xb1, 0x83, 0x0f, 0x42, 0x40],
      ...[0x44, 0x89, 0x88, 0, 0, 0, 0, 0, 0, 0, 0],
      ...[0x1f, 0x43, 0xb6, 0x75, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff],
    ]);
    expect(durationOf(w)).toBe(0);
    const f = withDuration(w, 6092);
    expect(f.length).toBe(w.length);
    expect(durationOf(f)).toBe(6092);
    expect(durationOf(w)).toBe(0); // (the original untouched)
  });
});
