// The packet receivers' worker (packetworker.ts; textpool.ts): their WebAssembly, from public/packet/.

import type { PacketOpts } from './packetopts';
import { packetRate } from './packetopts';
import { TextPool } from './textpool';

/** A frame's header in parts and its text, as the module reads them. */
export interface Parts {
  from: string;
  to: string;
  /** Its digipeaters; "WIDE1-1*": it has repeated it. */
  via: string[];
  /** "UI", "I S3 R4 P", "RR R3 F": the type first. */
  type: string;
  /** What the text of an I or UI frame is (0xF0: plain). */
  pid: number | null;
  info: string;
}

/** A frame in words: its parts (null: no header that makes sense), and the monitor's line. */
export interface Told {
  parts: Parts | null;
  text: string;
}

export interface HeardFrame extends Told {
  /** The AX.25 frame, without its FCS. */
  hex: string;
  /** How it was got ("FX.25", which of the receivers…). */
  how: string;
  /** When it ended, UTC ms. */
  utcMs: number;
}

export type FromPacket =
  | { type: 'frames'; key: string; gen: number; frames: HeardFrame[] }
  /** Four times a second of audio, and at each change of `busy`: whether the channel is in use; where a PSK modem's
   * symbols fall (phase in radians, size), two numbers a point. */
  | { type: 'status'; key: string; gen: number; busy: boolean; points: Float32Array }
  | ({ type: 'found'; key: string; req: number; hex?: string; error?: string } & Partial<Told>);

const pool = new TextPool<PacketOpts, FromPacket>('packet', 'packet', () => new Worker(new URL('./packetworker.ts', import.meta.url), { type: 'module', name: 'packet-receiver' }));

export const { poolState, onPoolState, close } = pool;
export const open = (key: string, opts: PacketOpts, fn: (m: FromPacket) => void): void => pool.open(key, packetRate(opts.modem), opts, fn);

/** New settings: those that change what's received start the receiver afresh (its reading `gen`). */
export const set = (key: string, opts: PacketOpts, gen: number): void => pool.setOpts(key, opts, { gen });

/** Samples at the modem's rate, the first of them at `utcMs`; another `gen`: another frequency, all forgotten. */
export const audio = (key: string, gen: number, x: Float32Array, utcMs: number): void => pool.audio(key, gen, x, { utcMs });

/** A UI frame made: its bytes and what it says, or why it can't be. */
export async function ui(key: string, from: string, to: string, via: string, text: string): Promise<({ hex: string } & Told) | { error: string }> {
  const a = await pool.ask(key, { type: 'ui', ask: [from, to, via, text].join('\n') });
  if (a?.type !== 'found') return { error: 'the packet receiver isn’t ready' };
  return a.hex ? { hex: a.hex, parts: a.parts ?? null, text: a.text ?? '' } : { error: a.error || 'the frame couldn’t be made' };
}

/** A frame (hex) in words. */
export async function describe(key: string, hex: string): Promise<Told | null> {
  const a = await pool.ask(key, { type: 'describe', hex });
  return a?.type === 'found' ? { parts: a.parts ?? null, text: a.text ?? '' } : null;
}
