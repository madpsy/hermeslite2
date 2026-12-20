import { beforeEach, describe, expect, it } from 'vitest';
import * as panes from './panes';

const store = new Map<string, string>();
beforeEach(() => {
  store.clear();
  (globalThis as { localStorage?: unknown }).localStorage = {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => void store.set(k, v),
    removeItem: (k: string) => void store.delete(k),
  };
});

describe('panes', () => {
  it('adds panes up to the limit, focusing the new one, and keeps the last', () => {
    let l = panes.defaultLayout();
    for (let i = 0; i < panes.MAX_PANES - 1; i++) l = panes.addPane(l, { center: 7.1e6, span: 220e3 }, '40')!;
    expect(l.panes.length).toBe(panes.MAX_PANES);
    expect(l.focus).toBe(l.panes.at(-1)!.key);
    expect(new Set(l.panes.map((p) => p.key)).size).toBe(panes.MAX_PANES);
    expect(panes.addPane(l, { center: 1, span: 1 })).toBeNull();
    for (const p of l.panes.slice(1)) l = panes.removePane(l, p.key);
    expect(l.panes.length).toBe(1);
    expect(panes.removePane(l, l.panes[0]!.key)).toBe(l);
    expect(l.focus).toBe(l.panes[0]!.key);
  });
  it('keeps the layout, and falls back to the default on anything broken', () => {
    const l = panes.addPane(panes.defaultLayout(), { center: 14.175e6, span: 385e3 }, '20')!;
    panes.saveLayout(panes.setPaneGeometry(l, 2, { center: 14.2e6, span: 100e3 }));
    const back = panes.loadLayout();
    expect(back.panes[1]).toEqual({ key: 2, band: '20', center: 14.2e6, span: 100e3 });
    expect(back.focus).toBe(2);
    store.set('hl2trx.layout', '{"panes":[]}');
    expect(panes.loadLayout()).toEqual(panes.defaultLayout());
    store.set('hl2trx.layout', 'nope');
    expect(panes.loadLayout()).toEqual(panes.defaultLayout());
  });
  it('tunes a receiver in the pane clicked, never one from another band', () => {
    const rxs = [
      { id: 1, freq: 7.074e6 },
      { id: 2, freq: 14.074e6 },
      { id: 3, freq: 14.25e6 },
    ];
    const twenty = { center: 14.175e6, span: 400e3 };
    expect(panes.receiverForClick(rxs, 3, twenty, 14.1e6)).toBe(3); // the selected one is here
    expect(panes.receiverForClick(rxs, 1, twenty, 14.1e6)).toBe(2); // the nearest here, not 40 m's
    expect(panes.receiverForClick(rxs, 1, { center: 21.2e6, span: 450e3 }, 21.1e6)).toBeNull(); // none: a new one
    expect(panes.receiverForClick([], null, twenty, 14.1e6)).toBeNull();
  });

  it('keeps each pane display, cleaning what was saved', () => {
    let l = panes.addPane(panes.defaultLayout(), { center: 7.1e6, span: 220e3 }, '40')!;
    l = panes.setPaneDisplay(l, 2, { show: 'waterfall', split: 2, spec: { auto: false, lo: -150, hi: -50 }, wf: { auto: false, lo: -120, hi: -118 }, peak: 'decay', times: false, smooth: false, wfView: '3d', wfDepth: 99, wfHeight: 150 });
    const d = l.panes[1]!.display!;
    expect(d.show).toBe('waterfall');
    expect(d.split).toBe(0.85);
    expect(d.spec).toEqual({ auto: false, lo: -150, hi: -50 });
    expect(d.wf).toEqual(panes.DEFAULT_DISPLAY.wf); // a 2 dB range: refused
    panes.saveLayout(l);
    expect(panes.loadLayout().panes[1]!.display).toEqual(d);
    expect(panes.cleanDisplay({ show: 'nonsense' }).show).toBe('both');
    expect(d.peak).toBe('decay');
    expect(d.times).toBe(false);
    expect(d.smooth).toBe(false);
    // Saved before peak hold and time marks: off and on.
    const old = panes.cleanDisplay({ show: 'spectrum' });
    expect([old.peak, old.times]).toEqual(['off', true]);
    expect(panes.cleanDisplay({ peak: 'sometimes' }).peak).toBe('off');
    // The 3D view: kept, its depth held to 30 s; saved before it, 2D with the defaults; anything odd, the default.
    expect([d.wfView, d.wfDepth, d.wfHeight]).toEqual(['3d', 30, 150]);
    expect([old.wfView, old.wfDepth, old.wfHeight]).toEqual(['2d', 10, 100]);
    expect(panes.cleanDisplay({ wfView: 'both' }).wfView).toBe('both');
    expect(panes.cleanDisplay({ wfView: '4d', wfDepth: Number.NaN, wfHeight: '120' }).wfView).toBe('2d');
    expect(panes.cleanDisplay({ wfDepth: Number.NaN }).wfDepth).toBe(10);
    expect(panes.cleanDisplay({ wfHeight: '120' }).wfHeight).toBe(100);
    expect([panes.cleanDisplay({ wfDepth: 0.2 }).wfDepth, panes.cleanDisplay({ wfDepth: 7.4 }).wfDepth]).toEqual([1, 7]);
    expect([panes.cleanDisplay({ wfHeight: 1 }).wfHeight, panes.cleanDisplay({ wfHeight: 900 }).wfHeight]).toEqual([25, 200]);
    // (a pane saved with no display at all: the default, 2D)
    expect(panes.cleanLayout({ panes: [{ key: 1, center: 7e6, span: 2e5 }], focus: 1 })!.panes[0]!.display).toBeUndefined();
    expect(panes.DEFAULT_DISPLAY.wfView).toBe('2d');
  });
});

describe('panes in windows of their own', () => {
  it('keeps out and where the window was; cleans what was saved', () => {
    let l = panes.defaultLayout();
    const k = l.panes[0]!.key;
    l = panes.setOut(l, k, true, { x: 100, y: 50, w: 640, h: 360 });
    const back = panes.cleanLayout(JSON.parse(JSON.stringify(l)))!;
    expect(back.panes[0]!.out).toBe(true);
    expect(back.panes[0]!.win).toEqual({ x: 100, y: 50, w: 640, h: 360 });
    // docked again: the window's place kept for next time
    const docked = panes.setOut(back, k, false);
    expect(docked.panes[0]!.out).toBeUndefined();
    expect(docked.panes[0]!.win).toEqual({ x: 100, y: 50, w: 640, h: 360 });
    // nonsense dropped
    const bad = panes.cleanLayout({ panes: [{ key: 1, center: 14.2e6, span: 200e3, out: 'yes', win: { x: 'a', y: 0, w: 5, h: 5 } }], focus: 1 })!;
    expect(bad.panes[0]!.out).toBeUndefined();
    expect(bad.panes[0]!.win).toBeUndefined();
  });
  it('pops out with the selected receiver if it shows, else the one nearest the middle', () => {
    const view = { center: 14.2e6, span: 200e3 };
    const rxs = [
      { id: 1, freq: 7.1e6 },
      { id: 2, freq: 14.15e6 },
      { id: 3, freq: 14.21e6 },
    ];
    expect(panes.paneReceiver(rxs, 2, view)).toBe(2);
    expect(panes.paneReceiver(rxs, 1, view)).toBe(3);
    expect(panes.paneReceiver(rxs, null, { center: 3.6e6, span: 200e3 })).toBeNull();
  });
});

describe('followTune', () => {
  const view = { center: 14.2e6, span: 100e3 }; // 14.150 .. 14.250
  it('stays while the receiver is well inside', () => {
    expect(panes.followTune(view, 14.2e6, 14.24e6)).toBeNull();
  });
  it('scrolls along as a step takes it past the edge', () => {
    // (5 % of the span, 5 kHz, kept inside)
    expect(panes.followTune(view, 14.244e6, 14.247e6)).toEqual({ center: 14.202e6, span: 100e3 });
    expect(panes.followTune(view, 14.156e6, 14.151e6)).toEqual({ center: 14.196e6, span: 100e3 });
  });
  it('centres the receiver after a jump', () => {
    expect(panes.followTune(view, 14.2e6, 14.3e6)).toEqual({ center: 14.3e6, span: 100e3 });
    expect(panes.followTune(view, 14.2e6, 7.1e6)).toEqual({ center: 7.1e6, span: 100e3 });
  });
  it("leaves a pane that wasn't showing the receiver", () => {
    expect(panes.followTune(view, 7.1e6, 14.26e6)).toBeNull();
  });
});

describe('the panes that go along with a receiver', () => {
  const pane = { focused: false, own: false, others: false };
  it('by a band button: the focused pane and its own window, no other', () => {
    expect(panes.goesAlong({ ...pane, focused: true }, true, true)).toBe(true);
    expect(panes.goesAlong({ ...pane, own: true }, true, true)).toBe(true);
    expect(panes.goesAlong(pane, true, true)).toBe(false);
    expect(panes.goesAlong(pane, true, false)).toBe(false);
  });
  it('by the dial: every pane showing it, but one with another receiver when the focused pane has it', () => {
    expect(panes.goesAlong(pane, false, true)).toBe(true);
    expect(panes.goesAlong({ ...pane, others: true }, false, true)).toBe(false);
    expect(panes.goesAlong({ ...pane, others: true }, false, false)).toBe(true);
    expect(panes.goesAlong({ ...pane, focused: true, others: true }, false, true)).toBe(true);
    expect(panes.goesAlong({ ...pane, own: true, others: true }, false, true)).toBe(true);
  });
});

describe('the selected receiver in a pane', () => {
  const a = { center: 14.1e6, span: 200e3 };
  const b = { center: 7.05e6, span: 100e3 };
  it('knows which receivers no pane shows', () => {
    const rxs = [
      { id: 1, freq: 14.074e6 },
      { id: 2, freq: 3.573e6 },
      { id: 3, freq: 7.074e6 },
      { id: 4, freq: 0 },
    ];
    expect(panes.unshown(rxs, [a, b])).toEqual([2]);
    expect(panes.unshown(rxs, [])).toEqual([1, 2, 3]);
    // (a full-band pane shows them all)
    expect(panes.unshown(rxs, [{ center: 19.2e6, span: 38.4e6 }])).toEqual([]);
  });
  it('moves the focused pane to a receiver none shows, its span kept', () => {
    expect(panes.bringIntoView([[1, a], [2, b]], 2, 3.573e6)).toEqual({ key: 2, g: { center: 3.573e6, span: 100e3 } });
    // (the focus gone: the first pane)
    expect(panes.bringIntoView([[1, a], [2, b]], 9, 3.573e6)).toEqual({ key: 1, g: { center: 3.573e6, span: 200e3 } });
  });
  it('leaves the panes alone when one shows it (not only the focused one)', () => {
    expect(panes.bringIntoView([[1, a], [2, b]], 2, 14.074e6)).toBeNull();
    expect(panes.bringIntoView([[1, a]], 1, 14.2e6)).toBeNull();
    expect(panes.bringIntoView([], 1, 3.573e6)).toBeNull();
    expect(panes.bringIntoView([[1, a]], 1, 0)).toBeNull();
  });
});

describe('pane sources', () => {
  it('a pane’s source kept in the layout, cleaned on load', () => {
    const l = panes.setPaneSource(panes.defaultLayout(), panes.defaultLayout().panes[0]!.key, 12);
    expect(panes.cleanLayout(JSON.parse(JSON.stringify(l)))!.panes[0]!.src).toBe(12);
    expect('src' in panes.setPaneSource(l, l.panes[0]!.key, 0).panes[0]!).toBe(false);
    expect('src' in panes.cleanLayout({ ...l, panes: [{ ...l.panes[0]!, src: -3 }] })!.panes[0]!).toBe(false);
  });
  it('a receiver on an UberSDR instance is its own source, the radio’s all 0', () => {
    expect(panes.rxSource(7, true)).toBe(7);
    expect(panes.rxSource(7, false)).toBe(0);
  });
  it('receivers on one KiwiSDR (Offload) box are one source (the first of them), each box its own', () => {
    const shack = { boxId: 3, label: 'Shack' };
    const rxs = {
      1: {},
      4: { kiwi: shack },
      6: { kiwi: { ...shack } },
      7: { kiwi: { boxId: 0, label: '192.168.9.41:9073' } },
      8: { kiwi: { boxId: 0, label: '192.168.9.41:9073' } },
      9: { kiwi: { boxId: 5, label: 'Shack' } },
      10: { ubersdr: {} },
    };
    expect([1, 4, 6, 7, 8, 9, 10, 99].map((id) => panes.sourceOf(id, rxs))).toEqual([0, 4, 4, 7, 7, 9, 10, 0]);
    // (an unsaved box by the address it's connected at, whatever its label)
    expect(panes.sourceOf(12, { 11: { kiwi: { boxId: 0, label: 'garden', address: '192.168.9.41:9073' } }, 12: { kiwi: { boxId: 0, label: 'other name', address: '192.168.9.41:9073' } } })).toBe(11);
    // (the box's first gone: its next is the source)
    const { 4: _, ...rest } = rxs;
    expect(panes.sourceOf(6, rest)).toBe(6);
  });
  it('where a receiver listens: kind, and whether it needs the radio', () => {
    expect([undefined, {}, { ubersdr: {} }, { kiwi: { boxId: 1, label: 'x' } }].map((r) => [panes.kindOf(r), panes.offRadio(r)])).toEqual([
      ['radio', false],
      ['radio', false],
      ['ubersdr', true],
      ['kiwi', true],
    ]);
  });
  it('receivers on one other HL2 are one source (the first of them), each radio its own, apart from boxes', () => {
    const rxs = {
      1: {},
      3: { radioRx: { radioId: 2, name: 'Garden' } },
      5: { radioRx: { radioId: 2, name: 'Garden' } },
      6: { radioRx: { radioId: 4, name: 'Loft' } },
      7: { kiwi: { boxId: 2, label: 'Shack' } },
      8: { ubersdr: {} },
    };
    expect([1, 3, 5, 6, 7, 8].map((id) => panes.sourceOf(id, rxs))).toEqual([0, 3, 3, 6, 7, 8]);
    expect([panes.groupOf(rxs[3]), panes.groupOf(rxs[7]), panes.groupOf(rxs[1]), panes.groupOf(rxs[8])]).toEqual(['r2', '#2', null, null]);
    // (the first gone: the next on that radio)
    expect(panes.firstOf('r2', { 1: {}, 5: rxs[5], 6: rxs[6] })).toBe(5);
    expect(panes.firstOf('r9', rxs)).toBe(0);
  });
  it('one on another HL2: its own kind and spectrum, but it needs the radio, and every control works', () => {
    const r = { radioRx: { radioId: 2, name: 'Garden' } };
    expect([panes.kindOf(r), panes.offRadio(r), panes.ownSource(r), panes.demodulatedElsewhere(r)]).toEqual(['hl2', false, true, false]);
    expect([undefined, {}, { ubersdr: {} }, { kiwi: { boxId: 1, label: 'x' } }].map((x) => panes.ownSource(x))).toEqual([false, false, true, true]);
  });
  it('a view’s source: radioReceiverId exactly when its receiver is on another HL2, usbReceiverId on a USB SDR, the others 0', () => {
    const rxs = { 1: {}, 3: { radioRx: { radioId: 2, name: 'Garden' } }, 7: { kiwi: { boxId: 2, label: 'Shack' } }, 8: { ubersdr: {} }, 10: { usbRx: { key: 'airspyhf:3b52', label: 'HF+' } } };
    const none = { ubersdrReceiverId: 0, kiwiReceiverId: 0, radioReceiverId: 0, usbReceiverId: 0 };
    expect(panes.viewSource(0, rxs)).toEqual(none);
    expect(panes.viewSource(3, rxs)).toEqual({ ...none, radioReceiverId: 3 });
    expect(panes.viewSource(7, rxs)).toEqual({ ...none, kiwiReceiverId: 7 });
    expect(panes.viewSource(8, rxs)).toEqual({ ...none, ubersdrReceiverId: 8 });
    expect(panes.viewSource(10, rxs)).toEqual({ ...none, usbReceiverId: 10 });
    // (gone: the radio's)
    expect(panes.viewSource(9, rxs)).toEqual(none);
  });
  it('receivers on one USB SDR are one source (the first of them), each device its own; it needs no radio, every control works', () => {
    const duo1 = { key: 'sdrplay:223408D934:1', label: 'Duo 1' };
    const rxs = { 1: {}, 4: { usbRx: duo1 }, 6: { usbRx: { ...duo1, label: 'renamed' } }, 7: { usbRx: { key: 'sdrplay:223408D934:2', label: 'Duo 2' } }, 9: { usbRx: { key: 'airspyhf:3b52', label: 'HF+' } } };
    expect([1, 4, 6, 7, 9].map((id) => panes.sourceOf(id, rxs))).toEqual([0, 4, 4, 7, 9]);
    expect(panes.groupOf(rxs[4])).toBe('usdrplay:223408D934:1');
    // (the first gone: the next on that device)
    expect(panes.sourceOf(6, { 6: rxs[6], 7: rxs[7] })).toBe(6);
    const r = rxs[9];
    expect([panes.kindOf(r), panes.offRadio(r), panes.ownSource(r), panes.demodulatedElsewhere(r)]).toEqual(['usb', true, true, false]);
  });
  it('an UberSDR receiver comes demodulated, and a box’s demodulating it itself: one sending raw I/Q has every control', () => {
    expect(panes.demodulatedElsewhere({ ubersdr: {} })).toBe(true);
    expect(panes.demodulatedElsewhere({ kiwi: { boxId: 1, label: 'x' } })).toBe(false);
    expect(panes.demodulatedElsewhere({ kiwi: { boxId: 1, label: 'x', demod: 0 } })).toBe(false);
    expect(panes.demodulatedElsewhere({ kiwi: { boxId: 1, label: 'x', demod: 1 } })).toBe(true);
    expect([panes.boxDemod({ kiwi: { boxId: 1, label: 'x', demod: 1 } }), panes.boxDemod({ ubersdr: {} })]).toEqual([true, false]);
    expect(panes.demodulatedElsewhere({})).toBe(false);
    expect(panes.demodulatedElsewhere(undefined)).toBe(false);
  });
  it('a selection stays in the focused pane when it draws that source', () => {
    expect(panes.placeSelection([[1, 0, true], [2, 9, true]], 1, 0)).toEqual({ focus: 1, take: false });
    expect(panes.placeSelection([[1, 0, true], [2, 9, true]], 2, 9)).toEqual({ focus: 2, take: false });
  });
  it('moves the focus to a pane drawing the source with the receiver in view', () => {
    // (the UberSDR receiver selected from the strip while the radio's pane has the focus)
    expect(panes.placeSelection([[1, 0, true], [2, 9, true]], 1, 9)).toEqual({ focus: 2, take: false });
    // (and back to the radio's receiver)
    expect(panes.placeSelection([[1, 0, true], [2, 9, true]], 2, 0)).toEqual({ focus: 1, take: false });
  });
  it('else to a pane drawing the source with the receiver off its view (brought to it after)', () => {
    // (the UberSDR receiver's pane on 20 m, the receiver copied to 40 m: that pane, not the 40 m pane's B)
    expect(panes.placeSelection([[1, 9, true], [2, 7, false]], 1, 7)).toEqual({ focus: 2, take: false });
    // (one showing it first)
    expect(panes.placeSelection([[1, 9, true], [2, 0, false], [3, 0, true]], 1, 0)).toEqual({ focus: 3, take: false });
  });
  it('else the focused pane takes the source', () => {
    // (a new UberSDR receiver: no pane draws it yet)
    expect(panes.placeSelection([[1, 0, true]], 1, 12)).toEqual({ focus: 1, take: true });
  });
});

describe('view request tags', () => {
  it('carry the pane and which request it was', () => {
    expect(panes.fromViewRef(panes.viewRef(3, 7))).toEqual({ key: 3, gen: 7 });
    expect(panes.fromViewRef(panes.viewRef(0, 1))).toEqual({ key: 0, gen: 1 });
    // (a plain key, as the band graph's own view sends: request 0)
    expect(panes.fromViewRef(BigInt(0xffff_fff0))).toEqual({ key: 0xffff_fff0, gen: 0 });
    expect(panes.viewRef(2, 1)).not.toBe(panes.viewRef(2, 2));
  });
});
