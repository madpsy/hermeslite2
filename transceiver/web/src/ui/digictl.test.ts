import { afterEach, describe, expect, it, vi } from 'vitest';

const h = vi.hoisted(() => ({ popups: true, front: '', phone: '' }));
vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.mock('../engine/windows', () => ({ available: () => h.popups, inFront: (id: string) => id === h.front }));
vi.mock('./Dock', () => ({ setPhonePanel: (p: string) => void (h.phone = p), useDock: { getState: () => ({ phone: h.phone }) } }));

import { useStore } from '../store';
import { lookingAt, showDigital, useDigi } from './digictl';

describe('whether the operator is looking at a decoder', () => {
  afterEach(() => vi.unstubAllGlobals());

  it('in windows: the one he’s in', () => {
    h.front = 'd2';
    expect([lookingAt(2), lookingAt(1)]).toEqual([true, false]);
  });

  it('on a phone: the one the Digital view shows, with the page in use', () => {
    let focused = true;
    vi.stubGlobal('document', { hasFocus: () => focused });
    h.popups = false;
    useStore.setState({ decoders: { 1: {}, 2: {} } as never, selectedRx: 1 });
    expect(lookingAt(2)).toBe(false);
    showDigital(2);
    expect([lookingAt(2), lookingAt(1)]).toEqual([true, false]);
    useDigi.setState({ pick: true });
    expect(lookingAt(2)).toBe(false);
    useDigi.setState({ pick: false });
    focused = false;
    expect(lookingAt(2)).toBe(false);
  });
});
