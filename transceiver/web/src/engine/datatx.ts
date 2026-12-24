// Data transmissions by the server's encoders (plans/transceiver-decoders.md section 4): this page asks, the server
// makes the signal and keys at the time. The decoders' TX (FT8, FT4) goes through here; the Transmit panel carries
// the messages on /ws/tx and passes on what the server says.

import type { DataTxChecked, DataTxState, EncoderInfo } from '../wire/gen/control_pb';
import { DataTxState_State as St } from '../wire/gen/control_pb';

export { St as DataState };

/** What a transmission asks for (the server's DataTx, less the id). */
export interface DataTxAsk {
  encoder: string;
  /** The carrier (USB dial), Hz. */
  dialHz: number;
  receiverId: number;
  /** Where in the passband (FT: the lowest tone), Hz. */
  audioHz: number;
  /** The slot's start, UTC ms (slotted); omitted: now (part way into the current slot). */
  slotMs?: number;
  text: string;
  /** ≤ 0 dB, from the transmitter's drive. */
  levelDb?: number;
  /** "FT8 on B": shown on every page while it's on the air. */
  source: string;
  /** A queued one (this page's id) this replaces. */
  replace?: number;
  /** The encoder's options (EncoderInfo.options: RTTY's baud, shift, reverse; SSTV's mode, call, lsb). */
  options?: Record<string, string>;
  /** SSTV: the picture file. */
  image?: Uint8Array;
  /** JTTY: the text ends its message (the end-of-message flag on its last frame). */
  final?: boolean;
}

type Send = (m: unknown) => number;

let send: Send | null = null;
let encoders: EncoderInfo[] = [];
let nextId = 1;
const listeners = new Map<number, (s: DataTxState) => void>();
const checks = new Map<number, (c: DataTxChecked) => void>();
const changes = new Set<() => void>();

/** The Transmit panel's socket (null: none, nothing can be sent). */
export function attach(s: Send | null): void {
  send = s;
  if (!s) {
    // (the socket went: the server stopped whatever was on the air; nothing more will be heard of them)
    for (const [id, f] of listeners) f({ id, state: St.CANCELLED, sent: '', sentChars: 0, pending: 0, reason: 'the connection to the server went' } as DataTxState);
    listeners.clear();
    for (const f of checks.values()) f({ id: 0, ok: false, sent: '', kind: '', error: 'not connected' } as DataTxChecked);
    checks.clear();
  }
}

/** The server's encoders (from its status). */
export function setEncoders(e: EncoderInfo[]): void {
  if (e.length === encoders.length && e.every((x, i) => x.id === encoders[i]!.id)) return;
  encoders = e;
  for (const f of changes) f();
}

export function encoderInfo(id: string): EncoderInfo | undefined {
  return encoders.find((e) => e.id === id);
}

/** Whether this page can send data transmissions now. */
export function ready(): boolean {
  return !!send && encoders.length > 0;
}

export function onChange(f: () => void): () => void {
  changes.add(f);
  return () => changes.delete(f);
}

/** How far the transmitter is cutting the peaks of what's on the air, dB (0: not at all): its ALC, a clipper, a
 * compressor. FT8 and RTTY don't mind; PSK's amplitude moves, and must go out as it was made. */
let limiting = 0;
const drives = new Set<() => void>();
export function setDrive(s: { keyed: boolean; alcDb: number; clipDb: number; compressorDb: number }): void {
  const db = s.keyed ? Math.max(0, -s.alcDb, s.clipDb, -s.compressorDb) : 0;
  const now = Number.isFinite(db) ? Math.round(db * 10) / 10 : 0;
  if (now === limiting) return;
  limiting = now;
  for (const f of drives) f();
}
export const limitingDb = (): number => limiting;
export function onDrive(f: () => void): () => void {
  drives.add(f);
  return () => void drives.delete(f);
}

/** From the server: one of this page's transmissions changed. */
export function received(s: DataTxState): void {
  const f = listeners.get(s.id);
  if (!f) return;
  const finished = s.state === St.DONE || s.state === St.CANCELLED || s.state === St.REFUSED || s.state === St.FAILED;
  if (finished) listeners.delete(s.id);
  f(s);
}

export function receivedCheck(c: DataTxChecked): void {
  const f = checks.get(c.id);
  if (f) {
    checks.delete(c.id);
    f(c);
  }
}

/** Ask for a transmission: its id, or null (not connected). `on` hears every change until it's over. */
export function start(a: DataTxAsk, on: (s: DataTxState) => void): number | null {
  if (!send) return null;
  const id = nextId++;
  listeners.set(id, on);
  send({
    case: 'dataTx',
    value: {
      id,
      encoder: a.encoder,
      dialMhz: BigInt(Math.round(a.dialHz * 1000)),
      receiverId: a.receiverId,
      audioHz: a.audioHz,
      when: a.slotMs === undefined ? { case: 'now', value: true } : { case: 'slotUtcNs', value: BigInt(Math.round(a.slotMs)) * 1_000_000n },
      text: a.text,
      levelDb: Math.min(0, a.levelDb ?? 0),
      source: a.source,
      replace: a.replace ?? 0,
      options: a.options ?? {},
      image: a.image ?? new Uint8Array(),
      final: a.final ?? false,
    },
  });
  return id;
}

/** A new message (or audio frequency) for one in hand, at the same time. */
export function update(id: number, change: { text?: string; audioHz?: number }): void {
  send?.({ case: 'dataTxUpdate', value: { id, text: change.text ?? '', audioHz: change.audioHz ?? 0 } });
}

/** A streamed one (RTTY, JTTY): more text to send, and/or the end (what's queued goes, then it's over). JTTY: `final`
 * ends its message; `audioHz` (not 0) is the Tx frequency for what's appended from now on. */
export function append(id: number, text: string, end = false, final = false, audioHz = 0): void {
  send?.({ case: 'dataTxUpdate', value: { id, append: text, end, text: '', audioHz, final } });
}

/** Stop one (0: every one of this page's): dropped if queued; `now` stops it on the air too. */
export function cancel(id: number, now: boolean): void {
  send?.({ case: 'dataTxCancel', value: { id, now } });
}

/** What `text` would go out as (no transmission, nothing learnt); `options` the encoder's (JTTY's profile). */
export function check(encoder: string, text: string, options: Record<string, string> = {}): Promise<DataTxChecked> {
  if (!send) return Promise.resolve({ id: 0, ok: false, sent: '', kind: '', error: 'not connected' } as DataTxChecked);
  const id = nextId++;
  return new Promise((resolve) => {
    checks.set(id, resolve);
    send!({ case: 'dataTxCheck', value: { id, encoder, text, options } });
  });
}
