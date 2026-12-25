import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { FromPacket } from './packetpool';

// (the pool: what it's told, and what it says)
const p = vi.hoisted(() => ({ on: null as null | ((m: unknown) => void), told: [] as unknown[][], state: { state: 'ready' } as { state: string; error?: string }, changed: null as null | (() => void), ui: null as unknown, words: null as unknown }));
vi.mock('./packetpool', () => ({
  open: (_: string, opts: unknown, on: (m: unknown) => void) => void ((p.on = on), p.told.push(['open', opts])),
  close: () => p.told.push(['close']),
  set: (_: string, opts: unknown, gen: number) => p.told.push(['set', opts, gen]),
  audio: (_: string, gen: number, x: Float32Array, utcMs: number) => p.told.push(['audio', gen, x.length, utcMs]),
  ui: async (_: string, ...a: string[]) => (p.told.push(['ui', ...a]), p.ui),
  describe: async () => p.words,
  poolState: () => p.state,
  onPoolState: (f: () => void) => ((p.changed = f), () => (p.changed = null)),
}));

import * as link from '../packet';
import { PacketTxState as Tx } from '../packet';
import type { PacketTx } from '../../wire/gen/control_pb';
import { FM, LISTEN_MS, MAX_LINES, PacketInstance, type PacketEnv, defaultTo } from './packet';
import { PACKET_DEFAULT, type PacketOpts } from './packetopts';
import type { PacketSpec } from './spec';

const spec = (o: Partial<PacketOpts> = {}): PacketSpec => ({ kind: 'packet', opts: { ...PACKET_DEFAULT, ...o }, lossless: true });
let dial: number;
let now: number;
let emission: number | null;
let keyed: boolean;
let audio: { rate: number; pcm: boolean } | null;
let call: string;
let tx: boolean;
let drive: { drive4: number; driveDb: number } | null;
const env: PacketEnv = { source: () => 'Packet on A', emission: () => emission, keyed: () => keyed, audio: () => audio, call: () => call, tx: () => tx, drive: () => drive };

/** The server: what it's sent, in order, and its word on a frame. */
type Sent = { case: string; value: Record<string, unknown> };
let sent: Sent[] = [];
const of = (c: string) => sent.filter((m) => m.case === c).map((m) => m.value);
const busy = () => of('packetBusy').map((v) => v.busy);
const server = (t: Partial<PacketTx>) => link.received({ receiverId: 1, id: 0, seq: 1, state: Tx.QUEUED, reason: '', frame: new Uint8Array(), utcNs: 0n, program: '', waiting: 0, ...t } as PacketTx);

const all: PacketInstance[] = [];
const make = (o: Partial<PacketOpts> = {}, rx = 1) => {
  const i = new PacketInstance(rx, spec(o), () => dial, env, () => now);
  all.push(i);
  return i;
};
/** `ms` of audio, in 20 ms blocks, as time passes. */
const play = (i: PacketInstance, ms: number) => {
  for (let k = 0; k < ms / 20; k++) {
    i.feed(new Float32Array(960), 1, now, false);
    now += 20;
  }
};
const say = (m: Record<string, unknown>) => p.on!({ key: 'k', gen: 0, ...m } as unknown as FromPacket);
const status = (b: boolean, gen = 0) => say({ type: 'status', gen, busy: b, points: new Float32Array(0) });
const frame = (hex: string, from = 'M0ABC', via: string[] = [], utcMs = now) => ({ hex, how: '+][AX25 1700', utcMs, text: `Fm ${from}`, parts: { from, to: 'CQ', via, type: 'UI', pid: 0xf0, info: 'hi' } });
const heard = (...f: object[]) => say({ type: 'frames', frames: f });

beforeEach(() => {
  vi.useFakeTimers();
  p.told = [];
  p.state = { state: 'ready' };
  p.ui = { hex: 'aabb', parts: null, text: '' };
  p.words = { parts: { from: 'M9ZZZ', to: 'CQ', via: [], type: 'UI', pid: 0xf0, info: 'mine' }, text: 'Fm M9ZZZ' };
  dial = 14.105e6;
  now = 1_000_000;
  emission = 1;
  keyed = false;
  audio = { rate: 12000, pcm: true };
  call = 'M9ZZZ-1';
  tx = true;
  drive = null;
  link.held({ modem: '', receiverId: null });
  sent = [];
  link.attach((m) => sent.push(m as Sent));
});
afterEach(() => {
  for (const i of all.splice(0)) i.stop();
  link.attach(null);
  vi.useRealTimers();
});

describe('the server is told of the modem', () => {
  it('at opening, whole; off at closing', () => {
    const i = make({ modem: 'bpsk300', hz: 2150, il2p: 'both', il2pCrc: true, fx25: 'both', level: -6, txdelay: 400, txtail: 20, slottime: 200, persist: 63, ardopMode: 4, hiTone: 3 });
    expect(of('packetModem')).toEqual([
      { receiverId: 1, on: true, modem: 'bpsk300', audioHz: 2150, dialMhz: 14_105_000_000n, emission: 1, levelDb: -6, txdelayMs: 400, txtailMs: 20, slottimeMs: 200, persist: 63, fx25: 2, il2p: 2, il2pCrc: true, ardopMode: 4, hiToneDb: 3, source: 'Packet on A' },
    ]);
    i.stop();
    expect(of('packetModem').at(-1)).toEqual({ receiverId: 1, on: false });
    const n = sent.length;
    play(i, 1000);
    vi.advanceTimersByTime(5000);
    i.stop();
    expect(sent.length).toBe(n);
    expect(p.told.at(-1)).toEqual(['close']);
  });

  it('at each change of the dial, the sideband or a setting, no more than four a second', () => {
    const i = make();
    play(i, 1000);
    expect(of('packetModem').length).toBe(1);
    for (let k = 0; k < 50; k++) {
      dial += 10;
      play(i, 20);
    }
    const n = of('packetModem').length;
    expect(n).toBeGreaterThan(3);
    expect(n).toBeLessThanOrEqual(6);
    play(i, 300);
    expect(of('packetModem').at(-1)!.dialMhz).toBe(BigInt(dial * 1000));
    emission = 0;
    play(i, 300);
    expect(of('packetModem').at(-1)!.emission).toBe(0);
    i.setSpec(spec({ level: -3 }));
    play(i, 300);
    expect(of('packetModem').at(-1)!.levelDb).toBe(-3);
  });

  it('again when the server no longer has it', () => {
    const i = make();
    link.held({ modem: 'Packet on A', receiverId: 1 });
    play(i, 1000);
    expect(of('packetModem').length).toBe(1);
    link.held({ modem: '', receiverId: null });
    play(i, 300);
    expect(of('packetModem').length).toBe(2);
    expect(of('packetModem')[1]).toEqual(of('packetModem')[0]);
  });

  it('only by the decoder that transmits: the others say nothing, and hear all the same', async () => {
    tx = false;
    const i = make();
    play(i, 1000);
    vi.advanceTimersByTime(3000);
    heard(frame('0102'));
    expect(sent).toEqual([]);
    expect(i.get().lines.length).toBe(1);
    expect(i.get().held).toBe('');
    expect(await i.send('CQ', '', 'x')).toBe('another decoder transmits');
    // Chosen: its modem, its channel, and from now on what it hears.
    tx = true;
    i.chosen();
    expect(sent.map((m) => m.case)).toEqual(['packetModem', 'packetBusy']);
    expect(of('packetModem')[0]).toMatchObject({ on: true, take: true });
    heard(frame('0103'));
    expect(of('packetHeard').length).toBe(1);
    // (chosen once: a change after it takes nothing from anyone)
    i.setSpec(spec({ level: -3 }));
    play(i, 300);
    expect(of('packetModem').at(-1)).not.toHaveProperty('take');
    // No longer: said once.
    tx = false;
    sent = [];
    play(i, 1000);
    expect(sent.map((m) => [m.case, m.value.on])).toEqual([['packetModem', false]]);
    i.stop();
    expect(sent.length).toBe(1);
  });

  it('while another page’s transmits: not until that one lets go, or this one is chosen', () => {
    link.held({ modem: 'Packet on B', receiverId: null });
    const i = make();
    play(i, 1000);
    heard(frame('0102'));
    expect(sent).toEqual([]);
    i.chosen();
    expect(of('packetModem')).toMatchObject([{ take: true }]);
    link.held({ modem: 'Packet on A', receiverId: 1 });
    // Taken back there.
    link.held({ modem: 'Packet on B', receiverId: null });
    sent = [];
    dial += 5000;
    play(i, 1000);
    expect(sent).toEqual([]);
    link.held({ modem: '', receiverId: null });
    play(i, 300);
    expect(of('packetModem').length).toBe(1);
    expect(of('packetModem')[0]).not.toHaveProperty('take');
  });

  it('with its band’s drive, where the transmitter is set for another', () => {
    drive = { drive4: 9, driveDb: -3.5 };
    const i = make();
    expect(of('packetModem')[0]).toMatchObject({ drive4: 9, driveDb: -3.5 });
    drive = null;
    play(i, 300);
    expect(of('packetModem').at(-1)).not.toHaveProperty('drive4');
  });

  it('again on a new connection', () => {
    make();
    link.attach(null);
    sent = [];
    link.attach((m) => sent.push(m as Sent));
    expect(sent.map((m) => m.case)).toEqual(['packetModem', 'packetBusy']);
  });
});

describe('the channel', () => {
  it('is in use till it has been listened to; then as the receiver says: at each change, and every second', () => {
    const i = make();
    expect(busy()).toEqual([true]);
    play(i, LISTEN_MS - 40);
    expect(busy()).toEqual([true]);
    play(i, 60);
    expect(busy()).toEqual([true, false]);
    expect(i.get()).toMatchObject({ busy: false, held: '' });
    status(true);
    expect(busy()).toEqual([true, false, true]);
    expect(i.get().busy).toBe(true);
    status(true);
    expect(busy().length).toBe(3);
    status(false);
    expect(busy()).toEqual([true, false, true, false]);
    // (three silent seconds are taken as in use: it's told inside each)
    sent = [];
    play(i, 10_000);
    expect(busy().length).toBeGreaterThanOrEqual(10);
    expect(busy().length).toBeLessThanOrEqual(11);
    expect(new Set(busy())).toEqual(new Set([false]));
  });

  it('is in use after a retune, till it’s listened to there; RIT’s few hertz are no retune', () => {
    const i = make();
    play(i, 1000);
    dial += 15;
    play(i, 20);
    expect(busy().at(-1)).toBe(false);
    dial += 1000;
    play(i, 20);
    expect(busy().at(-1)).toBe(true);
    expect(i.get().held).toBe('listening');
    // (what was heard at the old frequency, still on its way: nothing to do with this one)
    status(false, 0);
    heard(frame('0102'));
    expect(i.get().lines.length).toBe(0);
    play(i, LISTEN_MS);
    expect(busy().at(-1)).toBe(false);
    expect(p.told.filter((t) => t[0] === 'audio').at(-1)![1]).toBe(1);
  });

  it('is in use after a change of sideband too', () => {
    const i = make();
    play(i, 1000);
    status(false);
    emission = 0;
    play(i, 20);
    expect([busy().at(-1), i.get().held]).toEqual([true, 'listening']);
    play(i, LISTEN_MS);
    expect(busy().at(-1)).toBe(false);
  });

  it('is in use while the radio transmits, and for a moment after', () => {
    const i = make();
    play(i, 1000);
    keyed = true;
    play(i, 40);
    expect(busy().at(-1)).toBe(true);
    expect(i.get().held).toBe('transmitting');
    play(i, 2000);
    keyed = false;
    play(i, LISTEN_MS - 40);
    expect(busy().at(-1)).toBe(true);
    play(i, 80);
    expect(busy().at(-1)).toBe(false);
  });

  it('is in use with no audio, and said so though nothing comes', () => {
    const i = make();
    play(i, 1000);
    sent = [];
    for (let k = 0; k < 4; k++) {
      now += 1000;
      vi.advanceTimersByTime(1000);
    }
    expect(busy()).toEqual([true, true, true, true]);
    expect(i.get().held).toBe('silent');
  });

  it('is in use in a mode packet isn’t sent in, and in SSB for a G3RUH modem', () => {
    emission = null;
    const i = make();
    play(i, 1000);
    expect([busy().at(-1), i.get().held]).toEqual([true, 'mode']);
    // (its modem still told: it's the one that transmits)
    expect(of('packetModem').at(-1)!.on).toBe(true);
    emission = 0;
    play(i, LISTEN_MS + 40);
    expect(busy().at(-1)).toBe(false);
    audio = { rate: 48000, pcm: true };
    i.setSpec(spec({ modem: 'ruh9600' }));
    play(i, 1000);
    expect([busy().at(-1), i.get().held]).toEqual([true, 'mode']);
    emission = FM;
    play(i, 1000);
    expect(busy().at(-1)).toBe(false);
  });
});

describe('the audio', () => {
  it('goes to the receiver at the modem’s rate; one it can’t read doesn’t, and it’s said', () => {
    const i = make();
    play(i, 20);
    expect(p.told.at(-1)).toEqual(['audio', 0, 240, 1_000_000]);
    i.setSpec(spec({ modem: 'ruh9600' }));
    expect(p.told.at(-1)).toMatchObject(['set', { modem: 'ruh9600' }, 1]);
    const n = p.told.length;
    play(i, 20);
    expect(p.told.length).toBe(n);
    expect(i.problem()).toContain('12 kHz');
    expect(i.get().held).toBe('audio');
    audio = { rate: 48000, pcm: false };
    expect(i.problem()).toContain('compressed');
    audio = { rate: 48000, pcm: true };
    play(i, 20);
    expect(p.told.at(-1)!.slice(0, 3)).toEqual(['audio', 1, 960]);
  });
  it('the TNC’s settings don’t disturb what’s being received', () => {
    const i = make();
    play(i, 1000);
    i.setSpec(spec({ txdelay: 500, level: -3 }));
    play(i, 40);
    expect(busy().at(-1)).toBe(false);
    expect(p.told.filter((t) => t[0] === 'audio').at(-1)![1]).toBe(0);
  });
});

describe('what’s heard', () => {
  it('is listed, told to the server, and its stations counted', () => {
    const i = make();
    heard(frame('0102', 'M0ABC', [], 5000), frame('0103', 'K1ABC-7', ['N1DIG*', 'WIDE2-1'], 6000));
    heard(frame('0104', 'M0ABC', ['WIDE1*'], 7000));
    expect(i.get().lines.map((l) => [l.atMs, l.freqHz, l.parts!.from])).toEqual([[5000, 14.105e6, 'M0ABC'], [6000, 14.105e6, 'K1ABC-7'], [7000, 14.105e6, 'M0ABC']]);
    expect(i.get().stations).toEqual([
      { call: 'M0ABC', count: 2, lastMs: 7000, direct: true },
      { call: 'K1ABC-7', count: 1, lastMs: 6000, direct: false },
      { call: 'N1DIG', count: 1, lastMs: 6000, direct: true },
    ]);
    expect(of('packetHeard')).toEqual([
      { receiverId: 1, frames: [{ data: Uint8Array.of(1, 2), how: '+][AX25 1700', utcNs: 5_000_000_000n }, { data: Uint8Array.of(1, 3), how: '+][AX25 1700', utcNs: 6_000_000_000n }] },
      { receiverId: 1, frames: [{ data: Uint8Array.of(1, 4), how: '+][AX25 1700', utcNs: 7_000_000_000n }] },
    ]);
    i.clear();
    expect(i.get()).toMatchObject({ lines: [], stations: [] });
  });
  it('is kept to a length', () => {
    const i = make();
    for (let k = 0; k < MAX_LINES + 20; k++) heard(frame('01'));
    expect(i.get().lines.length).toBe(MAX_LINES);
  });
  it('our own frames, heard back, aren’t: neither listed nor told; a digipeater’s copy is', () => {
    const i = make();
    server({ seq: 4, frame: Uint8Array.of(0xaa, 0xbb), waiting: 1 });
    heard(frame('aabb'));
    server({ seq: 4, state: Tx.ON_AIR });
    now += 5000;
    heard(frame('aabb'));
    server({ seq: 4, state: Tx.SENT });
    heard(frame('aabb'), frame('aabc'));
    expect(i.get().lines.map((l) => l.hex)).toEqual(['aabb', 'aabc']);
    expect(of('packetHeard').flatMap((v) => (v.frames as { data: Uint8Array }[]).map((f) => link.toHex(f.data)))).toEqual(['aabc']);
    // (long after, the same frame is someone else's: a beacon sent through another station)
    now += 31_000;
    heard(frame('aabb'));
    expect(i.get().lines.length).toBe(3);
  });
});

describe('what’s sent', () => {
  it('a text is made a frame from our call and sent; the settings just changed ahead of it', async () => {
    const i = make();
    i.setSpec(spec({ level: -4 }));
    expect(await i.send('CQ', 'WIDE1-1', 'hello')).toBeNull();
    expect(p.told.at(-1)).toEqual(['ui', 'M9ZZZ-1', 'CQ', 'WIDE1-1', 'hello']);
    const [m, s] = sent.slice(-2);
    expect(m).toMatchObject({ case: 'packetModem', value: { levelDb: -4 } });
    expect(s).toMatchObject({ case: 'packetSend', value: { receiverId: 1, frame: Uint8Array.of(0xaa, 0xbb) } });
    expect(s!.value.id).toBeGreaterThan(0);
  });
  it('or why it can’t be', async () => {
    const i = make();
    p.ui = { error: 'the text is too long' };
    expect(await i.send('CQ', '', 'x')).toBe('the text is too long');
    call = '';
    expect(await i.send('CQ', '', 'x')).toContain('callsign');
    call = 'M9ZZZ';
    p.ui = { hex: 'aabb', parts: null, text: '' };
    link.attach(null);
    expect(await i.send('CQ', '', 'x')).toContain('not connected');
    expect(of('packetSend')).toEqual([]);
  });
  it('its line goes from waiting to sent; a program’s too, with its name; the channel held meanwhile', async () => {
    const i = make();
    play(i, 1000);
    server({ seq: 7, id: 1, frame: Uint8Array.of(1), waiting: 1, utcNs: 2_000_000_000n });
    server({ seq: 8, frame: Uint8Array.of(2), program: '10.0.0.5:5123', waiting: 2 });
    await vi.advanceTimersByTimeAsync(0);
    expect(i.get()).toMatchObject({ waiting: 2, onAir: false });
    expect(i.get().lines).toMatchObject([
      { atMs: 2000, tx: { state: 'queued', program: '' }, parts: { from: 'M9ZZZ' } },
      { tx: { state: 'queued', program: '10.0.0.5:5123' } },
    ]);
    server({ seq: 7, id: 1, state: Tx.ON_AIR, waiting: 1, utcNs: 3_000_000_000n });
    expect(i.get()).toMatchObject({ onAir: true, held: 'transmitting', waiting: 1 });
    expect(busy().at(-1)).toBe(true);
    // (when it went, not when it was asked for)
    expect(i.get().lines[0]).toMatchObject({ atMs: 3000, tx: { state: 'on' } });
    server({ seq: 7, id: 1, state: Tx.SENT, waiting: 1 });
    expect(i.get()).toMatchObject({ onAir: false, held: 'listening' });
    server({ seq: 8, state: Tx.DROPPED, reason: 'cancelled', waiting: 0 });
    expect(i.get().lines.map((l) => [l.tx!.state, l.tx!.reason])).toEqual([['sent', ''], ['dropped', 'cancelled']]);
    // (one already told of as gone: no more lines)
    server({ seq: 7, id: 1, state: Tx.SENT });
    expect(i.get().lines.length).toBe(2);
  });
  it('one refused at once is listed too, with why; the last word on one already gone adds none', async () => {
    const i = make();
    server({ seq: 3, id: 1, state: Tx.DROPPED, reason: 'this radio is receive only', frame: Uint8Array.of(1, 2) });
    server({ seq: 4, state: Tx.DROPPED, reason: 'programs may not transmit (KISS transmit is off)', frame: Uint8Array.of(3), program: '10.0.0.5:5123' });
    server({ seq: 3, id: 1, state: Tx.DROPPED });
    await vi.advanceTimersByTimeAsync(0);
    expect(i.get().lines).toMatchObject([
      { hex: '0102', parts: { from: 'M9ZZZ' }, tx: { state: 'dropped', reason: 'this radio is receive only', program: '' } },
      { hex: '03', tx: { state: 'dropped', reason: expect.stringContaining('KISS transmit is off'), program: '10.0.0.5:5123' } },
    ]);
    // (never on the air: the same from another station is heard as any)
    heard(frame('0102'));
    expect(i.get().lines.length).toBe(3);
  });
  it('Halt; another receiver’s frames aren’t ours', () => {
    const i = make();
    i.halt();
    expect(of('packetCancel')).toEqual([{ receiverId: 1 }]);
    server({ receiverId: 2, seq: 1, frame: Uint8Array.of(1), waiting: 1 });
    expect(i.get().lines).toEqual([]);
  });
  it('the connection going ends what was on its way', () => {
    const i = make();
    server({ seq: 1, frame: Uint8Array.of(1), waiting: 1 });
    server({ seq: 1, state: Tx.ON_AIR, waiting: 1 });
    link.attach(null);
    expect(i.get()).toMatchObject({ waiting: 0, onAir: false });
    expect(i.get().lines[0]!.tx!.state).toBe('dropped');
  });
  it('Clear leaves what’s still to go', () => {
    const i = make();
    heard(frame('01'));
    server({ seq: 1, frame: Uint8Array.of(9), waiting: 1 });
    i.clear();
    expect(i.get().lines.map((l) => l.hex)).toEqual(['09']);
  });
});

describe('the rest', () => {
  it('the receiver’s module loading, failing', () => {
    p.state = { state: 'loading' };
    const i = make();
    play(i, 1000);
    expect([i.get().status, busy().at(-1)]).toEqual(['loading', true]);
    p.state = { state: 'ready' };
    p.changed!();
    expect(i.get().status).toBe('ready');
    p.state = { state: 'error', error: 'HTTP 404' };
    p.changed!();
    expect(i.get()).toMatchObject({ status: 'error', error: 'HTTP 404' });
    play(i, 100);
    expect(busy().at(-1)).toBe(true);
  });
  it('whom a frame goes to unless told', () => {
    expect([defaultTo(10.1476e6), defaultTo(14.105e6), defaultTo(144.8e6)]).toEqual(['APRS', 'CQ', 'CQ']);
  });
});
