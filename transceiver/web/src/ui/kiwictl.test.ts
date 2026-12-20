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
import * as K from '../engine/kiwi';
import { KiwiBoxSchema, KiwiDemod, KiwiFoundSchema, KiwiRxState_Phase as Phase, KiwiRxStateSchema, Mode, ReceiverParamsSchema, ReceiverStateSchema, RxAgc, type ReceiverState } from '../wire/gen/control_pb';
import * as kiwictl from './kiwictl';
import { HERE, KIWI_BOX } from '../engine/rxcaps';
import * as uberctl from './uberctl';

let sent: { case: string; value: Record<string, unknown> }[] = [];
let reqId = 100;

beforeEach(() => {
  sent = [];
  localStorage.clear();
  useStore.setState({
    send: (m) => (sent.push(m as never), ++reqId),
    receivers: {},
    selectedRx: null,
    kiwiBoxes: [],
    kiwiFound: null,
    kiwiDemod: {},
    kiwiOpen: false,
    access: 'full',
    connected: true,
    codec: 'opus',
  });
});

const rxOn = (id: number, kiwi: MessageInitShape<typeof KiwiRxStateSchema>, hz = 7_074_000): ReceiverState =>
  create(ReceiverStateSchema, { receiverId: id, params: { freqMhz: BigInt(hz * 1000), mode: Mode.USB, lowHz: 100, highHz: 2800, binaural: true }, kiwi: create(KiwiRxStateSchema, { boxId: 3, label: 'Shack', phase: Phase.LIVE, ...kiwi }) });

describe('the server’s KiwiSDR (Offload) messages', () => {
  it('the saved boxes and those found go into the store', () => {
    const boxes = [create(KiwiBoxSchema, { id: 3, label: 'Shack', host: '192.168.9.40', port: 9073 })];
    expect(kiwictl.take(0, { case: 'kiwiBoxes', value: { boxes } } as never)).toBe(true);
    expect(useStore.getState().kiwiBoxes).toEqual(boxes);
    const found = create(KiwiFoundSchema, { done: false, note: 'searched 192.168.9.0/24' });
    expect(kiwictl.take(0, { case: 'kiwiFound', value: found } as never)).toBe(true);
    expect(useStore.getState().kiwiFound).toEqual(found);
    expect(kiwictl.take(0, { case: 'ubersdrFound', value: {} } as never)).toBe(false);
  });
  it('a check answered by its request’s id; an error in the server’s words', async () => {
    const p = kiwictl.probe('http://192.168.9.40:8073/');
    expect(sent[0]).toEqual({ case: 'kiwiProbe', value: { address: 'http://192.168.9.40:8073/' } });
    kiwictl.take(reqId, { case: 'kiwiProbed', value: { address: 'x', host: '192.168.9.40', port: 9073, stockKiwisdr: false } } as never);
    await expect(p).resolves.toMatchObject({ host: '192.168.9.40', port: 9073 });
    const q = kiwictl.save({ label: 'Shack', host: '192.168.9.40', port: 9073, origin: 'manual' });
    expect(sent[1]!.case).toBe('kiwiSave');
    expect(sent[1]!.value).toEqual({ box: { id: 0, label: 'Shack', host: '192.168.9.40', port: 9073, webPort: 0, origin: 'manual', originKey: '', calDb: 0, attenuatorDb: 0, attenuateTx: false } });
    // (errors come as the server's Error, by the same route as UberSDR's answers)
    uberctl.reply(reqId, { case: 'error', value: { message: 'it answers as a stock KiwiSDR' } } as never);
    await expect(q).rejects.toThrow('it answers as a stock KiwiSDR');
  });
  it('an edit sends the whole box back, changed', () => {
    const b = create(KiwiBoxSchema, { id: 3, label: 'Shack', host: '192.168.9.40', port: 9073, webPort: 8073, origin: 'local', originKey: 'shack.local', calDb: -1, attenuatorDb: 10, attenuateTx: true });
    void kiwictl.save({ ...kiwictl.editOf(b), calDb: 2.5 }).catch(() => {});
    expect(sent[0]!.value).toEqual({ box: { id: 3, label: 'Shack', host: '192.168.9.40', port: 9073, webPort: 8073, origin: 'local', originKey: 'shack.local', calDb: 2.5, attenuatorDb: 10, attenuateTx: true } });
  });
  it('browse, delete and resume', () => {
    kiwictl.browse();
    kiwictl.browse(true);
    void kiwictl.remove(3).catch(() => {});
    kiwictl.resume(9);
    expect(sent).toEqual([
      { case: 'kiwiBrowse', value: { refresh: false } },
      { case: 'kiwiBrowse', value: { refresh: true } },
      { case: 'kiwiDelete', value: { id: 3 } },
      { case: 'kiwiResume', value: { receiverId: 9 } },
    ]);
  });
});

describe('a receiver started on a box', () => {
  it('a saved box by its id, an unsaved one by its address; on the selected receiver’s tuning; selected when it comes', () => {
    useStore.setState({ receivers: { 1: create(ReceiverStateSchema, { receiverId: 1, params: { freqMhz: 3_573_000_000n, mode: Mode.USB, lowHz: 100, highHz: 2800 } }) }, selectedRx: 1, kiwiOpen: true });
    kiwictl.listen({ boxId: 3, label: 'Shack', address: '192.168.9.40:9073' });
    kiwictl.listen({ boxId: 0, label: 'garden.local', address: '192.168.9.41:9073' });
    const [a, b] = sent as { case: string; value: { clientRef: bigint; params: { freqMhz: bigint; mode: Mode }; kiwi: unknown; ubersdr?: unknown } }[];
    expect(a!.case).toBe('receiverCreate');
    expect(a!.value.clientRef).toBe(uberctl.NEW_REF);
    expect(a!.value.kiwi).toEqual({ boxId: 3, address: '', label: 'Shack', demod: KiwiDemod.SERVER });
    expect(a!.value.ubersdr).toBeUndefined();
    expect([a!.value.params.freqMhz, a!.value.params.mode]).toEqual([3_573_000_000n, Mode.USB]);
    expect(b!.value.kiwi).toEqual({ boxId: 0, address: '192.168.9.41:9073', label: 'garden.local', demod: KiwiDemod.SERVER });
    expect(useStore.getState().kiwiOpen).toBe(false);
  });
  it('the selected receiver beyond the box’s 33.3 MHz: 20 m FT8', () => {
    useStore.setState({ receivers: { 1: create(ReceiverStateSchema, { receiverId: 1, params: { freqMhz: 50_313_000_000n, mode: Mode.USB, lowHz: 100, highHz: 2800 } }) }, selectedRx: 1 });
    kiwictl.listen({ boxId: 3, label: 'Shack', address: '' });
    expect((sent[0]!.value.params as { freqMhz: bigint }).freqMhz).toBe(14_074_000_000n);
  });
});

describe('receivers on boxes kept for a reload', () => {
  it('every setting, not one that ended', () => {
    useStore.setState({ receivers: { 4: rxOn(4, {}), 5: rxOn(5, { phase: Phase.ENDED }), 6: rxOn(6, { boxId: 0, label: 'garden.local', address: '192.168.9.41:9073', phase: Phase.BUSY }) } });
    const k = kiwictl.keptNow();
    expect(k.map((x) => [x.boxId, x.address, x.label])).toEqual([
      [3, '', 'Shack'],
      [0, '192.168.9.41:9073', 'garden.local'],
    ]);
    expect(K.paramsOf(k[0]!)?.binaural).toBe(true);
  });
  it('brought back on a (re)connection, signed in, with none on boxes already', () => {
    const params = create(ReceiverParamsSchema, { freqMhz: 7_074_000_000n, mode: Mode.USB, lowHz: 100, highHz: 2800, binaural: true });
    P.put('kiwiRxs', [K.keptOf(rxOn(4, {}).kiwi!, params)]);
    kiwictl.restore();
    expect(sent).toHaveLength(1);
    const v = sent[0]!.value as { clientRef: bigint; params: unknown; kiwi: unknown };
    expect(v.clientRef).toBe(uberctl.BACK_REF);
    expect(v.params).toEqual(params);
    expect(v.kiwi).toEqual({ boxId: 3, address: '', label: 'Shack', demod: KiwiDemod.SERVER });
    // (not again while some are there; not for a page that isn't signed in)
    sent = [];
    useStore.setState({ receivers: { 9: rxOn(9, {}) } });
    kiwictl.restore();
    useStore.setState({ receivers: {}, access: 'listen' as never });
    kiwictl.restore();
    expect(sent).toEqual([]);
  });
  it('kept as they change while connected (not while being brought back)', () => {
    // (past the restore above: kept again)
    const now = vi.spyOn(Date, 'now').mockReturnValue(Date.now() + 10_000);
    const off = kiwictl.watchKept();
    useStore.setState({ receivers: { 4: rxOn(4, {}) } });
    expect(P.get('kiwiRxs').map((k) => k.label)).toEqual(['Shack']);
    off();
    now.mockRestore();
  });
});

describe('who demodulates a receiver on a box', () => {
  const shack = { boxId: 3, label: 'Shack', address: '192.168.9.40:9073' };
  const garden = { boxId: 0, label: 'garden.local', address: '192.168.9.41:9073' };
  const demodOf = (i: number) => (sent[i]!.value.kiwi as { demod: KiwiDemod }).demod;
  it('this server by default; the box when chosen, remembered for that box only (a saved one by its id), in the page’s settings', () => {
    expect([kiwictl.choiceFor(shack), kiwictl.choiceFor(garden)]).toEqual(['server', 'server']);
    kiwictl.listen(shack, 'box');
    expect(demodOf(0)).toBe(KiwiDemod.BOX);
    expect([kiwictl.choiceFor(shack), kiwictl.choiceFor(garden)]).toEqual(['box', 'server']);
    expect(P.get('kiwiDemod')).toEqual({ '#3': 'box' });
    // (listened to again without a choice: as last chosen; the other box as before)
    kiwictl.listen(shack);
    kiwictl.listen(garden);
    expect([demodOf(1), demodOf(2)]).toEqual([KiwiDemod.BOX, KiwiDemod.SERVER]);
    // (an unsaved box by its address; back to this server: forgotten, the default)
    kiwictl.choose(garden, 'box');
    expect(P.get('kiwiDemod')).toEqual({ '#3': 'box', '@192.168.9.41:9073': 'box' });
    kiwictl.choose(shack, 'server');
    expect(useStore.getState().kiwiDemod).toEqual({ '@192.168.9.41:9073': 'box' });
    // (damaged settings cleaned as they're loaded)
    expect(K.cleanChoices({ '#3': 'box', '#x': 'box', '@a:1': 'server', '': 'box', '@b:2': 'box' })).toEqual({ '#3': 'box', '@b:2': 'box' });
    expect(K.cleanChoices([])).toBeUndefined();
  });
  it('a new receiver the box demodulates starts with what its demodulator has: RADE as USB, medium AGC as slow, at most ±12 kHz', () => {
    useStore.setState({
      receivers: { 1: create(ReceiverStateSchema, { receiverId: 1, params: { freqMhz: 14_236_000_000n, mode: Mode.RADE, lowHz: 100, highHz: 3000, agc: { speed: RxAgc.MEDIUM } } }) },
      selectedRx: 1,
    });
    kiwictl.listen(shack, 'box');
    const p = sent[0]!.value.params as { mode: Mode; lowHz: number; highHz: number; agc: { speed: RxAgc } };
    expect([p.mode, p.agc.speed]).toEqual([Mode.USB, RxAgc.SLOW]);
    // (this server's: as it was)
    kiwictl.listen(shack, 'server');
    expect((sent[1]!.value.params as { mode: Mode }).mode).toBe(Mode.RADE);
  });
  it('fitted to the box’s demodulator: nothing when it has it all; a filter too wide narrowed', () => {
    const C = { ...KIWI_BOX };
    expect(kiwictl.fitFor(C, { mode: Mode.USB, lowHz: 100, highHz: 2800, agc: { speed: RxAgc.FAST } as never })).toBeNull();
    expect(kiwictl.fitFor(C, { mode: Mode.IQ, lowHz: -20000, highHz: 20000, agc: { speed: RxAgc.OFF } as never })).toEqual({ mode: Mode.IQ, lowHz: -10000, highHz: 10000 });
    expect(kiwictl.fitFor(C, { mode: Mode.FM, lowHz: -16000, highHz: 16000, agc: { speed: RxAgc.SLOW } as never })).toEqual({ mode: Mode.FM, lowHz: -6000, highHz: 6000 });
    expect(kiwictl.fitFor(HERE, { mode: Mode.RADE, lowHz: 100, highHz: 3000 })).toBeNull();
  });
  it('switched on the badge: KiwiDemodSet (what the box hasn’t changed first), remembered for the box; nothing when it’s so already', () => {
    const r4 = rxOn(4, {});
    r4.params = create(ReceiverParamsSchema, { freqMhz: 7_074_000_000n, mode: Mode.USB, lowHz: 100, highHz: 2800, agc: { speed: RxAgc.MEDIUM } });
    useStore.setState({ receivers: { 4: r4 } });
    kiwictl.setDemod(4, 'box');
    expect(sent.map((m) => m.case)).toEqual(['receiverUpdate', 'kiwiDemodSet']);
    expect((sent[0]!.value.params as { agc: { speed: RxAgc } }).agc.speed).toBe(RxAgc.SLOW);
    expect(sent[1]!.value).toEqual({ receiverId: 4, demod: KiwiDemod.BOX });
    expect(kiwictl.choiceFor(shack)).toBe('box');
    // (already this server's: nothing; back to this server: only the switch)
    sent = [];
    kiwictl.setDemod(4, 'server');
    expect(sent).toEqual([]);
    useStore.setState({ receivers: { 4: rxOn(4, { demod: KiwiDemod.BOX }) } });
    kiwictl.setDemod(4, 'server');
    expect(sent).toEqual([{ case: 'kiwiDemodSet', value: { receiverId: 4, demod: KiwiDemod.SERVER } }]);
    expect(kiwictl.choiceFor(shack)).toBe('server');
    // (not a receiver on a box: nothing)
    sent = [];
    useStore.setState({ receivers: { 5: create(ReceiverStateSchema, { receiverId: 5 }) } });
    kiwictl.setDemod(5, 'box');
    expect(sent).toEqual([]);
  });
  it('kept with the receiver for a reload, and brought back demodulated the same way', () => {
    useStore.setState({ receivers: { 4: rxOn(4, { demod: KiwiDemod.BOX }), 6: rxOn(6, {}) } });
    const k = kiwictl.keptNow();
    expect(k.map((x) => x.demod)).toEqual(['box', undefined]);
    expect(K.cleanKept(JSON.parse(JSON.stringify(k)))).toEqual(k);
    expect(K.cleanKept([{ ...k[0], demod: 'elsewhere' }])![0]!.demod).toBeUndefined();
    P.put('kiwiRxs', k);
    useStore.setState({ receivers: {} });
    kiwictl.restore();
    expect([demodOf(0), demodOf(1)]).toEqual([KiwiDemod.BOX, KiwiDemod.SERVER]);
  });
});
