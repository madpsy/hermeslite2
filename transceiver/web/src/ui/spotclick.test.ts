// A click on a spot whose station works split: the transmitter put where it listens, on whichever receiver may be
// borrowed, or one made for it; what's never touched (a split the operator set, a locked receiver, anything while
// transmitting); and undoing it.

import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {} });
});
import { useStore } from '../store';
import * as mixer from '../engine/mixer';
import * as N from '../engine/notify';
import * as S from '../engine/spots';
import { Mode } from '../wire/gen/control_pb';
import * as spotsctl from './spotsctl';
import * as tune from './tunectl';
import * as vfoctl from './vfoctl';

type Msg = { case: string; value: { clientRef?: bigint; receiverId?: number; params?: Record<string, unknown> } };
let sent: Msg[] = [];
let late: Msg[] = [];
let holding = false;
let holdUpdates = false;
let nextId = 1;

/** The server's part, and what App does with a receiver made for a spot. */
function answer(m: Msg): void {
  const st = useStore.getState();
  const id = m.value.receiverId;
  if (m.case === 'receiverUpdate' && holdUpdates) return;
  if (m.case === 'receiverUpdate' && id !== undefined) {
    const r = st.receivers[id]!;
    const p = Object.fromEntries(Object.entries(m.value.params!).filter(([k, v]) => v !== undefined && !k.startsWith('$')));
    useStore.setState({ receivers: { ...st.receivers, [id]: { ...r, params: { ...r.params, ...p } } as never } });
  } else if (m.case === 'receiverDelete' && id !== undefined) {
    const { [id]: _, ...rest } = st.receivers;
    useStore.setState({ receivers: rest, txRx: st.txRx === id ? null : st.txRx });
  } else if (m.case === 'receiverCreate') {
    const made = nextId++;
    useStore.setState({ receivers: { ...st.receivers, [made]: { receiverId: made, params: m.value.params } as never } });
    if (m.value.clientRef === vfoctl.SPOT_REF) {
      useStore.setState({ mix: { ...st.mix, [made]: { ...mixer.STRIP, mute: true } } });
      vfoctl.madeForSpot(made);
    }
    if (m.value.clientRef === 3n) useStore.setState({ txRx: made });
  }
}
const send = (m: Msg) => {
  sent.push(m);
  if (holding && m.case === 'receiverCreate') late.push(m);
  else answer(m);
  return 1;
};

const rx = (khz: number, o: object = {}) => ({ id: nextId++, r: { params: { freqMhz: BigInt(khz * 1e6), mode: Mode.CWU, lowHz: -250, highHz: 250, cwPitchHz: 600, rit: { on: true, hz: 100 } }, ...o } });
function setup(list: ReturnType<typeof rx>[], o: object = {}): number[] {
  const receivers = Object.fromEntries(list.map(({ id, r }) => [id, { receiverId: id, ...r }]));
  useStore.setState({ receivers: receivers as never, selectedRx: list[0]?.id ?? null, txRx: null, track: null, locked: {}, decoders: {}, transcribe: {}, mix: {}, ...o } as never);
  return list.map((x) => x.id);
}
const spot = (p: Partial<S.Spot> = {}): S.Spot => ({ source: 'cluster', call: '3Y0K', hz: 14_023_000, mode: 'CW', comment: '', spotter: '', timeMs: 0, expiresMs: 1, argb: 0, ...p });
const UP2 = spot({ splitHz: 14_025_000 });
const st = () => useStore.getState();
const khzOf = (id: number) => tune.dialOf(id) / 1000;
const toast = () => N.useNotify.getState().toasts.find((t) => t.note.id === 'spot-split')?.note;
const said = () => N.useNotify.getState().toasts.map((t) => t.note.title).join('\n');
const undo = async () => N.runAction(toast()!.actions[0]!, toast()!, { full: true, now: Date.now(), ask: () => true });

beforeEach(() => {
  vfoctl.lockTx(null);
  sent = [];
  late = [];
  holding = false;
  holdUpdates = false;
  nextId = Math.ceil(nextId / 100) * 100 + 1;
  N.useNotify.setState({ toasts: [] });
  useStore.setState({ send: send as never, spotCfg: { ...S.CFG_DEFAULTS }, tx: { freq: 0, lo: 0, hi: 0, keyed: false, refused: false }, radios: [], bound: null, xvtr: '', codec: 'opus' } as never);
});

describe('a click on a spot that works split', () => {
  it('two receivers: the other transmits where it listens, in its mode; said, with where', () => {
    const [a, b] = setup([rx(14_100), rx(7_010, { })]);
    useStore.setState({ receivers: { ...st().receivers, [b!]: { ...st().receivers[b!]!, params: { ...st().receivers[b!]!.params!, mode: Mode.LSB } } as never } });
    spotsctl.tuneTo(UP2);
    expect([khzOf(a!), khzOf(b!)]).toEqual([14_023, 14_025]);
    expect(st()).toMatchObject({ txRx: b, selectedRx: a });
    expect(st().receivers[b!]!.params).toMatchObject({ mode: Mode.CWU, rit: { on: false, hz: 0 } });
    expect(sent.filter((m) => m.case === 'receiverCreate')).toHaveLength(0);
    expect(vfoctl.splitBySpot()).toBe(true);
    expect(toast()).toMatchObject({ title: 'Split: transmitting on 14025.0 kHz (UP 2), VFO B', body: 'Listening on 14023.0 kHz', actions: [{ label: 'Undo split' }] });
  });

  it('Undo: one click, the transmitter and the receiver borrowed as they were', async () => {
    const [a, b] = setup([rx(14_100), rx(7_010)]);
    spotsctl.tuneTo(UP2);
    expect(await undo()).toEqual({ ok: true, dismiss: true });
    expect(st().txRx).toBeNull();
    expect([khzOf(a!), khzOf(b!)]).toEqual([14_023, 7_010]);
    expect(st().receivers[b!]!.params).toMatchObject({ rit: { on: true, hz: 100 } });
    expect(toast()).toBeUndefined();
  });

  it('one receiver: one is made for it, muted, and goes again when split comes off', () => {
    const [a] = setup([rx(14_100)]);
    spotsctl.tuneTo(UP2);
    const made = st().txRx!;
    expect(made).not.toBe(a);
    expect(sent.find((m) => m.case === 'receiverCreate')!.value).toMatchObject({ clientRef: 7n, params: { freqMhz: 14_025_000_000n, mode: Mode.CWU } });
    expect(st().mix[made]!.mute).toBe(true);
    expect(st().selectedRx).toBe(a);
    // the Split button takes it off too
    vfoctl.split(false);
    expect(st().txRx).toBeNull();
    expect(Object.keys(st().receivers)).toEqual([String(a)]);
  });

  it('one receiver, the new one not here yet: another click changes what it’s for, a simplex spot lets it go', () => {
    const [a] = setup([rx(14_100)]);
    holding = true;
    spotsctl.tuneTo(UP2);
    spotsctl.tuneTo(spot({ hz: 14_030_000, splitHz: 14_035_000 }));
    expect(late).toHaveLength(1);
    expect(st().txRx).toBeNull();
    answer(late.pop()!);
    expect(khzOf(st().txRx!)).toBe(14_035);
    expect(Object.keys(st().receivers)).toHaveLength(2);

    vfoctl.undoSpotSplit();
    spotsctl.tuneTo(UP2);
    spotsctl.tuneTo(spot());
    answer(late.pop()!);
    expect(st().txRx).toBeNull();
    expect(Object.keys(st().receivers)).toEqual([String(a)]);
  });

  it('...nor set over a split made by hand meanwhile, nor once transmitting has begun', () => {
    const [a, b] = setup([rx(14_100), rx(7_010)], {});
    useStore.setState({ locked: { [b!]: true } });
    holding = true;
    spotsctl.tuneTo(UP2);
    vfoctl.lockTx(b!);
    answer(late.pop()!);
    expect(st().txRx).toBe(b);
    expect(Object.keys(st().receivers).map(Number)).toEqual([a, b]);

    vfoctl.lockTx(null);
    spotsctl.tuneTo(UP2);
    useStore.setState({ tx: { ...st().tx!, keyed: true } });
    answer(late.pop()!);
    expect(st().txRx).toBeNull();
    expect(Object.keys(st().receivers).map(Number)).toEqual([a, b]);
    expect(said()).toMatch(/you were transmitting/);
  });

  it('one that never comes is asked for again; when it does come late it’s let go', () => {
    vi.useFakeTimers();
    setup([rx(14_100)]);
    holding = true;
    spotsctl.tuneTo(UP2);
    vi.advanceTimersByTime(6000);
    spotsctl.tuneTo(UP2);
    expect(late).toHaveLength(2);
    answer(late[0]!);
    const tx = st().txRx;
    expect(tx).not.toBeNull();
    answer(late[1]!);
    expect(st().txRx).toBe(tx);
    expect(Object.keys(st().receivers)).toHaveLength(2);
    vi.useRealTimers();
  });

  it('the same spot, and another, clicked after it: the split moves, the borrowed receiver’s own place kept', () => {
    const [, b] = setup([rx(14_100), rx(7_010)]);
    spotsctl.tuneTo(UP2);
    spotsctl.tuneTo(UP2);
    spotsctl.tuneTo(spot({ hz: 14_195_000, splitHz: 14_200_000, mode: 'SSB' }));
    expect(khzOf(b!)).toBe(14_200);
    expect(st().receivers[b!]!.params!.mode).toBe(Mode.USB);
    vfoctl.undoSpotSplit();
    expect(khzOf(b!)).toBe(7_010);
    expect(st().receivers[b!]!.params!.mode).toBe(Mode.CWU);
  });

  it('a locked, decoding, transcribing or remote receiver isn’t borrowed', () => {
    const [a, b, c, d, e] = setup([rx(14_100), rx(7_010), rx(7_011), rx(7_012), rx(7_013, { usbRx: {} })]);
    useStore.setState({ locked: { [b!]: true }, decoders: { [c!]: {} }, transcribe: { [d!]: {} } } as never);
    spotsctl.tuneTo(UP2);
    expect([b, c, d, e].map((x) => khzOf(x!))).toEqual([7_010, 7_011, 7_012, 7_013]);
    expect(khzOf(st().txRx!)).toBe(14_025);
    expect([a, b, c, d, e]).not.toContain(st().txRx);
  });

  it('dual watch: the two stay apart by the split', () => {
    const [a, b] = setup([rx(14_100), rx(14_110)]);
    useStore.setState({ track: { a: a!, b: b!, offset: 10_000 } });
    spotsctl.tuneTo(UP2);
    expect(st().track).toEqual({ a, b, offset: 2000 });
    expect(khzOf(b!)).toBe(14_025);
  });

  it('16 receivers, none to spare: tuned, and said', () => {
    const ids = setup(Array.from({ length: 16 }, () => rx(7_010)));
    useStore.setState({ locked: Object.fromEntries(ids.slice(1).map((i) => [i, true])) as never });
    spotsctl.tuneTo(UP2);
    expect(khzOf(ids[0]!)).toBe(14_023);
    expect(st().txRx).toBeNull();
    expect(said()).toMatch(/no receiver free/);
    // (nor is the last spot's split left on for this one)
    useStore.setState({ locked: {} });
    spotsctl.tuneTo(UP2);
    expect(st().txRx).toBe(ids[1]);
    useStore.setState({ locked: Object.fromEntries(ids.slice(1).map((i) => [i, true])) as never });
    spotsctl.tuneTo(spot({ hz: 14_050_000, splitHz: 14_055_000 }));
    expect(st().txRx).toBeNull();
  });
});

describe('what a spot’s split never does', () => {
  it('a simplex spot takes off a split a spot set, wherever the click', () => {
    const [a, b] = setup([rx(14_100), rx(7_010)]);
    for (const simplex of [() => spotsctl.tuneTo(spot({ hz: 14_050_000 })), () => spotsctl.tuneSelected(14_050_000, '')]) {
      spotsctl.tuneTo(UP2);
      expect(st().txRx).toBe(b);
      simplex();
      expect(st().txRx).toBeNull();
      expect([khzOf(a!), khzOf(b!)]).toEqual([14_050, 7_010]);
    }
  });

  it('a split set by hand stays through every spot, B left where it is; a split spot says so', () => {
    const [a, b] = setup([rx(14_100), rx(14_110)]);
    vfoctl.split(true);
    spotsctl.tuneTo(spot());
    expect(st().txRx).toBe(b);
    spotsctl.tuneTo(UP2);
    expect(st().txRx).toBe(b);
    expect([khzOf(a!), khzOf(b!)]).toEqual([14_023, 14_110]);
    expect(toast()!.title).toBe('It listens on 14025.0 kHz (UP 2): your own split is on, so TX stays on B');
    expect(toast()!.actions).toEqual([]);
  });

  it('taken over by hand, it’s the operator’s: a simplex spot leaves it', () => {
    const [, b] = setup([rx(14_100), rx(14_110)]);
    spotsctl.tuneTo(UP2);
    vfoctl.lockTx(b!);
    spotsctl.tuneTo(spot());
    expect(st().txRx).toBe(b);
    expect(khzOf(b!)).toBe(14_025);
  });

  it('the band left, by a band button or by hand: off, and said; tuned about on it: stays', () => {
    const [a, b] = setup([rx(7_100), rx(7_010)]);
    spotsctl.tuneTo(UP2);
    tune.tuneTo(a!, 14_020_000);
    expect(st().txRx).toBe(b);
    tune.tuneTo(a!, 21_020_000, {}, 'band');
    expect(st().txRx).toBeNull();
    expect([khzOf(a!), khzOf(b!)]).toEqual([21_020, 7_010]);
    expect(said()).toMatch(/left the band/);
    // (nor does an old report of where it was, before the server has moved it, take it off)
    holdUpdates = true;
    spotsctl.tuneTo(UP2);
    useStore.setState({ receivers: { ...st().receivers } });
    expect(st().txRx).toBe(b);
  });

  it('the receiver hearing it closed: off', () => {
    const [a, b, c] = setup([rx(14_100), rx(7_010), rx(3_500)]);
    spotsctl.tuneTo(UP2);
    useStore.setState({ selectedRx: c });
    send({ case: 'receiverDelete', value: { receiverId: a! } });
    expect(st().txRx).toBeNull();
    expect(khzOf(b!)).toBe(7_010);
  });

  it('a TX lock on the receiver heard is put back after', () => {
    const [a, b] = setup([rx(14_100), rx(14_110)]);
    vfoctl.lockTx(a!);
    spotsctl.tuneTo(UP2);
    expect(st().txRx).toBe(b);
    spotsctl.tuneTo(spot());
    expect(st().txRx).toBe(a);
  });

  it('nothing at all while transmitting', async () => {
    const [a, b] = setup([rx(14_100), rx(7_010)]);
    useStore.setState({ tx: { ...st().tx!, keyed: true } });
    spotsctl.tuneTo(UP2);
    spotsctl.tuneTo(spot());
    expect(sent).toEqual([]);
    expect(st().txRx).toBeNull();
    expect(said()).toMatch(/Not while transmitting/);
    // (nor is one undone)
    useStore.setState({ tx: { ...st().tx!, keyed: false } });
    spotsctl.tuneTo(UP2);
    useStore.setState({ tx: { ...st().tx!, keyed: true } });
    sent = [];
    vfoctl.splitForSpot(a!, 14_030_000, 14_032_000, {});
    expect(await undo()).toMatchObject({ ok: false });
    expect(vfoctl.undoSpotSplit()).toBe(false);
    expect(st().txRx).toBe(b);
    expect([khzOf(a!), khzOf(b!)]).toEqual([14_023, 14_025]);
    expect(sent).toEqual([]);
  });

  it('nothing on a locked receiver: a split there is as it was', () => {
    const [a, b] = setup([rx(14_100), rx(7_010)]);
    spotsctl.tuneTo(UP2);
    useStore.setState({ locked: { [a!]: true } });
    sent = [];
    spotsctl.tuneTo(spot({ hz: 14_050_000 }));
    spotsctl.tuneTo(spot({ hz: 14_050_000, splitHz: 14_055_000 }));
    expect(sent).toEqual([]);
    expect(st().txRx).toBe(b);
  });

  it('turned off, or without a transmitter: only tuned', () => {
    const [a, b] = setup([rx(14_100), rx(7_010)]);
    spotsctl.setCfg({ split: false });
    spotsctl.tuneTo(UP2);
    spotsctl.setCfg({ split: true });
    useStore.setState({ tx: null });
    spotsctl.tuneTo(UP2);
    expect([khzOf(a!), khzOf(b!)]).toEqual([14_023, 7_010]);
    expect(st().txRx).toBeNull();
  });

  it('a borrowed receiver tuned, or listened to, since: left where it is', () => {
    const [a, b] = setup([rx(14_100), rx(7_010)]);
    spotsctl.tuneTo(UP2);
    tune.tuneTo(b!, 14_027_000);
    vfoctl.undoSpotSplit();
    expect(khzOf(b!)).toBe(14_027);
    // (selected: what's heard isn't moved from under the operator, nor closed)
    spotsctl.tuneTo(UP2);
    useStore.setState({ selectedRx: b });
    vfoctl.undoSpotSplit();
    expect(khzOf(b!)).toBe(14_025);
    expect(st().receivers[a!]).toBeDefined();
  });

  it('one made for it, unmuted since: kept', () => {
    setup([rx(14_100)]);
    spotsctl.tuneTo(UP2);
    const made = st().txRx!;
    useStore.setState({ mix: { ...st().mix, [made]: { ...st().mix[made]!, mute: false } } });
    vfoctl.undoSpotSplit();
    expect(st().receivers[made]).toBeDefined();
  });
});

describe('through a transverter', () => {
  const two = { name: '2m', rfHz: 144e6, ifHz: 28e6, widthHz: 2e6 };
  it('both on its IF, the air’s frequencies said', () => {
    const [a, b] = setup([rx(14_100), rx(7_010)]);
    useStore.setState({ radios: [{ radioId: 1, transverters: [two] }], bound: 1 } as never);
    spotsctl.tuneTo(spot({ hz: 144_300_000, splitHz: 144_305_000, mode: 'SSB' }));
    expect(st().xvtr).toBe('2m');
    expect([khzOf(a!), khzOf(b!)]).toEqual([28_300, 28_305]);
    expect(st().txRx).toBe(b);
    expect(toast()!.title).toBe('Split: transmitting on 144305.0 kHz (UP 5), VFO B');
  });
  it('listening past its range: tuned, no split, and said', () => {
    const [a, b] = setup([rx(14_100), rx(7_010)]);
    useStore.setState({ radios: [{ radioId: 1, transverters: [{ ...two, widthHz: 300e3 }] }], bound: 1 } as never);
    spotsctl.tuneTo(spot({ hz: 144_299_000, splitHz: 144_310_000, mode: 'SSB' }));
    expect(khzOf(a!)).toBe(28_299);
    expect(st().txRx).toBeNull();
    expect(khzOf(b!)).toBe(7_010);
    expect(said()).toMatch(/out of the transverter/);
  });
  it('a band nothing covers: nothing changes', () => {
    const [, b] = setup([rx(14_100), rx(7_010)]);
    spotsctl.tuneTo(UP2);
    sent = [];
    spotsctl.tuneTo(spot({ hz: 144_300_000, splitHz: 144_305_000 }));
    expect(sent).toEqual([]);
    expect(st().txRx).toBe(b);
  });
});
