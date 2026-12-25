// AX.25 packet between this page and the server (control.proto's "AX.25 packet and its KISS TNC", on /ws/rx): each
// modem of the packet decoder that transmits (one a radio, and the KISS TNC's: decwin.ts's setPacketTx), what it hears,
// whether its channel is in use, and its own frames to send; what becomes of every frame on its way out (the page's and
// the programs'); the radio's KISS TNC. The server waits for a clear channel, makes the signal and keys;
// decoders/packet.ts is the decoder's side.

import type { KissStatus, KissTiming, PacketTx } from '../wire/gen/control_pb';
import { PacketTx_State as Tx } from '../wire/gen/control_pb';

export { Tx as PacketTxState };

type Send = (m: unknown) => number;
let send: Send | null = null;
const links = new Set<() => void>();
const listeners = new Map<number, (t: PacketTx) => void>();

/** The radio packet has: the session's, while this browser may use it (null: none, and nothing said to the server). A
 * decoder may be there before it, on a receiver that needs no radio; and the server forgets the modems with each. */
export const radioOf = (s: { connected: boolean; access: string; bound: number | null }): number | null => (s.connected && s.access === 'full' ? s.bound : null);

/** The page's connection (null: none). */
export function attach(s: Send | null): void {
  send = s;
  for (const f of [...links]) f();
}
export const linked = (): boolean => !!send;
/** The connection came or went: a decoder tells its modem again. */
export function onLink(f: () => void): () => void {
  links.add(f);
  return () => void links.delete(f);
}

/** Whose modem the server has: the decoder's name ('': none's) and, if it's this page's, its receiver. */
export interface Holder {
  modem: string;
  receiverId: number | null;
}
let holder: Holder = { modem: '', receiverId: null };
const holders = new Set<() => void>();
export function onHolder(f: () => void): () => void {
  holders.add(f);
  return () => void holders.delete(f);
}
/** The server's word on it, with each of its TNC's states. */
export function held(h: Holder): void {
  holder = { modem: h.modem, receiverId: h.receiverId };
  for (const f of [...holders]) f();
}
export const heldBy = (): Holder => holder;
/** It's another page's decoder that transmits: its name (null: it isn't). */
export const elsewhere = (h: Holder | null | undefined): string | null => (h && h.modem && h.receiverId === null ? h.modem : null);

/** A receiver's modem as it stands (the server's PacketModem, less the receiver). */
export interface Modem {
  modem: string;
  audioHz: number;
  dialMhz: bigint;
  emission: number;
  levelDb: number;
  txdelayMs: number;
  txtailMs: number;
  slottimeMs: number;
  persist: number;
  fx25: number;
  il2p: number;
  il2pCrc: boolean;
  ardopMode: number;
  hiToneDb: number;
  source: string;
  /** Its band's, where the transmitter is set for another. */
  drive4?: number;
  driveDb?: number;
}
/** The modem that transmits (null: it no longer does); `take`: chosen just now, so from another page's if need be. */
export function modem(rx: number, m: Modem | null, take = false): void {
  send?.({ case: 'packetModem', value: { receiverId: rx, on: !!m, ...m, ...(take ? { take } : {}) } });
}

export function heard(rx: number, frames: { hex: string; how: string; utcMs: number }[]): void {
  if (frames.length) send?.({ case: 'packetHeard', value: { receiverId: rx, frames: frames.map((f) => ({ data: toBytes(f.hex), how: f.how, utcNs: BigInt(Math.round(f.utcMs)) * 1_000_000n })) } });
}

export function busy(rx: number, on: boolean): void {
  send?.({ case: 'packetBusy', value: { receiverId: rx, busy: on } });
}

let ids = 0;
/** A frame of the page's own: its number, or null (not connected). */
export function transmit(rx: number, hex: string): number | null {
  if (!send) return null;
  send({ case: 'packetSend', value: { receiverId: rx, id: ++ids, frame: toBytes(hex) } });
  return ids;
}

/** What waits is dropped, what's on the air stopped. */
export function cancel(rx: number): void {
  send?.({ case: 'packetCancel', value: { receiverId: rx } });
}

/** What becomes of the frames sent by `rx`'s modem. */
export function listen(rx: number, f: (t: PacketTx) => void): () => void {
  listeners.set(rx, f);
  return () => {
    if (listeners.get(rx) === f) listeners.delete(rx);
  };
}
export function received(t: PacketTx): void {
  listeners.get(t.receiverId)?.(t);
}

/** The radio's KISS TNC, as the page keeps it. */
export interface Kiss extends Holder {
  available: boolean;
  on: boolean;
  listening: boolean;
  address: string;
  programs: number;
  error: string;
  clients: string[];
  transmit: boolean;
  /** What programs have set, in place of the decoder's own (null: nothing). */
  timing: KissTiming | null;
}
export const kissOf = (k: KissStatus): Kiss => ({
  available: k.available,
  on: k.on,
  listening: k.listening,
  address: k.address,
  programs: k.programs,
  error: k.error,
  clients: [...k.clients],
  transmit: k.transmit,
  modem: k.modem,
  receiverId: k.receiverId ?? null,
  timing: k.timing ?? null,
});

/** What programs have set, in words ('': nothing). */
export function setByPrograms(t: KissTiming | null): string {
  if (!t) return '';
  return [
    t.txdelayMs !== undefined && `TXDELAY ${t.txdelayMs} ms`,
    t.txtailMs !== undefined && `TXTAIL ${t.txtailMs} ms`,
    t.slottimeMs !== undefined && `slot time ${t.slottimeMs} ms`,
    t.persist !== undefined && `persistence ${t.persist}`,
    t.fullDuplex && 'full duplex (it doesn’t wait for a clear channel)',
  ]
    .filter(Boolean)
    .join(', ');
}

export const toHex = (b: Uint8Array): string => Array.from(b, (x) => x.toString(16).padStart(2, '0')).join('');
export const toBytes = (hex: string): Uint8Array => Uint8Array.from(hex.match(/../g) ?? [], (x) => parseInt(x, 16));

/** What an I or UI frame's text is, by its PID ('' for plain text). */
export const pidName = (pid: number | null): string =>
  pid === null || pid === 0xf0 ? '' : ({ 0x01: 'ROSE', 0x06: 'TCP/IP', 0x07: 'TCP/IP', 0x08: 'part', 0xc3: 'TEXNET', 0xcc: 'IP', 0xcd: 'ARP', 0xce: 'FlexNet', 0xcf: 'NET/ROM' }[pid] ?? `PID ${pid.toString(16).toUpperCase().padStart(2, '0')}`);

/** A frame's text for one line: control characters out of it (a line's end: a space), nothing else touched. */
// eslint-disable-next-line no-control-regex
export const oneLine = (s: string): string => s.replace(/[\r\n\t]+/g, ' ').replace(/[\x00-\x1f\x7f-\x9f]/g, '·').trim();

/** A frame's bytes for reading: 16 a row, where each row starts, the hex, and the characters (an address's shifted
 * ones read as they are). */
export function hexRows(hex: string): string[] {
  const b = toBytes(hex);
  const out: string[] = [];
  for (let i = 0; i < b.length; i += 16) {
    const row = [...b.subarray(i, i + 16)];
    const h = row.map((x) => x.toString(16).padStart(2, '0').toUpperCase()).join(' ');
    out.push(`${i.toString(16).padStart(3, '0').toUpperCase()}  ${h.padEnd(47)}  ${row.map((x) => (x > 31 && x < 127 ? String.fromCharCode(x) : '·')).join('')}`);
  }
  return out;
}

/** How a frame was got, of the receiver's report ("--+][IL2P 1700][Q95-3"), in a word for its row ('': plainly, as
 * AX.25), and in full. */
export function howTag(how: string): { tag: string; title: string } {
  const right = (n: number) => (n ? `: ${n} byte${n === 1 ? '' : 's'} put right` : '');
  if (how.includes('FX25')) return { tag: 'FX.25', title: 'Read with FX.25’s error correction' };
  if (how.includes('IL2P')) {
    const n = Number(/-(\d+)$/.exec(how)?.[1] ?? 0);
    if (how.includes('BADCRC')) return { tag: 'bad CRC', title: `Sent as IL2P${right(n)}, but its CRC is wrong: the frame may be too` };
    return { tag: n ? `IL2P ${n}` : 'IL2P', title: `Sent as IL2P${right(n)}` };
  }
  if (how.includes('MPSK')) {
    const n = Number(/Err: (\d+)/.exec(how)?.[1] ?? 0);
    return { tag: n ? `FEC ${n}` : '', title: `With the modem’s own error correction${right(n)}` };
  }
  if (how.includes('ARDOP')) return { tag: '', title: 'Sent in ARDOP’s packet frames' };
  if (how.includes('MEM')) return { tag: 'repaired', title: 'Put together from repeats of the same frame, each damaged' };
  if (how.includes('SINGLE') || how.includes('$][RUH')) return { tag: 'repaired', title: 'A doubtful bit turned over made it right (Bit recovery)' };
  return { tag: '', title: 'AX.25, without error correction' };
}
