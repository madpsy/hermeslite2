import { describe, expect, it } from 'vitest';
import * as K from './packetopts';
import * as D from './spec';
import * as kept from '../kept';
import { create } from '@bufbuild/protobuf';
import { ReceiverParamsSchema } from '../../wire/gen/control_pb';

describe('packet’s settings', () => {
  it('begin as the TNC’s always have', () => {
    expect(K.PACKET_DEFAULT).toEqual({ modem: 'afsk300', hz: 1700, pairs: 0, pairHz: 30, emphasis: 'none', bitRecovery: false, fx25: 'receive', il2p: 'off', il2pCrc: false, il2pKeep: false, dcd: 40, txdelay: 250, txtail: 50, slottime: 100, persist: 128, ardopMode: 0, hiTone: 0, level: 0 });
    expect(D.specFor('packet')).toEqual({ kind: 'packet', opts: K.PACKET_DEFAULT, lossless: true });
    expect(D.label(D.specFor('packet'))).toBe('Packet');
  });
  it('are checked as they’re loaded, each on its own', () => {
    expect(D.clean({ kind: 'packet' })).toEqual(D.specFor('packet'));
    expect(K.cleanPacket(null)).toEqual(K.PACKET_DEFAULT);
    expect(K.cleanPacket({ modem: 'afsk9', hz: 'x', pairs: Infinity, pairHz: NaN, emphasis: 6, bitRecovery: 1, fx25: 'on', il2p: null, il2pCrc: 'yes', dcd: {}, port: '1' })).toEqual(K.PACKET_DEFAULT);
    // (out of range: to its edge; not whole: rounded)
    expect(K.cleanPacket({ hz: 9999, pairs: 99, dcd: 0, persist: 0, ardopMode: 40, level: 6, slottime: 0, txdelay: 250.4 })).toMatchObject({ hz: 3300, pairs: 8, dcd: 1, persist: 1, ardopMode: 12, level: 0, slottime: 10, txdelay: 250 });
    for (const m of K.PACKET_MODEMS) expect(K.cleanPacket({ modem: m.id }).modem).toBe(m.id);
  });
  it('come back whole with the station kept', () => {
    const opts: K.PacketOpts = { modem: 'bpsk300', hz: 2150, pairs: 2, pairHz: 50, emphasis: 'all', bitRecovery: true, fx25: 'both', il2p: 'only', il2pCrc: true, il2pKeep: true, dcd: 60, txdelay: 400, txtail: 20, slottime: 200, persist: 63, ardopMode: 4, hiTone: 3, level: -6 };
    for (const [k, v] of Object.entries(opts)) expect(v, k).not.toEqual(K.PACKET_DEFAULT[k as keyof K.PacketOpts]);
    const spec: D.PacketSpec = { kind: 'packet', opts, lossless: false, shown: true, win: { x: 1, y: 2, w: 600, h: 500 }, muted: true };
    const mem = new Map<string, string>();
    const s = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, v), removeItem: (k: string) => void mem.delete(k) } as unknown as Storage;
    const snap = kept.snapshot({ receivers: { 4: { params: create(ReceiverParamsSchema, { freqMhz: 14_105_000_000n, mode: 1, lowHz: -3300, highHz: -100 }) } }, mix: {}, locked: {}, selectedRx: 4, txRx: null, track: null, rxGain: null, decoders: { 4: spec }, transcribe: {} } as never, 1);
    kept.save(s as never, 'r', snap);
    expect(kept.load(s as never, 'r')!.receivers[0]!.decoder).toEqual(spec);
  });
  it('the audio: 12 kHz, but 48 kHz PCM always for the G3RUH modems', () => {
    const at = (modem: K.PacketModemId, lossless = true): D.PacketSpec => ({ kind: 'packet', opts: { ...K.PACKET_DEFAULT, modem }, lossless });
    expect(D.codecFor('opus', at('afsk300'))).toBe('pcm12');
    expect(D.codecFor('opus', at('afsk300', false))).toBe('opus');
    expect(D.codecFor('pcm24', at('afsk300'))).toBe('pcm24');
    for (const global of ['opus', 'pcm12', 'pcm24', 'pcm48']) expect(D.codecFor(global, at('ruh9600', false)), global).toBe('pcm48');
  });
});

describe('the modems', () => {
  it('are numbered as the receiver numbers them', () => {
    expect(K.PACKET_MODEMS.length).toBe(20);
    expect(K.packetNumber('afsk300')).toBe(0);
    expect(K.packetNumber('mpsk400')).toBe(11);
    expect(K.packetNumber('ardop')).toBe(15);
    expect(K.packetNumber('ruh9600')).toBe(19);
  });
  it('one that wouldn’t fit where the last was goes to the middle', () => {
    const o = { ...K.PACKET_DEFAULT, hz: 850 };
    expect(K.withModem(o, 'bpsk300').hz).toBe(850);
    expect(K.withModem(o, 'afsk1200').hz).toBe(1700);
    expect(K.withModem(o, 'ruh9600').hz).toBe(850);
    // (every modem fits in the middle)
    for (const m of K.PACKET_MODEMS) {
      const s = K.packetSpan(K.withModem(o, m.id));
      if (s) expect(s[0] >= 100 && s[1] <= 3400, m.id).toBe(true);
      else expect(m.on).toBe('fm');
    }
  });
  it('ARDOP packet is as wide as its header, or its data', () => {
    const at = (ardopMode: number) => K.packetSpan({ ...K.PACKET_DEFAULT, modem: 'ardop', ardopMode });
    expect(at(0)).toEqual([1250, 1750]);
    expect(at(12)).toEqual([250, 2750]);
  });
  it('FX.25 and IL2P only where the modem has them', () => {
    expect(['afsk1200', 'bpsk300', 'ruh9600', 'qpsk2400', 'mpsk400', '8psk900', 'ardop'].map((m) => K.packetFx25(m as K.PacketModemId))).toEqual([true, true, true, false, false, false, false]);
    // ARDOP packet is about 1500 Hz whatever the centre is set to, which the next modem has again
    const o = { ...K.PACKET_DEFAULT, hz: 850 };
    expect([K.packetMid(o), K.packetMid(K.withModem(o, 'ardop')), K.packetSpan(K.withModem(o, 'ardop')), K.packetMid(K.withModem(K.withModem(o, 'ardop'), 'afsk300'))]).toEqual([850, 1500, [1250, 1750], 850]);
    expect(K.PACKET_MODEMS.filter((m) => !K.packetIl2p(m.id)).map((m) => m.id)).toEqual(['mpsk400', 'ardop']);
  });
});

describe('the setups for HF', () => {
  it('each a modem and corrections it has, known again when set', () => {
    for (const x of K.PACKET_SETUPS) {
      const o = K.withModem({ ...K.PACKET_DEFAULT, ...x.set }, x.set.modem);
      expect(K.cleanPacket(o)).toEqual(o);
      expect(K.onPacketSetup(o)).toBe(x);
      expect(K.packetFm(o.modem)).toBe(false);
      expect(x.set.il2p === 'off' || K.packetIl2p(o.modem)).toBe(true);
      expect(K.onPacketSetup({ ...o, level: -3, hz: 1500, txdelay: 400 })).toBe(x);
      expect(K.onPacketSetup({ ...o, il2p: 'only' })).toBeNull();
    }
    expect(K.onPacketSetup(K.PACKET_DEFAULT)?.id).toBe('std');
    expect(K.onPacketSetup({ ...K.PACKET_DEFAULT, il2pCrc: true })?.id).toBe('std');
    expect(K.onPacketSetup({ ...K.PACKET_DEFAULT, il2p: 'both' })).toBeNull();
    expect(K.onPacketSetup({ ...K.PACKET_DEFAULT, modem: 'ruh9600' })).toBeNull();
    // (Europe's dial is one of them)
    expect(K.onPacketSetup({ ...K.PACKET_DEFAULT, ...K.PACKET_DIALS[1]!.set })?.id).toBe('afsk300');
  });
});

describe('the dials', () => {
  it('put the signals where the networks are', () => {
    // (what a receiver hears: the dial, and the centre on its side)
    const rf = K.PACKET_DIALS.map((d) => Math.round(d.hz + (d.lsb ? -1 : 1) * d.set.hz));
    expect(rf).toEqual([3_592_100, 7_050_300, 7_102_300, 10_149_300, 14_103_300]);
    for (const d of K.PACKET_DIALS) {
      expect(K.cleanPacket({ ...K.PACKET_DEFAULT, ...d.set })).toEqual({ ...K.PACKET_DEFAULT, ...d.set });
      expect(K.onPacketDial(d.hz + 400)).toBe(d);
      expect(d.name).toMatch(new RegExp(`^${D.bandOf(d.hz).replace(' m', '')}\\b`));
    }
    expect(K.onPacketDial(14.074e6)).toBeNull();
  });
});
