import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
const h = vi.hoisted(() => {
  const mem = new Map<string, string>();
  const keys: string[] = [];
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.KeyboardEvent = class {
    constructor(public type: string) {}
  };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {}, dispatchEvent: (e: { type: string }) => void keys.push(e.type) });
  g.document = { visibilityState: 'visible', addEventListener: () => {}, removeEventListener: () => {} };
  return { keys };
});

import { useStore } from '../store';
import * as R from '../engine/rc28';
import * as F from '../engine/tm2';
import * as D from '../engine/tm2display';
import * as rc28ctl from './rc28ctl';
import * as tm2ctl from './tm2ctl';
import * as ctltargets from './ctltargets';
import type { HidDev } from './ecoderctl';

function fake(vendorId: number, productId: number) {
  const sent: { id: number; data: number[] }[] = [];
  const d = {
    opened: true,
    vendorId,
    productId,
    productName: 'X',
    open: async () => {},
    close: async () => {},
    sendReport: async (id: number, data: Uint8Array) => void sent.push({ id, data: Array.from(data) }),
    oninputreport: null as ((e: { data: DataView; reportId?: number }) => void) | null,
    sent,
    report: (b: Uint8Array) => d.oninputreport?.({ data: new DataView(b.buffer), reportId: 0 }),
  };
  return d;
}
const asDev = (d: ReturnType<typeof fake>) => d as unknown as HidDev;

const rcRep = (buttons = 0x07, speed = 0, dir = 0) => {
  const b = new Uint8Array(32);
  b[0] = 1;
  b[1] = speed;
  b[3] = dir;
  b[5] = buttons;
  return b;
};
const tmRep = (o: { main?: number; e1?: number; e2?: number; buttons?: number } = {}) => {
  const b = new Uint8Array(9);
  b[0] = 1;
  const w = (i: number, v: number) => ((b[1 + 2 * i] = v & 0xff), (b[2 + 2 * i] = (v >> 8) & 0xff));
  w(0, o.main ?? 0);
  w(1, o.e2 ?? 0);
  w(2, o.e1 ?? 0);
  const bt = o.buttons ?? F.BUTTONS_IDLE;
  b[7] = bt & 0xff;
  b[8] = bt >> 8;
  return b;
};
const flush = () => new Promise((r) => setTimeout(r, 0));

const mainOf = (f: F.Frame) => Array.from({ length: 9 }, (_, i) => [F.getField(f, `main_${i + 1}l`), F.getField(f, `main_${i + 1}r`)]);
const textFrame = (t: string) => {
  const f = F.newFrame();
  F.displayMainText(f, t);
  return f;
};

beforeEach(() => {
  ctltargets.releaseAll();
  h.keys.length = 0;
  rc28ctl.reset();
  tm2ctl.reset();
  useStore.setState({ bound: 'r' as never, access: 'full', ctlOpen: false, connected: true, selectedRx: 1, receivers: { 1: { params: {} } } as never, mix: {}, volume: 0.5, rc28: R.clean(null), tm2: D.clean(null) });
});

describe('the RC-28 in the page', () => {
  it('TX is PTT while held; F1 does its tap; its LEDs are sent (TX lit while keyed)', async () => {
    const d = fake(R.VENDOR, R.PRODUCT);
    await rc28ctl.attach(asDev(d));
    expect(d.sent.some((s) => s.data[0] === 0x02)).toBe(true);
    d.report(rcRep(0x06));
    expect(h.keys).toEqual(['keydown']);
    rc28ctl.refresh();
    expect(d.sent.at(-1)!.data.slice(0, 2)).toEqual([0x01, R.ledByte({ ptt: true, link: false }) & ~(1 << 3)]);
    d.report(rcRep(0x07));
    expect(h.keys).toEqual(['keydown', 'keyup']);
    rc28ctl.detach(asDev(d));
  });

  it('toggled PTT is let go when the RC-28 goes, and nothing keys again', async () => {
    useStore.setState({ rc28: R.clean({ ptt: 'toggle' }) });
    const d = fake(R.VENDOR, R.PRODUCT);
    await rc28ctl.attach(asDev(d));
    d.report(rcRep(0x06));
    d.report(rcRep(0x07));
    expect(h.keys).toEqual(['keydown']);
    rc28ctl.detach(asDev(d));
    expect(h.keys).toEqual(['keydown', 'keyup']);
  });

  it('keys nothing from a page not signed in', async () => {
    useStore.setState({ access: 'listen' });
    const d = fake(R.VENDOR, R.PRODUCT);
    await rc28ctl.attach(asDev(d));
    d.report(rcRep(0x06));
    d.report(rcRep(0x07));
    expect(h.keys).toEqual([]);
    rc28ctl.detach(asDev(d));
  });

  it('the dial turns its binding, ten counts a detent, gathered', async () => {
    vi.useFakeTimers();
    useStore.setState({ rc28: R.clean({ dial: { fn: 'audio.volume', map: { m: 'adjust' } } }) });
    const d = fake(R.VENDOR, R.PRODUCT);
    await rc28ctl.attach(asDev(d));
    d.report(rcRep(0x07, 7, 1));
    d.report(rcRep(0x07, 8, 1));
    vi.advanceTimersByTime(60);
    expect(useStore.getState().volume).toBe(0.52);
    rc28ctl.detach(asDev(d));
    vi.useRealTimers();
  });
});

describe('the TM-2 in the page', () => {
  it('draws values as seven segments can', () => {
    expect([tm2ctl.segText('54%'), tm2ctl.segText('−4.5 dB'), tm2ctl.segText('14.074 MHz'), tm2ctl.segText('20 WPM')]).toEqual(['54', '-4.5', '14.074 MHZ', '20']);
  });

  it('draws its display and sends it as the 43-byte report; blanks it when the page closes', async () => {
    const d = fake(F.VENDOR, F.PRODUCT);
    await tm2ctl.attach(asDev(d));
    await flush();
    expect(d.sent.length).toBeGreaterThan(0);
    expect(d.sent[0]!.id).toBe(0);
    expect(d.sent[0]!.data.length).toBe(43);
    tm2ctl.stop();
    await flush();
    await flush();
    expect(d.sent.at(-1)!.data.every((x) => x === 0)).toBe(true);
    tm2ctl.detach(asDev(d));
  });

  it('E1 adjusts its page’s value and says it on the display; a tap steps its page', async () => {
    const d = fake(F.VENDOR, F.PRODUCT);
    await tm2ctl.attach(asDev(d));
    d.report(tmRep());
    d.report(tmRep({ e1: 2 }));
    expect(useStore.getState().volume).toBe(0.54);
    expect(mainOf(tm2ctl.frameNow())).toEqual(mainOf(textFrame('VOL    54')));
    d.report(tmRep({ e1: 2, buttons: F.BUTTONS_IDLE & ~(1 << 8) }));
    d.report(tmRep({ e1: 2 }));
    expect(mainOf(tm2ctl.frameNow())).toEqual(mainOf(textFrame('SQL    10')));
    tm2ctl.detach(asDev(d));
  });

  it('a key bound to PTT keys at once and is let go when the TM-2 goes', async () => {
    const s = D.clean(null);
    s.f[5] = { fn: 'tx.ptt', map: { m: 'hold' } };
    useStore.setState({ tm2: s });
    const d = fake(F.VENDOR, F.PRODUCT);
    await tm2ctl.attach(asDev(d));
    d.report(tmRep());
    d.report(tmRep({ buttons: F.BUTTONS_IDLE & ~(1 << 5) }));
    expect(h.keys).toEqual(['keydown']);
    tm2ctl.detach(asDev(d));
    expect(h.keys).toEqual(['keydown', 'keyup']);
  });

  it('the Display test steps through the groups and ends', () => {
    vi.useFakeTimers();
    tm2ctl.displayTest(true);
    expect(tm2ctl.getView().test).toBe(0);
    vi.advanceTimersByTime(1500);
    expect(tm2ctl.getView().test).toBe(1);
    vi.advanceTimersByTime(1500 * D.TEST_GROUPS.length);
    expect(tm2ctl.getView().test).toBeNull();
    vi.useRealTimers();
  });
});
