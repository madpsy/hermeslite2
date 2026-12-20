import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), clear: () => mem.clear(), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {} });
});

import { create, type MessageInitShape } from '@bufbuild/protobuf';
import { useStore } from '../store';
import * as P from '../engine/prefs';
import * as H from '../engine/hl2rx';
import { Availability, Mode, RadioInfoSchema, RadioRxState_Phase as Phase, RadioRxStateSchema, ReceiverParamsSchema, ReceiverStateSchema, type ReceiverState } from '../wire/gen/control_pb';
import * as hl2ctl from './hl2ctl';
import * as uberctl from './uberctl';
import * as V from '../engine/vfos';

let sent: { case: string; value: Record<string, unknown> }[] = [];
let notes: string[] = [];

const mac = (last: number) => new Uint8Array([0x00, 0x1c, 0xc0, 0xa2, 0x3f, last]);
const MAC = (last: number) => `00:1c:c0:a2:3f:${last.toString(16).padStart(2, '0')}`;
const radio = (id: number, o: MessageInitShape<typeof RadioInfoSchema> = {}) => create(RadioInfoSchema, { radioId: id, name: `R${id}`, mac: mac(id), availability: Availability.AVAILABLE, capabilities: 3, ...o });
const own = (id: number, hz = 3_573_000): ReceiverState => create(ReceiverStateSchema, { receiverId: id, params: { freqMhz: BigInt(hz * 1000), mode: Mode.USB, lowHz: 100, highHz: 2800 } });
const onB = (id: number, o: MessageInitShape<typeof RadioRxStateSchema> = {}): ReceiverState =>
  create(ReceiverStateSchema, {
    receiverId: id,
    params: { freqMhz: 7_074_000_000n, mode: Mode.USB, lowHz: 100, highHz: 2800, binaural: true },
    radioRx: create(RadioRxStateSchema, { radioId: 2, name: 'Garden', beside: 'Shack', phase: Phase.LIVE, ...o }),
  });

useStore.subscribe((s, p) => {
  if (s.notice && s.notice !== p.notice) notes.push(s.notice.text);
});

beforeEach(() => {
  sent = [];
  notes = [];
  localStorage.clear();
  useStore.setState({
    send: (m) => (sent.push(m as never), sent.length),
    receivers: {},
    selectedRx: null,
    bound: 1,
    radios: [radio(1, { name: 'Shack' }), radio(2, { name: 'Garden' })],
    access: 'full',
    connected: true,
    codec: 'opus',
    pickerOpen: true,
  });
});

describe('a receiver started on another HL2', () => {
  it('on the selected receiver’s tuning, by the radio’s id; the radio list closes; selected when it comes (a new one’s ref)', () => {
    useStore.setState({ receivers: { 1: own(1) }, selectedRx: 1 });
    hl2ctl.listen(2);
    expect(sent).toHaveLength(1);
    const v = sent[0]!.value as { clientRef: bigint; params: { freqMhz: bigint; mode: Mode }; radio: unknown; kiwi?: unknown; ubersdr?: unknown };
    expect(sent[0]!.case).toBe('receiverCreate');
    expect(v.clientRef).toBe(uberctl.NEW_REF);
    expect(v.radio).toEqual({ radioId: 2 });
    expect([v.kiwi, v.ubersdr]).toEqual([undefined, undefined]);
    expect([v.params.freqMhz, v.params.mode]).toEqual([3_573_000_000n, Mode.USB]);
    expect(useStore.getState().pickerOpen).toBe(false);
  });
  it('none selected: 20 m FT8', () => {
    hl2ctl.listen(2);
    expect((sent[0]!.value.params as { freqMhz: bigint }).freqMhz).toBe(14_074_000_000n);
  });
  it('needs a radio taken; never the session’s own; at most 16 receivers', () => {
    useStore.setState({ bound: null });
    hl2ctl.listen(2);
    expect(notes).toEqual(['Take a radio first: a receiver on another HL2 runs beside your radio']);
    useStore.setState({ bound: 1 });
    hl2ctl.listen(1);
    useStore.setState({ receivers: Object.fromEntries(Array.from({ length: 16 }, (_, i) => [i + 1, own(i + 1)])) });
    hl2ctl.listen(2);
    expect(sent).toEqual([]);
    expect(notes[1]).toBe('At most 16 receivers: remove one first');
  });
});

describe('kept for when the session’s radio is taken again', () => {
  it('every setting, beside the radio held, ended ones too (the server tries again)', () => {
    useStore.setState({ receivers: { 1: own(1), 4: onB(4), 5: onB(5, { phase: Phase.ENDED, message: 'offline' }) } });
    const k = hl2ctl.keptNow();
    expect(k.map((x) => [x.beside, x.mac, x.name])).toEqual([
      [MAC(1), MAC(2), 'Garden'],
      [MAC(1), MAC(2), 'Garden'],
    ]);
    expect(H.paramsOf(k[0]!)?.binaural).toBe(true);
  });
  it('kept as they change while the radio is held; not as it’s let go', () => {
    const off = hl2ctl.watchKept();
    useStore.setState({ receivers: { 1: own(1), 4: onB(4) } });
    expect(P.get('hl2Rxs').map((k) => k.name)).toEqual(['Garden']);
    // (another radio's kept beside it stay)
    const other = { ...P.get('hl2Rxs')[0]!, beside: MAC(9) };
    P.put('hl2Rxs', [other, ...P.get('hl2Rxs')]);
    useStore.setState({ receivers: { 1: own(1) } });
    expect(P.get('hl2Rxs')).toEqual([other]);
    useStore.setState({ receivers: { 1: own(1), 4: onB(4) } });
    // (the radio let go: the page drops its receivers, the list stays)
    useStore.setState({ bound: null, receivers: {} });
    expect(P.get('hl2Rxs').map((k) => k.beside)).toEqual([MAC(9), MAC(1)]);
    off();
  });
  it('brought back as the radio is taken; those on a radio no longer known dropped, said so', () => {
    const params = create(ReceiverParamsSchema, { freqMhz: 7_074_000_000n, mode: Mode.USB, lowHz: 100, highHz: 2800, binaural: true });
    const garden = H.keptOf(MAC(1), MAC(2), 'Garden', params);
    const barn = H.keptOf(MAC(1), MAC(7), 'Barn', params);
    const elsewhere = H.keptOf(MAC(9), MAC(2), 'Garden', params);
    P.put('hl2Rxs', [garden, barn, elsewhere]);
    useStore.setState({ radios: [radio(1, { name: 'Shack' }), radio(12, { name: 'Garden', mac: mac(2) })] });
    hl2ctl.restore();
    expect(sent).toHaveLength(1);
    const v = sent[0]!.value as { clientRef: bigint; params: unknown; radio: unknown };
    expect(v.clientRef).toBe(uberctl.BACK_REF);
    expect(v.params).toEqual(params);
    expect(v.radio).toEqual({ radioId: 12 });
    expect(notes).toEqual(['Barn isn’t among the station’s radios now: its receiver wasn’t brought back']);
    expect(P.get('hl2Rxs')).toEqual([garden, elsewhere]);
  });
  it('after a reload, the radio’s own keep their letters and the HL2 ones follow (asked for after the radio’s own)', () => {
    // (letters go by receiver id, and the server numbers receivers in the order they're asked for)
    const app = import.meta.glob<string>('./App.tsx', { query: '?raw', import: 'default', eager: true })['./App.tsx']!;
    const bound = app.slice(app.indexOf("case 'radioBound': {"), app.indexOf("case 'receiverState': {"));
    const lastOwn = bound.lastIndexOf("case: 'receiverCreate'");
    expect(lastOwn).toBeGreaterThan(0);
    expect(bound.indexOf('hl2ctl.restore();')).toBeGreaterThan(lastOwn);
    // (nothing returns from the case between the radio's own and the HL2 ones)
    expect(bound.slice(lastOwn, bound.indexOf('hl2ctl.restore();'))).not.toMatch(/\bbreak;|\breturn\b/);
    // The order as it plays: the radio's receiver on 909 kHz asked for first, then the one on another HL2.
    const params = create(ReceiverParamsSchema, { freqMhz: 7_074_000_000n, mode: Mode.USB, lowHz: 100, highHz: 2800 });
    P.put('hl2Rxs', [H.keptOf(MAC(1), MAC(2), 'Garden', params)]);
    useStore.getState().send({ case: 'receiverCreate', value: { clientRef: 7n, params: create(ReceiverParamsSchema, { freqMhz: 909_000_000n, mode: Mode.AM }) } } as never);
    hl2ctl.restore();
    const ids = sent.map((_, i) => i + 1);
    const onOther = ids.filter((id) => (sent[id - 1]!.value as { radio?: unknown }).radio);
    expect(onOther.map((id) => V.letter(ids, id))).toEqual(['B']);
    expect(V.letter(ids, 1)).toBe('A');
  });
  it('not again while some are there; not without a radio', () => {
    P.put('hl2Rxs', [H.keptOf(MAC(1), MAC(2), 'Garden', create(ReceiverParamsSchema, { freqMhz: 7_074_000_000n, mode: Mode.USB }))]);
    useStore.setState({ receivers: { 4: onB(4) } });
    hl2ctl.restore();
    useStore.setState({ receivers: {}, bound: null });
    hl2ctl.restore();
    expect(sent).toEqual([]);
  });
});
