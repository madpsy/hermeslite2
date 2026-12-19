import { beforeEach, describe, expect, it, vi } from 'vitest';

// (Leaflet wants a browser to load in; the page's storage and window are stand-ins, a phone's: no windows of our own)
vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 400, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {}, focus: () => {} });
  g.matchMedia = () => ({ matches: true, addEventListener: () => {}, removeEventListener: () => {} });
});

import { create } from '@bufbuild/protobuf';
import { useStore } from '../store';
import { DivActionKind, DivAuto, DiversityStateSchema, DivSource, RadioInfoSchema, ReceiverStateSchema, type ReceiverParams } from '../wire/gen/control_pb';
import * as D from '../engine/diversity';
import * as ctl from './divctl';

const sent: { case: string; value: Record<string, unknown> }[] = [];
let req = 0;

function station(o: { pairs?: { radioA: number; radioB: number; wiring: string }[]; access?: 'full' | 'listen'; diversity?: Partial<D.DivSettings> } = {}) {
  sent.length = 0;
  const radios = [1, 2].map((id) => create(RadioInfoSchema, { radioId: id, name: `HL2 ${id}`, mac: new Uint8Array([0, 0, 0, 0, 0, id]) }));
  const r = create(ReceiverStateSchema, { receiverId: 5, params: { freqMhz: 7_074_000_000n, ...(o.diversity ? { diversity: D.divParams(undefined, o.diversity) } : {}) } });
  useStore.setState({
    radios,
    bound: 1,
    divPairs: (o.pairs ?? []) as never,
    access: o.access ?? 'full',
    receivers: { 5: r },
    notice: null,
    send: (m) => {
      sent.push(m as never);
      return ++req;
    },
  });
  ctl.useDiv.setState({ states: {}, logs: {}, sheet: false, wiring: null });
  ctl.reset();
}
const divOf = (m: { value: Record<string, unknown> }) => (m.value.params as ReceiverParams).diversity!;

beforeEach(() => station());

describe('a receiver’s diversity settings sent', () => {
  it('the whole message, the change over what it has, defaults filled in', () => {
    station({ diversity: { on: true, source: DivSource.DIV_STEREO } });
    ctl.setDiv(5, { averagingS: 1.5 });
    expect(sent).toHaveLength(1);
    expect(sent[0]!.case).toBe('receiverUpdate');
    expect(sent[0]!.value.receiverId).toBe(5);
    const d = divOf(sent[0]!);
    expect(D.settingsOf(d)).toEqual({ ...D.DEFAULTS, on: true, source: DivSource.DIV_STEREO, averagingS: 1.5 });
  });

  it('turned off: its state forgotten', () => {
    ctl.onState(create(DiversityStateSchema, { receiverId: 5 }));
    ctl.setDiv(5, { on: false });
    expect(ctl.useDiv.getState().states[5]).toBeUndefined();
  });

  it('no such receiver: nothing sent', () => {
    ctl.setDiv(9, { on: true });
    expect(sent).toHaveLength(0);
  });
});

describe('turning it on', () => {
  it('paired: on at once, the partner "the paired one"', () => {
    station({ pairs: [{ radioA: 1, radioB: 2, wiring: 'gpsdo' }] });
    ctl.turnOn(5);
    expect(sent).toHaveLength(1);
    expect(divOf(sent[0]!)).toMatchObject({ on: true, partnerRadioId: 0, source: DivSource.DIV_COMBINED, auto: DivAuto.DIV_PEAK });
    expect(ctl.useDiv.getState().wiring).toBeNull();
  });

  it('unpaired: the wiring dialog first; confirmed, the pair, the clocks, then diversity on, in that order', () => {
    ctl.turnOn(5, 'view');
    expect(sent).toHaveLength(0);
    expect(ctl.useDiv.getState().wiring).toEqual({ rx: 5, enable: true, from: 'view' });
    ctl.confirmPair(1, 2, 'hl2:00:00:00:00:00:01', [{ radioId: 2, name: 'HL2 2', clockIn: '76.8m', clockOut: 'off', was: { clockIn: 'crystal', clockOut: 'off' } }]);
    expect(sent.map((m) => m.case)).toEqual(['divPairSet', 'radioClockSet', 'receiverUpdate']);
    expect(sent[0]!.value).toEqual({ radioA: 1, radioB: 2, wiring: 'hl2:00:00:00:00:00:01' });
    expect(sent[1]!.value).toEqual({ radioId: 2, clockIn: '76.8m', clockOut: 'off' });
    expect(divOf(sent[2]!)).toMatchObject({ on: true, partnerRadioId: 0 });
    expect(ctl.useDiv.getState().wiring).toBeNull();
  });

  it('the dialog opened only to change the wiring: diversity left as it is', () => {
    ctl.openWiring(5);
    ctl.confirmPair(1, 2, 'none', []);
    expect(sent.map((m) => m.case)).toEqual(['divPairSet']);
  });

  it('a page that may not pair radios is told so', () => {
    station({ access: 'listen' });
    ctl.turnOn(5);
    expect(sent).toHaveLength(0);
    expect(ctl.useDiv.getState().wiring).toBeNull();
    expect(useStore.getState().notice?.text).toContain('sign in');
  });

  it('a pairing refused is said as such; other errors aren’t ours', () => {
    ctl.openWiring(null);
    ctl.confirmPair(1, 2, 'gpsdo', []);
    expect(ctl.onError(req, 'needs a signed-in page')).toBe(true);
    expect(useStore.getState().notice?.text).toBe("The radios couldn't be paired: needs a signed-in page");
    expect(ctl.onError(req, 'again')).toBe(false);
    expect(ctl.onError(12345, 'other')).toBe(false);
  });

  it('unpairing sends no wiring', () => {
    ctl.unpair(1, 2);
    expect(sent[0]).toEqual({ case: 'divPairSet', value: { radioA: 1, radioB: 2, wiring: '' } });
  });
});

describe('Null now, Peak now, Reset', () => {
  it('each sets the weight once: adjusting stops first, then the action', () => {
    station({ diversity: { on: true } });
    ctl.act(5, DivActionKind.DIV_NULL_NOW);
    expect(sent.map((m) => m.case)).toEqual(['receiverUpdate', 'diversityAction']);
    expect(divOf(sent[0]!)).toMatchObject({ auto: DivAuto.DIV_OFF, manual: false, hold: false });
    expect(sent[1]!.value).toEqual({ receiverId: 5, action: DivActionKind.DIV_NULL_NOW });
  });

  it('Null while keeping the null (or Peak while keeping the peak): only the action', () => {
    station({ diversity: { on: true, auto: DivAuto.DIV_NULL } });
    ctl.act(5, DivActionKind.DIV_NULL_NOW);
    expect(sent.map((m) => m.case)).toEqual(['diversityAction']);
    station({ diversity: { on: true } });
    ctl.act(5, DivActionKind.DIV_PEAK_NOW);
    expect(sent.map((m) => m.case)).toEqual(['diversityAction']);
    // (Peak while keeping the null: adjusting stops)
    station({ diversity: { on: true, auto: DivAuto.DIV_NULL } });
    ctl.act(5, DivActionKind.DIV_PEAK_NOW);
    expect(sent.map((m) => m.case)).toEqual(['receiverUpdate', 'diversityAction']);
  });

  it('already set once: only the action', () => {
    station({ diversity: { on: true, auto: DivAuto.DIV_OFF } });
    ctl.act(5, DivActionKind.DIV_RESET);
    expect(sent.map((m) => m.case)).toEqual(['diversityAction']);
  });
});

describe('the state and the log', () => {
  it('kept per receiver; the log grows by what each state says, stamped, the oldest let go', () => {
    ctl.onState(create(DiversityStateSchema, { receiverId: 5, log: ['Locked'] }));
    ctl.onState(create(DiversityStateSchema, { receiverId: 5, combining: true }));
    expect(ctl.useDiv.getState().states[5]!.combining).toBe(true);
    expect(ctl.useDiv.getState().logs[5]!.map((l) => l.text)).toEqual(['Locked']);
    const big = ctl.appendLog(undefined, Array.from({ length: ctl.LOG_MAX + 5 }, (_, i) => `l${i}`), 7);
    expect(big).toHaveLength(ctl.LOG_MAX);
    expect(big[0]).toEqual({ at: 7, text: 'l5' });
    expect(ctl.appendLog(big, [], 8)).toBe(big);
    ctl.clearLog(5);
    expect(ctl.useDiv.getState().logs[5]).toBeUndefined();
  });

  it('the last minute kept per receiver as states come; forgotten when it’s turned off, or goes', () => {
    ctl.onState(create(DiversityStateSchema, { receiverId: 5, levelADbm: -90, snrADb: 10 }));
    ctl.onState(create(DiversityStateSchema, { receiverId: 5, levelADbm: -91, snrADb: 11 }));
    expect(ctl.historyOf(5).map((h) => h.a)).toEqual([-90, -91]);
    ctl.setDiv(5, { on: false });
    expect(ctl.historyOf(5)).toEqual([]);
    ctl.onState(create(DiversityStateSchema, { receiverId: 5 }));
    ctl.gone(5);
    expect(ctl.historyOf(5)).toEqual([]);
  });

  it('the receiver gone: its state, log and dialog with it; the radio gone: all', () => {
    ctl.onState(create(DiversityStateSchema, { receiverId: 5, log: ['x'] }));
    ctl.onState(create(DiversityStateSchema, { receiverId: 6 }));
    ctl.openWiring(5);
    ctl.gone(5);
    const s = ctl.useDiv.getState();
    expect([s.states[5], s.logs[5], s.wiring]).toEqual([undefined, undefined, null]);
    expect(s.states[6]).toBeDefined();
    ctl.reset();
    expect(ctl.useDiv.getState().states).toEqual({});
  });

  it('opening the panel selects the receiver; without a dock it opens over the page; with one, the dock opens it', () => {
    useStore.setState({ selectedRx: null });
    ctl.open(5);
    expect(useStore.getState().selectedRx).toBe(5);
    expect(ctl.useDiv.getState().sheet).toBe(true);
    ctl.closeSheet();
    let asked = 0;
    ctl.setOpener(() => (asked++, true));
    ctl.open(5);
    expect(asked).toBe(1);
    expect(ctl.useDiv.getState().sheet).toBe(false);
    ctl.setOpener(() => false);
  });
});
