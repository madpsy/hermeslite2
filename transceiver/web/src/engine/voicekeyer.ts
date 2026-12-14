// The voice keyer: recorded or imported messages (48 kHz mono, up to 30 s) played into the transmitter in place of
// the mic, through the same audio chain; once, or repeated with a gap to listen in. Kept in the saved session, on the
// server.

import * as B from './blobs';
import * as ticker from './ticker';

export const RATE = 48_000;
export const FRAME = 960;
export const MAX_S = 30;
export const SLOTS = 6;
/** Frames go this far ahead of real time (the server holds up to 200 ms): timer jitter never starves it. */
export const LEAD_MS = 60;

export interface Message {
  slot: number;
  name: string;
  pcm: Float32Array;
}

/** Silence off both ends (below `floorDb`, keeping 100 ms either side of the sound). */
export function trim(x: Float32Array, floorDb = -45): Float32Array {
  const th = 10 ** (floorDb / 20);
  let a = 0;
  while (a < x.length && Math.abs(x[a]!) < th) a++;
  let b = x.length;
  while (b > a && Math.abs(x[b - 1]!) < th) b--;
  if (a >= b) return new Float32Array(0);
  const pad = RATE / 10;
  return x.slice(Math.max(0, a - pad), Math.min(x.length, b + pad));
}

/** Scaled so the peak is `peakDb` (silence left as it is). */
export function normalise(x: Float32Array, peakDb = -6): Float32Array {
  let p = 0;
  for (const v of x) p = Math.max(p, Math.abs(v));
  if (p < 1e-6) return x;
  const g = 10 ** (peakDb / 20) / p;
  return x.map((v) => v * g);
}

/** The message in 20 ms frames (the last one padded with silence). */
export function frames(x: Float32Array): Float32Array[] {
  const out: Float32Array[] = [];
  for (let i = 0; i < x.length; i += FRAME) {
    const f = new Float32Array(FRAME);
    f.set(x.subarray(i, Math.min(x.length, i + FRAME)));
    out.push(f);
  }
  return out;
}

/** How many frames should have gone `elapsedMs` after the start (each sent LEAD_MS before it's due). */
export function due(elapsedMs: number, total: number): number {
  return Math.max(0, Math.min(total, Math.floor((elapsedMs + LEAD_MS) / 20) + 1));
}

/** When the last frame has played out at the server (its jitter and the lead allowed for), ms after the start. */
export function endMs(total: number): number {
  return total * 20 + 120;
}

export function fmtLen(x: Float32Array): string {
  return `${(x.length / RATE).toFixed(1)} s`;
}

/** Any audio the browser can decode, mixed to mono and resampled to 48 kHz, cut to 30 s, peak −6 dBFS. */
export async function decode(data: ArrayBuffer): Promise<Float32Array> {
  const probe = new OfflineAudioContext(1, 1, RATE);
  const buf = await probe.decodeAudioData(data);
  const len = Math.min(MAX_S * RATE, Math.ceil(buf.duration * RATE));
  const off = new OfflineAudioContext(1, len, RATE);
  const src = off.createBufferSource();
  src.buffer = buf;
  src.connect(off.destination);
  src.start();
  const out = await off.startRendering();
  return normalise(out.getChannelData(0).slice());
}

/** A message as a 16-bit WAV file (export). */
export function wav(x: Float32Array): Blob {
  const b = new ArrayBuffer(44 + x.length * 2);
  const dv = new DataView(b);
  const str = (o: number, s: string) => [...s].forEach((c, i) => dv.setUint8(o + i, c.charCodeAt(0)));
  str(0, 'RIFF');
  dv.setUint32(4, 36 + x.length * 2, true);
  str(8, 'WAVEfmt ');
  dv.setUint32(16, 16, true);
  dv.setUint16(20, 1, true);
  dv.setUint16(22, 1, true);
  dv.setUint32(24, RATE, true);
  dv.setUint32(28, RATE * 2, true);
  dv.setUint16(32, 2, true);
  dv.setUint16(34, 16, true);
  str(36, 'data');
  dv.setUint32(40, x.length * 2, true);
  x.forEach((v, i) => dv.setInt16(44 + 2 * i, Math.max(-32767, Math.min(32767, Math.round(v * 32767))), true));
  return new Blob([b], { type: 'audio/wav' });
}

// Storage: one IndexedDB store, a record per slot (16-bit PCM).

// Kept in the saved session on the server ("voice": the slot, its name, 16-bit PCM). Messages this browser kept
// before (IndexedDB) move there the first time.

interface Meta {
  name: string;
}

const toPcm16 = (pcm: Float32Array): Int16Array => Int16Array.from(pcm, (v) => Math.max(-32767, Math.min(32767, Math.round(v * 32767))));

async function bringOld(): Promise<void> {
  const d = await B.oldDatabase('hl2trx');
  if (!d) return;
  try {
    if (!d.objectStoreNames.contains('voice')) return B.forgetOldDatabase(d);
    const old = await new Promise<{ slot: number; name: string; pcm: Int16Array }[]>((res, rej) => {
      const q = d.transaction('voice').objectStore('voice').getAll();
      q.onsuccess = () => res(q.result as { slot: number; name: string; pcm: Int16Array }[]);
      q.onerror = () => rej(q.error);
    });
    for (const m of old) if (m.slot >= 1 && m.slot <= SLOTS && m.pcm instanceof Int16Array) await B.put('voice', String(m.slot), { name: m.name } satisfies Meta, m.pcm.slice().buffer);
    B.forgetOldDatabase(d);
  } catch {
    d.close();
  }
}

export async function loadAll(): Promise<Message[]> {
  await bringOld();
  const out: Message[] = [];
  for (const b of await B.list<Meta>('voice')) {
    const slot = Number(b.key);
    if (!(slot >= 1 && slot <= SLOTS)) continue;
    const data = await B.get('voice', b.key);
    if (!data) continue;
    out.push({ slot, name: String(b.meta?.name ?? ''), pcm: Float32Array.from(new Int16Array(data), (v) => v / 32767) });
  }
  return out;
}

export async function store(m: Message): Promise<void> {
  await B.put('voice', String(m.slot), { name: m.name } satisfies Meta, toPcm16(m.pcm).buffer as ArrayBuffer);
}

export async function erase(slot: number): Promise<void> {
  await B.remove('voice', String(slot));
}

/** Plays a message's frames at their pace; `onEnd` once the last has played out (not when stopped). */
export class Player {
  private off: (() => void) | null = null;
  private sent = 0;
  private t0 = 0;
  constructor(
    private readonly fr: Float32Array[],
    private readonly out: (f: Float32Array) => void,
    private readonly onEnd: () => void,
  ) {}
  start(): void {
    this.stop();
    this.t0 = performance.now();
    this.sent = 0;
    const tick = () => {
      const t = performance.now() - this.t0;
      const n = due(t, this.fr.length);
      while (this.sent < n) this.out(this.fr[this.sent++]!);
      if (t >= endMs(this.fr.length)) {
        this.stop();
        this.onEnd();
      }
    };
    // (the ticker: a window of its own showing and not the main one, the main one's timers are slowed)
    this.off = ticker.every(10, tick);
    tick();
  }
  stop(): void {
    this.off?.();
    this.off = null;
  }
  get playing(): boolean {
    return this.off !== null;
  }
  /** 0..1 of the way through. */
  progress(): number {
    return this.fr.length ? this.sent / this.fr.length : 0;
  }
}
