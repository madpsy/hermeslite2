// A packet decoder as the menus start it and its window sets it: the receiver's mode and filter for the modem, the
// audio asked for, the settings kept for the next one.

import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0, clear: () => mem.clear() };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {}, dispatchEvent: () => true });
  g.document = { addEventListener: () => {}, visibilityState: 'visible' };
});
vi.mock('../engine/windows', async (orig) => ({ ...(await orig<object>()), available: () => true, focus: () => true, close: () => {}, open: () => true }));

import { create } from '@bufbuild/protobuf';
import { useStore } from '../store';
import * as P from '../engine/prefs';
import * as K from '../engine/decoders/packetopts';
import * as D from '../engine/decoders/spec';
import type { PacketSpec } from '../engine/decoders/spec';
import { Codec, KiwiDemod, Mode, ReceiverParamsSchema, ReceiverStateSchema, type ReceiverParams } from '../wire/gen/control_pb';
import * as decwin from './decwin';

type Sent = { case: string; value: { receiverId?: number; codec?: Codec; sampleRate?: number; params?: Partial<ReceiverParams> } };
let sent: Sent[] = [];
const st = () => useStore.getState();
let nextRx = 0;
const rx = (hz: number, params: object = {}, more: object = {}) => {
  const id = ++nextRx;
  const r = create(ReceiverStateSchema, { receiverId: id, params: create(ReceiverParamsSchema, { freqMhz: BigInt(Math.round(hz)) * 1000n, mode: Mode.USB, lowHz: 100, highHz: 2800, ...params }), ...more });
  useStore.setState({ receivers: { ...st().receivers, [id]: r }, selectedRx: st().selectedRx ?? id });
  return id;
};
const opts = (id: number) => (st().decoders[id] as PacketSpec).opts;
/** What the receiver is asked to be; done, as the server would. */
const set = (id: number): Partial<ReceiverParams> | undefined => {
  const p = sent.findLast((m) => m.case === 'receiverUpdate' && m.value.receiverId === id)?.value.params;
  if (p) {
    const r = st().receivers[id]!;
    const given = Object.fromEntries(Object.entries(p).filter(([k, v]) => k !== '$typeName' && v !== undefined));
    useStore.setState({ receivers: { ...st().receivers, [id]: { ...r, params: { ...r.params!, ...given } } } });
  }
  sent = sent.filter((m) => m.case !== 'receiverUpdate');
  return p;
};
const asked = () => sent.filter((m) => m.case === 'audioSubscribe').map((m) => [m.value.codec, m.value.sampleRate]);

beforeEach(() => {
  sent = [];
  P.put('packet', K.PACKET_DEFAULT);
  useStore.setState({ receivers: {}, selectedRx: null, txRx: null, tx: null, decoders: {}, codec: 'opus', xvtr: '', bound: 1 as never, radios: [] as never, access: 'full', mix: {}, send: (m: unknown) => void sent.push(m as Sent) } as never);
});

describe('started from the menu', () => {
  it('on a dial: its sideband, the modem used there, 12 kHz lossless, muted', () => {
    const a = rx(7.1e6, { mode: Mode.CWU, lowHz: -250, highHz: 250 });
    decwin.attach(a, 'packet', 14.105e6);
    expect(opts(a)).toEqual(K.PACKET_DEFAULT);
    expect(set(a)).toMatchObject({ freqMhz: 14_105_000_000n, mode: Mode.LSB, lowHz: -3300, highHz: -100 });
    expect(asked()).toEqual([[Codec.PCM_S16LE, 12000]]);
    expect(st().mix[a]!.mute).toBe(true);
    expect(decwin.packetNeeds(a)).toBe('');
    // Europe's: IL2P with its CRC, the centre lower, USB; the rest of the settings left
    decwin.setPacket(a, { txdelay: 400, level: -6 });
    decwin.tuneToPacket(a, 7.04945e6);
    expect(set(a)).toMatchObject({ freqMhz: 7_049_450_000n, mode: Mode.USB, lowHz: 100, highHz: 3300 });
    expect(opts(a)).toEqual({ ...K.PACKET_DEFAULT, hz: 850, il2p: 'both', il2pCrc: true, txdelay: 400, level: -6 });
    // (and off again on the next)
    decwin.tuneToPacket(a, 10.1476e6);
    expect(opts(a)).toMatchObject({ hz: 1700, il2p: 'off', il2pCrc: false, txdelay: 400 });
  });
  it('where it is: the receiver left alone if it’s right for it, else made so', () => {
    for (const [mode, lowHz, highHz] of [[Mode.USB, 100, 2800], [Mode.LSB, -2800, -100], [Mode.FM, -6000, 6000]] as const) {
      const a = rx(29.25e6, { mode, lowHz, highHz });
      decwin.attach(a, 'packet');
      expect(set(a), Mode[mode]).toBeUndefined();
    }
    const cw = rx(14.03e6, { mode: Mode.CWU, lowHz: -250, highHz: 250 });
    decwin.attach(cw, 'packet');
    expect(set(cw)).toMatchObject({ mode: Mode.USB, lowHz: 100, highHz: 3300 });
    // (on one of packet's dials: the sideband used there)
    const net = rx(14.105e6, { mode: Mode.CWU, lowHz: -250, highHz: 250 });
    decwin.attach(net, 'packet');
    expect(set(net)).toMatchObject({ mode: Mode.LSB, lowHz: -3300, highHz: -100 });
    // (narrow, and LSB: widened, still LSB)
    const narrow = rx(14.105e6, { mode: Mode.LSB, lowHz: -1000, highHz: -300, nr: { enabled: true, strength: 0.5 } });
    decwin.attach(narrow, 'packet');
    expect(set(narrow)).toMatchObject({ mode: Mode.LSB, lowHz: -3300, highHz: -100, nr: { enabled: false } });
  });
  it('as the last one was left; the first transmits, those after it only once chosen', () => {
    const who = () => Object.entries(st().decoders).filter(([, s]) => s.kind === 'packet' && s.tx).map(([id]) => Number(id));
    const a = rx(14.105e6);
    decwin.attach(a, 'packet');
    decwin.setPacket(a, { modem: 'bpsk300', hz: 1500 });
    const b = rx(14.105e6);
    decwin.attach(b, 'packet');
    expect(opts(b)).toEqual({ ...K.PACKET_DEFAULT, modem: 'bpsk300', hz: 1500 });
    expect(who()).toEqual([a]);
    // (each with a modem of its own)
    decwin.setPacketModem(b, 'afsk1200');
    expect([opts(a).modem, opts(b).modem]).toEqual(['bpsk300', 'afsk1200']);
    decwin.setPacketTx(b, true);
    expect(who()).toEqual([b]);
    // (its settings changed: still it; started again: still it)
    decwin.setPacket(b, { level: -3 });
    decwin.attach(b, 'packet');
    expect(who()).toEqual([b]);
    // It goes: no other in its place, nor one that's opened since, as that would move the transmitter unasked.
    decwin.detach(b);
    expect(who()).toEqual([]);
    const c = rx(14.105e6);
    decwin.attach(c, 'packet');
    expect(who()).toEqual([]);
    decwin.setPacketTx(c, true);
    decwin.setPacketTx(c, false);
    expect(who()).toEqual([]);
    // The last ones gone: the first again.
    decwin.detach(a);
    decwin.detach(c);
    decwin.attach(a, 'packet');
    expect(who()).toEqual([a]);
  });
  it('kept with its receiver; coming back beside one that transmits, it doesn’t', () => {
    const s = D.clean({ kind: 'packet', opts: {}, tx: true })!;
    expect(s).toMatchObject({ kind: 'packet', tx: true });
    expect(D.clean({ kind: 'packet', opts: {} })).not.toHaveProperty('tx');
    expect(D.besides(s, {})).toBe(s);
    expect(D.besides(s, { 4: s })).not.toHaveProperty('tx');
  });
});

describe('its modem', () => {
  it('a setup for HF: the modem and its corrections, the frequency, sideband and centre as they were', () => {
    const a = rx(14.09e6);
    decwin.attach(a, 'packet');
    decwin.fixPacket(a);
    decwin.setPacket(a, { hz: 1500, level: -3 });
    set(a);
    decwin.setPacketSetup(a, 'bpsk300');
    expect(opts(a)).toEqual({ ...K.PACKET_DEFAULT, modem: 'bpsk300', hz: 1500, level: -3, il2p: 'both', il2pCrc: true });
    expect(set(a)).toBeUndefined();
    decwin.setPacketSetup(a, 'std');
    expect(opts(a)).toEqual({ ...K.PACKET_DEFAULT, hz: 1500, level: -3 });
    // Off FM, whichever it is; no such setup: nothing.
    decwin.setPacketModem(a, 'ruh9600');
    expect(set(a)?.mode).toBe(Mode.FM);
    decwin.setPacketSetup(a, 'nothing');
    expect(opts(a).modem).toBe('ruh9600');
    decwin.setPacketSetup(a, 'qpsk2400');
    expect(set(a)).toMatchObject({ mode: Mode.USB, lowHz: 100, highHz: 3300 });
    expect(opts(a).modem).toBe('v26a2400');
  });
  it('a G3RUH one: FM, a wide filter, 48 kHz audio; back to an HF one: SSB and 12 kHz', () => {
    const a = rx(29.25e6);
    decwin.attach(a, 'packet');
    sent = [];
    decwin.setPacketModem(a, 'ruh9600');
    expect(asked()).toEqual([[Codec.PCM_S16LE, 48000]]);
    expect(set(a)).toMatchObject({ mode: Mode.FM, lowHz: -10000, highHz: 10000 });
    expect(decwin.packetNeeds(a)).toBe('');
    sent = [];
    decwin.setPacketModem(a, 'afsk300');
    expect(asked()).toEqual([[Codec.PCM_S16LE, 12000]]);
    expect(set(a)).toMatchObject({ mode: Mode.USB, lowHz: 100, highHz: 3300 });
  });
  it('wider: the filter, on the sideband chosen, though another is used there', () => {
    const a = rx(14.105e6, { mode: Mode.LSB, lowHz: -2800, highHz: -100 });
    decwin.attach(a, 'packet');
    sent = [];
    const r = st().receivers[a]!;
    useStore.setState({ receivers: { ...st().receivers, [a]: { ...r, params: { ...r.params!, mode: Mode.USB, lowHz: 100, highHz: 2800 } } } });
    decwin.setPacketModem(a, 'qpsk4800');
    expect(set(a)).toMatchObject({ mode: Mode.USB, lowHz: 100 });
  });
  it('AFSK 1200 is used on FM as on SSB: the receiver stays as it is', () => {
    const a = rx(29.25e6, { mode: Mode.FM, lowHz: -6000, highHz: 6000 });
    decwin.attach(a, 'packet');
    decwin.setPacketModem(a, 'afsk1200');
    expect(set(a)).toBeUndefined();
    expect(opts(a).modem).toBe('afsk1200');
  });
  it('what’s wrong with the receiver is known, and what can’t be put right', () => {
    const a = rx(29.25e6, { mode: Mode.AM, lowHz: -5000, highHz: 5000 });
    decwin.attach(a, 'packet');
    expect(decwin.packetNeeds(a)).toBe('mode');
    decwin.setPacketModem(a, 'ruh9600');
    expect(decwin.packetNeeds(a)).toBe('mode');
    set(a);
    expect(decwin.packetNeeds(a)).toBe('');
    const b = rx(29.25e6, { mode: Mode.FM, lowHz: -6000, highHz: 6000 });
    useStore.setState({ decoders: { ...st().decoders, [b]: { ...(st().decoders[a] as PacketSpec) } } });
    expect(decwin.packetNeeds(b)).toBe('width');
    // (a box that demodulates for itself)
    const k = rx(14.1e6, {}, { kiwi: { demod: KiwiDemod.BOX } });
    useStore.setState({ decoders: { ...st().decoders, [k]: { ...(st().decoders[a] as PacketSpec) } } });
    expect(decwin.packetNeeds(k)).toBe('cant');
    // (a centre outside the filter)
    const c = rx(14.1e6, { lowHz: 100, highHz: 1800 });
    useStore.setState({ decoders: { ...st().decoders, [c]: { kind: 'packet', opts: { ...K.PACKET_DEFAULT, hz: 2500 }, lossless: true } } });
    expect(decwin.packetNeeds(c)).toBe('width');
  });
});
