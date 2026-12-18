import { describe, expect, it } from 'vitest';
import * as H from './hostaudio';

describe('a receiver’s route to the server computer’s device', () => {
  it('sent when the device changes, or the gain or pan by a hundredth; not otherwise', () => {
    const r = (device: string, gain = 1, pan = 0) => ({ device, gain, pan });
    expect(H.routeChange(undefined, r(''))).toBeNull();
    expect(H.routeChange(undefined, r('alsa:x'))).toEqual(r('alsa:x'));
    expect(H.routeChange(r('alsa:x'), r('alsa:x', 1.002))).toBeNull();
    expect(H.routeChange(r('alsa:x'), r('alsa:x', 0.9))).toEqual(r('alsa:x', 0.9));
    expect(H.routeChange(r('alsa:x'), r('alsa:x', 1, -1))).toEqual(r('alsa:x', 1, -1));
    expect(H.routeChange(r('alsa:x'), r(''))).toEqual(r(''));
    expect(H.routeChange(r(''), r('', 0.3))).toBeNull();
    // the page's audio in place of the receiver's (RADE in sync), or not: always sent
    expect(H.routeChange(r('alsa:x'), { ...r('alsa:x'), pageAudio: true })).toEqual({ ...r('alsa:x'), pageAudio: true });
    expect(H.routeChange({ ...r('alsa:x'), pageAudio: true }, r('alsa:x'))).toEqual(r('alsa:x'));
    expect(H.routeChange({ ...r('alsa:x'), pageAudio: false }, r('alsa:x'))).toBeNull();
  });

  it('kept per connection and receiver: again after a new connection, forgotten with the receiver', () => {
    const out: unknown[] = [];
    const send = (m: unknown) => void out.push(m);
    H.route(1, { device: 'alsa:x', gain: 1, pan: 0 }, send);
    H.route(1, { device: 'alsa:x', gain: 1, pan: 0 }, send);
    expect(out).toHaveLength(1);
    H.resetRoutes();
    H.route(1, { device: 'alsa:x', gain: 1, pan: 0 }, send);
    expect(out).toHaveLength(2);
    H.prune([]);
    H.route(1, { device: 'alsa:x', gain: 1, pan: 0 }, send);
    expect(out).toHaveLength(3);
    expect(out[2]).toEqual({ case: 'hostAudioRoute', value: { receiverId: 1, device: 'alsa:x', gain: 1, pan: 0, pageAudio: false } });
    expect(H.pageAudio(1)).toBe(false);
    H.route(1, { device: 'alsa:x', gain: 1, pan: 0, pageAudio: true }, send);
    expect(H.pageAudio(1)).toBe(true);
    H.route(1, { device: '', gain: 1, pan: 0, pageAudio: true }, send);
    expect(H.pageAudio(1)).toBe(false);
  });

  it('chosen by receiver letter, kept', () => {
    H.setOut('B', 'coreaudio:spk');
    expect(H.outOf('B')).toBe('coreaudio:spk');
    expect(H.outOf('A')).toBe('');
    H.setOut('B', '');
    expect(H.useHost.getState().out).toEqual({});
  });
});
