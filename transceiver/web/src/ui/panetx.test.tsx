// TX lock: a pane's TX button keeps the transmitter on its receiver while others are clicked to listen; split is the
// same lock on the other VFO; a closed receiver lets go (TX follows the selected one again).

import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {}, dispatchEvent: () => true });
  g.document = { addEventListener: () => {}, visibilityState: 'visible' };
});
import { renderToStaticMarkup } from 'react-dom/server';
import { create } from '@bufbuild/protobuf';
import { useStore } from '../store';
import * as V from '../engine/vfos';
import { ReceiverStateSchema, ReceiverParamsSchema } from '../wire/gen/control_pb';
import { PaneTx, txLook } from './PaneTx';
import * as vfoctl from './vfoctl';
import * as T from './ctltargets';

// (A on 7.100 MHz, B on 7.150, C on 14.074: freqMhz in mHz, as the pane reads it)
const rx = (id: number, hz: number) => create(ReceiverStateSchema, { receiverId: id, params: create(ReceiverParamsSchema, { freqMhz: BigInt(hz) * 1000n }) });
const FORTY = { center: 7.125e6, span: 200e3 };
const TWENTY = { center: 14.074e6, span: 200e3 };
const st = () => useStore.getState();
const tx = () => V.txReceiver(Object.keys(st().receivers).map(Number), st().selectedRx, st().txRx);
// (rendered off a browser, the store's hooks read its initial state: the state now copied there first)
const button = (view: { center: number; span: number }) => {
  Object.assign(useStore.getInitialState(), st());
  return renderToStaticMarkup(<PaneTx view={view} paneKey={0} />);
};

beforeEach(() => {
  useStore.setState({
    receivers: { 1: rx(1, 7_100_000), 2: rx(2, 7_150_000), 3: rx(3, 14_074_000) },
    selectedRx: 1,
    txRx: null,
    tx: null,
    paneSources: {},
    notice: null,
  });
});

describe('the look', () => {
  it('is grey elsewhere, red as the selected one, solid red locked', () => {
    const ids = [1, 2, 3];
    expect(txLook(ids, 1, null, 1)).toBe('here');
    expect(txLook(ids, 1, null, 2)).toBe('off');
    expect(txLook(ids, 1, 2, 2)).toBe('locked');
    expect(txLook(ids, 1, 2, 1)).toBe('off');
    // (locked to the one selected: still locked)
    expect(txLook(ids, 1, 1, 1)).toBe('locked');
    // (locked to a receiver gone: as if not locked)
    expect(txLook(ids, 1, 9, 1)).toBe('here');
    expect(txLook([], null, null, 1)).toBe('off');
  });

  it("is the pane's own receiver's, in each pane", () => {
    // (40 m: A selected there; 20 m: C, the only one there)
    expect(button(FORTY)).toMatch(/class="pane-tx here"[^>]*aria-pressed="false"/);
    expect(button(FORTY)).toContain('Lock TX to A');
    expect(button(TWENTY)).toMatch(/class="pane-tx off"/);
    expect(button(TWENTY)).toContain('Lock TX to C');
    vfoctl.lockTx(3);
    expect(button(TWENTY)).toMatch(/class="pane-tx locked"[^>]*aria-pressed="true"/);
    expect(button(TWENTY)).toContain('TX locked to C');
    expect(button(FORTY)).toMatch(/class="pane-tx off"/);
    // (locked to A, B selected in the same pane: the pane's button is A's, to be seen and let go of there)
    vfoctl.lockTx(1);
    useStore.setState({ selectedRx: 2 });
    expect(button(FORTY)).toMatch(/class="pane-tx locked"/);
    expect(button(FORTY)).toContain('TX locked to A');
    vfoctl.lockTx(null);
    expect(button(FORTY)).toMatch(/class="pane-tx here"/);
    expect(button(FORTY)).toContain('Lock TX to B');
    // (no receiver in the pane: no button)
    expect(button({ center: 21.1e6, span: 200e3 })).toBe('');
  });
});

describe('the lock', () => {
  it('keeps the transmitter on its receiver whichever is clicked, until pressed again', () => {
    expect(tx()).toBe(1);
    vfoctl.lockTx(1);
    expect(vfoctl.txLocked()).toBe(1);
    useStore.setState({ selectedRx: 2 });
    expect(tx()).toBe(1);
    useStore.setState({ selectedRx: 3 });
    expect(tx()).toBe(1);
    vfoctl.lockTx(null);
    expect(vfoctl.txLocked()).toBeNull();
    expect(tx()).toBe(3);
  });

  it('moves to another pane’s receiver when that one is pressed', () => {
    vfoctl.lockTx(1);
    vfoctl.lockTx(3);
    expect(vfoctl.txLocked()).toBe(3);
    expect(tx()).toBe(3);
  });

  it('doesn’t change while transmitting', () => {
    vfoctl.lockTx(1);
    useStore.setState({ tx: { keyed: true } as never });
    vfoctl.lockTx(2);
    expect(st().txRx).toBe(1);
    expect(st().notice?.text).toBe('Not while transmitting');
    vfoctl.lockTx(null);
    expect(st().txRx).toBe(1);
  });

  it('lets go when its receiver closes: TX follows the selected one', () => {
    vfoctl.lockTx(3);
    const { 3: _gone, ...left } = st().receivers;
    useStore.setState({ receivers: left });
    expect(vfoctl.txLocked()).toBeNull();
    expect(tx()).toBe(1);
    expect(button(FORTY)).toMatch(/class="pane-tx here"/);
    // (a receiver that isn't there can't be locked)
    vfoctl.lockTx(3);
    expect(st().txRx).toBeNull();
  });
});

describe('split', () => {
  it('is the lock on a receiver other than the one heard', () => {
    vfoctl.lockTx(1);
    expect(vfoctl.splitOn()).toBe(false);
    useStore.setState({ selectedRx: 2 });
    expect(vfoctl.splitOn()).toBe(true);
    vfoctl.split(false);
    expect(vfoctl.txLocked()).toBeNull();
    expect(tx()).toBe(2);
  });

  it('on, lights the other VFO’s TX', () => {
    useStore.setState({ receivers: { 1: rx(1, 7_100_000), 2: rx(2, 7_150_000) } });
    vfoctl.split(true);
    expect(vfoctl.txLocked()).toBe(2);
    // (A selected, B in the same pane: the pane shows B's lock, and lets go of it: split off)
    expect(button(FORTY)).toMatch(/class="pane-tx locked"/);
    expect(button(FORTY)).toContain('TX locked to B');
    vfoctl.lockTx(null);
    expect(vfoctl.splitOn()).toBe(false);
  });
});

describe("a decoder window's Transmit on X", () => {
  it('moves the lock while TX is locked, else selects X', () => {
    vfoctl.transmitOn(2);
    expect(st().selectedRx).toBe(2);
    expect(st().txRx).toBeNull();
    vfoctl.lockTx(3);
    vfoctl.transmitOn(1);
    expect(st().txRx).toBe(1);
    expect(st().selectedRx).toBe(2);
    // (onto the selected one: still locked, so another clicked leaves it)
    vfoctl.transmitOn(2);
    expect(vfoctl.txLocked()).toBe(2);
    useStore.setState({ tx: { keyed: true } as never });
    vfoctl.transmitOn(3);
    expect(st().txRx).toBe(2);
  });
});

describe('a controller or key', () => {
  it('locks TX to its receiver, and lets go only of its own', () => {
    const t = T.HANDLERS['tx.pin'] as { on: (c: never) => boolean; setOn: (on: boolean, c: never) => void };
    const c = (rx: number | null) => ({ rx }) as never;
    expect(t.on(c(1))).toBe(false);
    t.setOn(true, c(1));
    expect(vfoctl.txLocked()).toBe(1);
    expect(t.on(c(1))).toBe(true);
    expect(t.on(c(2))).toBe(false);
    t.setOn(false, c(2));
    expect(vfoctl.txLocked()).toBe(1);
    t.setOn(false, c(1));
    expect(vfoctl.txLocked()).toBeNull();
  });
});
