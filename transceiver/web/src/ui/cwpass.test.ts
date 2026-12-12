import { describe, expect, it } from 'vitest';
import { Mode } from '../wire/gen/control_pb';
import { passband, passInView } from './cwpass';

describe('the CW window’s passband', () => {
  it('is the receiver’s filter in the audio: around the pitch in CW (mirrored in CWL), the edges otherwise', () => {
    expect(passband({ mode: Mode.CWU, lowHz: -250, highHz: 250 }, 600)).toEqual([350, 850]);
    expect(passband({ mode: Mode.CWL, lowHz: -100, highHz: 300 }, 700)).toEqual([400, 800]);
    expect(passband({ mode: Mode.USB, lowHz: 100, highHz: 2800 }, 600)).toEqual([100, 2800]);
    expect(passband({ mode: Mode.CWU }, 600)).toBeNull();
  });
  it('is drawn where the waterfall shows it (200–1400 Hz)', () => {
    expect(passInView([350, 850])).toEqual([350, 850]);
    expect(passInView([100, 2800])).toEqual([200, 1400]);
    expect(passInView([1500, 2000])).toBeNull();
    expect(passInView(null)).toBeNull();
  });
});
