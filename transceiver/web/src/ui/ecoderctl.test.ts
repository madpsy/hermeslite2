import { beforeEach, describe, expect, it, vi } from 'vitest';

// (Leaflet wants a browser to load in; the page's storage, window and document are stand-ins: the events the page
// would dispatch recorded, its listeners kept to call)
vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
const h = vi.hoisted(() => {
  const mem = new Map<string, string>();
  const keys: string[] = [];
  const docListeners = new Map<string, () => void>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.KeyboardEvent = class {
    constructor(
      public type: string,
      public init: { code: string },
    ) {}
  };
  g.window = Object.assign(globalThis, {
    innerWidth: 1200,
    innerHeight: 800,
    addEventListener: () => {},
    removeEventListener: () => {},
    dispatchEvent: (e: { type: string; init: { code: string } }) => void keys.push(`${e.type} ${e.init.code}`),
  });
  const doc = { visibilityState: 'visible', addEventListener: (t: string, f: () => void) => void docListeners.set(t, f), removeEventListener: () => {} };
  g.document = doc;
  return { keys, docListeners, doc };
});

import { useStore } from '../store';
import * as E from '../engine/ecoder';
import * as ctltargets from './ctltargets';
import * as ecoderctl from './ecoderctl';
import * as txctl from './txctl';

const rep = (o: { b1?: number; b2?: number; b3?: number; dial?: number; knobs?: number[] } = {}) => {
  const b = new Uint8Array(17);
  b[0] = 0xff;
  b[1] = o.b1 ?? 0;
  b[2] = o.b2 ?? 0;
  b[3] = o.b3 ?? 0;
  b[13] = (o.dial ?? 0) & 0xff;
  (o.knobs ?? [0, 0, 0]).forEach((k, i) => (b[14 + i] = k & 0xff));
  return b;
};

function fakeDevice() {
  const sent: number[] = [];
  const d: ecoderctl.HidDev & { sent: number[]; report: (b: Uint8Array) => void } = {
    opened: true,
    vendorId: E.VENDOR,
    productId: E.PRODUCT,
    productName: 'E-Coder panel',
    open: async () => {},
    close: async () => {},
    sendReport: async (_id, data) => void sent.push(data[0]!),
    oninputreport: null,
    sent,
    report: (b) => d.oninputreport?.({ data: new DataView(b.buffer) }),
  };
  return d;
}

const paddles: string[] = [];
let stops = 0;
txctl.register({
  paddle: (p: string, down: boolean, mode: string) => void paddles.push(`${p} ${down ? 'down' : 'up'} ${mode}`),
  paddleStop: () => void stops++,
  lights: () => ({ vox: false, cw: false, tuning: false, amp: false, fault: false }),
  cwOn: () => null,
  xitHz: () => 0,
  cwWpm: () => 20,
} as unknown as txctl.TxCtl);
const bands: number[] = [];
ctltargets.setContext({ band: (d) => void bands.push(d) });

beforeEach(() => {
  ecoderctl.reset();
  ctltargets.releaseAll();
  h.keys.length = 0;
  paddles.length = 0;
  bands.length = 0;
  stops = 0;
  useStore.setState({ ecoder: E.defaults(), ctlOpen: false, connected: false, bound: null, volume: 0.5, ctlServer: null });
});

describe('the E-Coder in the page', () => {
  it('reaches the drawing from this browser and from the server alike', async () => {
    const d = fakeDevice();
    await ecoderctl.attach(d);
    d.report(rep());
    d.report(rep({ b1: 0x02 }));
    expect(ecoderctl.live.s).toMatchObject({ word: 0x2, source: 'browser' });
    ecoderctl.detach(d);
    expect(ecoderctl.live.s.source).toBeNull();
    useStore.setState({ ctlServer: { devices: [{ id: 'ecoder:1', kind: 'ecoder', name: 'E-Coder panel', applying: true }] as never, available: true, error: '' } });
    ecoderctl.serverReport('ecoder:1', rep());
    ecoderctl.serverReport('ecoder:1', rep({ b1: 0x04, knobs: [0, 0, 1] }));
    expect(ecoderctl.live.s).toMatchObject({ word: 0x4, knobs: [0, 0, 1], source: 'server' });
    ecoderctl.serverReport('ecoder:1', rep());
    expect(ecoderctl.live.s.word).toBe(0);
  });

  it('keys PTT from the footswitch, and lets go when the panel goes', async () => {
    const d = fakeDevice();
    await ecoderctl.attach(d);
    d.report(rep());
    d.report(rep({ b3: 0x08 }));
    expect(h.keys).toEqual(['keydown Space']);
    expect(ctltargets.pttHeld()).toBe(true);
    ecoderctl.detach(d);
    expect(h.keys).toEqual(['keydown Space', 'keyup Space']);
    expect(ctltargets.pttHeld()).toBe(false);
    // (plugged back with the footswitch still down: nothing keys until it's pressed again)
    await ecoderctl.attach(d);
    d.report(rep({ b3: 0x08 }));
    expect(h.keys.length).toBe(2);
    d.report(rep());
    d.report(rep({ b3: 0x08 }));
    expect(h.keys).toEqual(['keydown Space', 'keyup Space', 'keydown Space']);
    ecoderctl.detach(d);
  });

  it('lets go when the page hides', async () => {
    const d = fakeDevice();
    await ecoderctl.attach(d);
    const stop = ecoderctl.start();
    d.report(rep());
    d.report(rep({ b3: 0x28 }));
    expect(h.keys).toEqual(['keydown Space']);
    expect(paddles).toEqual(['dit down iambicB']);
    h.doc.visibilityState = 'hidden';
    h.docListeners.get('visibilitychange')!();
    expect(h.keys).toEqual(['keydown Space', 'keyup Space']);
    expect(stops).toBe(1);
    h.doc.visibilityState = 'visible';
    stop();
    ecoderctl.detach(d);
  });

  it('keys the paddle through the transmitter, swapped or as a straight key as set', async () => {
    const d = fakeDevice();
    await ecoderctl.attach(d);
    d.report(rep());
    d.report(rep({ b3: 0x20 }));
    d.report(rep({ b3: 0x30 }));
    d.report(rep());
    expect(paddles).toEqual(['dit down iambicB', 'dah down iambicB', 'dit up iambicB', 'dah up iambicB']);
    paddles.length = 0;
    useStore.setState({ ecoder: { ...E.defaults(), paddle: { mode: 'straight', swap: true } } });
    d.report(rep({ b3: 0x10 }));
    d.report(rep({ b3: 0x30 }));
    d.report(rep());
    // (swapped: the dash contact is the dot, the key; the other contact does nothing)
    expect(paddles).toEqual(['dit down straight', 'dit up straight']);
    ecoderctl.detach(d);
    expect(stops).toBe(1);
  });

  it('gives each key its second action while Shift is held', async () => {
    const s = E.defaults();
    s.shift = 14;
    s.keys[0] = { a: { fn: 'band.up', map: { m: 'press' } }, b: { fn: 'tx.ptt', map: { m: 'hold' } }, label: '' };
    useStore.setState({ ecoder: s });
    const d = fakeDevice();
    await ecoderctl.attach(d);
    d.report(rep());
    d.report(rep({ b1: 0x02 }));
    d.report(rep());
    expect(bands).toEqual([1]);
    d.report(rep({ b2: 0x40 }));
    expect(ecoderctl.shiftOn()).toBe(true);
    d.report(rep({ b1: 0x02, b2: 0x40 }));
    expect(h.keys).toEqual(['keydown Space']);
    // Shift let go first: the key's release still goes to what its press did.
    d.report(rep({ b1: 0x02 }));
    d.report(rep());
    expect(h.keys).toEqual(['keydown Space', 'keyup Space']);
    ecoderctl.detach(d);
  });

  it('switches a knob to its second function with its push', async () => {
    const d = fakeDevice();
    await ecoderctl.attach(d);
    d.report(rep());
    d.report(rep({ knobs: [2, 0, 0] }));
    expect(useStore.getState().volume).toBeCloseTo(0.54);
    d.report(rep({ b3: 0x01 }));
    d.report(rep());
    expect(ecoderctl.secondOn(0)).toBe(true);
    // (the second function, squelch, needs a receiver: the volume stays)
    d.report(rep({ knobs: [2, 0, 0] }));
    expect(useStore.getState().volume).toBeCloseTo(0.54);
    d.report(rep({ b3: 0x01 }));
    expect(ecoderctl.secondOn(0)).toBe(false);
    ecoderctl.detach(d);
  });

  it('only picks parts while the Controllers window is open', async () => {
    const picked: E.Part[] = [];
    ecoderctl.picked.fn = (p) => void picked.push(p);
    useStore.setState({ ctlOpen: true });
    const d = fakeDevice();
    await ecoderctl.attach(d);
    d.report(rep());
    d.report(rep({ b1: 0x02 }));
    d.report(rep({ b3: 0x08 }));
    d.report(rep({ b3: 0x28 }));
    d.report(rep());
    expect(picked).toEqual([{ k: 'key', n: 1 }, { k: 'foot' }, { k: 'paddle' }]);
    expect([h.keys, bands, paddles.filter((p) => p.includes('down'))]).toEqual([[], [], []]);
    ecoderctl.picked.fn = null;
    ecoderctl.detach(d);
  });

  it('sets its lights at once, and again only when they change', async () => {
    const d = fakeDevice();
    await ecoderctl.attach(d);
    expect(d.sent).toEqual([0]);
    useStore.setState({ connected: true, bound: 1 });
    ecoderctl.refresh();
    await new Promise((r) => setTimeout(r, 150));
    expect(d.sent).toEqual([0, E.OUT.green | E.OUT.dial | E.OUT.backlight]);
    ecoderctl.refresh();
    expect(d.sent.length).toBe(2);
    expect(ecoderctl.live.s.out).toBe(E.OUT.green | E.OUT.dial | E.OUT.backlight);
    ecoderctl.detach(d);
  });

  it('sends a server device it applies its lights and how to key, and none to one it does not', () => {
    const sent: unknown[] = [];
    useStore.setState({ send: (m: unknown) => void sent.push(m), connected: true, bound: 1 } as never);
    const list = [
      { id: 'ecoder:a', kind: 'ecoder', name: 'E-Coder panel', applying: true },
      { id: 'ecoder:b', kind: 'ecoder', name: 'E-Coder panel', applying: false },
    ];
    useStore.setState({ ctlServer: { devices: list as never, available: true, error: '' } });
    ecoderctl.serverDevices(list);
    // (its lights as the page is: connected and on a radio here)
    expect(sent.some((m) => JSON.stringify(m).startsWith('{"case":"ctlLeds","value":{"device":"ecoder:a"'))).toBe(true);
    expect(sent.some((m) => JSON.stringify(m).includes('ecoder:b'))).toBe(false);
    expect(sent).toContainEqual({ case: 'ctlKeyer', value: { foot: 1, paddle: 'iambicB', swap: false, wpm: 20, weight: 50, ptt: [], jack: 'iambicB', jackSwap: false } });
  });

  it("sends how to key from the radio's key jack whenever it has a radio, as the keyer's mode and Reverse say", () => {
    const sent: { case: string; value: Record<string, unknown> }[] = [];
    useStore.setState({ send: (m: unknown) => void sent.push(m as never) } as never);
    ecoderctl.sendKeyer();
    expect(sent).toEqual([]);
    useStore.setState({ connected: true, bound: 1 });
    ecoderctl.sendKeyer();
    expect(sent.map((m) => [m.case, m.value.jack, m.value.jackSwap])).toEqual([['ctlKeyer', 'iambicB', false]]);
    localStorage.setItem('hl2trx.keyer', JSON.stringify({ mode: 'straight', reverse: true }));
    ecoderctl.sendKeyer();
    ecoderctl.sendKeyer();
    expect(sent.map((m) => [m.value.jack, m.value.jackSwap])).toEqual([
      ['iambicB', false],
      ['straight', true],
    ]);
    localStorage.removeItem('hl2trx.keyer');
  });
});
