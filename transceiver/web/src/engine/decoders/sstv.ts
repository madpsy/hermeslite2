// A receiver's SSTV decoder: its audio (to 12 kHz) received by the SSTV receiver (sstvpool.ts, WebAssembly in a worker)
// as it comes: the picture coming in, line by line, and the pictures kept, each with the callsign of an FSK ID after
// it. Kept pictures go to the session's blobs on the server (store 'sstv', a PNG each, its details as the meta), so
// they're there next time, in any browser. Sending: a picture file to the server's encoder (engine/datatx.ts), which
// crops it to the mode's shape, makes the signal and sends our callsign after it; the receiver is muted meanwhile.

import { Decimate4, mono } from './decimate';
import * as pool from './sstvpool';
import * as datatx from '../datatx';
import type { DataTxState } from '../../wire/gen/control_pb';
import { DataTxState_State as St } from '../../wire/gen/control_pb';
import type { SstvOpts, SstvSpec } from './spec';

/** A picture kept (received or sent), as the gallery lists it: its blob's key and meta. */
export interface SstvPic {
  key: string;
  atMs: number;
  /** The receiver's dial (received) or the transmitter's (sent), Hz. */
  dialHz: number;
  mode: string;
  name: string;
  w: number;
  h: number;
  /** The FSK ID after it (sent: ours). */
  call?: string;
  snr?: number | null;
  /** Received: how far off tune it was (Hz) and the sender's clock error (ppm), for a reply's report. */
  offset?: number | null;
  ppm?: number | null;
  /** Received: the S-meter while it came in (the median, dBm), for a reply's report (its S). */
  dbm?: number | null;
  /** Ended before its last line (lost, stopped, or another started). */
  partial?: boolean;
  sent?: boolean;
  /** The receiver's own line (the original's metadata: lines, syncs, offset, clock, S/N, quality). */
  meta?: string;
}

export interface SstvRx {
  receiving: boolean;
  /** The mode coming in (its id), or null. */
  mode: string | null;
  vis: number;
  offset: number;
  lines: number;
  total: number;
  syncs: number;
  ppm: number;
  snr: number | null;
}

export interface SstvState {
  status: 'loading' | 'ready' | 'error';
  error?: string;
  /** What the receiver says now ("VIS 44: Martin M1, tuning offset +3 Hz"). */
  message: string;
  rx: SstvRx;
  /** The picture shown: coming in, or the last. */
  live: { w: number; h: number; data: Uint8ClampedArray; gen: number } | null;
  /** Kept pictures, newest first. */
  pics: SstvPic[];
  /** Why the gallery couldn't be read or saved to. */
  picsError?: string;
  /** Our picture: none, asked for, on the air. */
  tx: 'idle' | 'starting' | 'on';
  /** On the air: when it started and ends (UTC ms). */
  txStartMs?: number;
  txEndMs?: number;
  txSent?: string;
  txError?: string;
}

/** A retune by more than this starts afresh. */
export const SAME_HZ = 30;
/** Pictures listed at most (the oldest go from the list, not from the server). */
const MAX_PICS = 500;
/** The file types the server reads as they are; others (and big ones) are made a JPEG here first. */
const SERVER_TYPES = ['image/jpeg', 'image/png', 'image/gif', 'image/webp', 'image/bmp'];
export const MAX_SEND_BYTES = 12 << 20;
/** A picture made a JPEG here: at most this many pixels a side (far more than any mode needs). */
const SHRINK_SIDE = 2048;
export const STORE = 'sstv';

/** The session's blobs (loaded when first needed: it brings the session's store with it). */
const blobs = () => import('../blobs');

const RX0: SstvRx = { receiving: false, mode: null, vis: 0, offset: 0, lines: 0, total: 0, syncs: 0, ppm: 0, snr: null };

let keys = 0;

/** The middle of some readings (null: none). */
export function median(v: number[]): number | null {
  if (!v.length) return null;
  const s = [...v].sort((a, b) => a - b);
  const m = s.length >> 1;
  return s.length % 2 ? s[m]! : (s[m - 1]! + s[m]!) / 2;
}

/** RGB to RGBA (opaque). */
export function rgba(px: Uint8Array, w: number, h: number): Uint8ClampedArray<ArrayBuffer> {
  const out = new Uint8ClampedArray(w * h * 4);
  for (let i = 0, j = 0; i < w * h; i++, j += 3) {
    out[i * 4] = px[j]!;
    out[i * 4 + 1] = px[j + 1]!;
    out[i * 4 + 2] = px[j + 2]!;
    out[i * 4 + 3] = 255;
  }
  return out;
}

function canvas(w: number, h: number): OffscreenCanvas | HTMLCanvasElement {
  if (typeof OffscreenCanvas !== 'undefined') return new OffscreenCanvas(w, h);
  const c = document.createElement('canvas');
  c.width = w;
  c.height = h;
  return c;
}

async function toBlob(c: OffscreenCanvas | HTMLCanvasElement, type: string, quality?: number): Promise<Blob> {
  if ('convertToBlob' in c) return c.convertToBlob({ type, quality });
  return new Promise((res, rej) => c.toBlob((b) => (b ? res(b) : rej(new Error('the picture could not be made'))), type, quality));
}

/** A picture's pixels (RGBA) as a PNG file. */
export async function png(data: Uint8ClampedArray<ArrayBuffer>, w: number, h: number): Promise<Blob> {
  const c = canvas(w, h);
  (c.getContext('2d') as CanvasRenderingContext2D).putImageData(new ImageData(data, w, h), 0, 0);
  return toBlob(c, 'image/png');
}

/** Where the server's crop takes a picture of `sw` × `sh` for a mode of `w` × `h` (sstv::Image::fit: the middle, at
 * the mode's shape). */
export function cropOf(sw: number, sh: number, w: number, h: number): { x: number; y: number; cw: number; ch: number } {
  let cw = sw;
  let ch = Math.floor((sw * h) / w + 0.5);
  if (ch > sh) {
    ch = sh;
    cw = Math.floor((sh * w) / h + 0.5);
  }
  cw = Math.min(cw, sw);
  return { x: Math.floor((sw - cw) / 2), y: Math.floor((sh - ch) / 2), cw, ch };
}

/** A picture prepared for a mode of `w` × `h`: the middle at the mode's shape (`cropOf`), at its size, transparency
 * over black, as a PNG. It is what's sent (lossless, already the mode's size: the server sends it as it is) and what
 * the preview shows. */
export async function preview(file: Blob, w: number, h: number): Promise<Blob> {
  const bmp = await createImageBitmap(file);
  const r = cropOf(bmp.width, bmp.height, w, h);
  const c = canvas(w, h);
  const g = c.getContext('2d') as CanvasRenderingContext2D;
  g.fillStyle = '#000';
  g.fillRect(0, 0, w, h);
  g.imageSmoothingQuality = 'high';
  g.drawImage(bmp, r.x, r.y, r.cw, r.ch, 0, 0, w, h);
  bmp.close();
  return toBlob(c, 'image/png');
}

/** The file's bytes for the server when it can't be prepared here (no list of modes yet): as it is if the server
 * reads it and it isn't too big, else a JPEG made here (any picture the browser can open: HEIC on a Mac or iPhone,
 * AVIF, SVG...). The server then crops and resizes it. */
export async function forServer(file: Blob): Promise<Uint8Array> {
  if (SERVER_TYPES.includes(file.type) && file.size <= MAX_SEND_BYTES) return new Uint8Array(await file.arrayBuffer());
  const bmp = await createImageBitmap(file);
  const k = Math.min(1, SHRINK_SIDE / Math.max(bmp.width, bmp.height));
  const [w, h] = [Math.max(1, Math.round(bmp.width * k)), Math.max(1, Math.round(bmp.height * k))];
  const c = canvas(w, h);
  const g = c.getContext('2d') as CanvasRenderingContext2D;
  g.imageSmoothingQuality = 'high';
  g.drawImage(bmp, 0, 0, w, h);
  bmp.close();
  return new Uint8Array(await (await toBlob(c, 'image/jpeg', 0.92)).arrayBuffer());
}

export interface SstvEnv {
  /** "SSTV on B". */
  source: () => string;
  levelDb: () => number;
  /** Our callsign, for the FSK ID ('' none). */
  call: () => string;
  /** Our locator ('' none), for a template's %G. */
  locator?: () => string;
  /** The receiver's S-meter now (dBm in its passband; NaN none). */
  dbm?: () => number;
  /** The receiver is on the lower sideband (sent so too). */
  lsb: () => boolean;
}

export class SstvInstance {
  private spec: SstvSpec;
  private dec = new Decimate4();
  private dial: number;
  private gen = 0;
  private readonly key = `sstv${++keys}`;
  private st: SstvState = { status: 'loading', message: '', rx: RX0, live: null, pics: [], tx: 'idle' };
  private subs = new Set<() => void>();
  private offPool: () => void;
  private stopped = false;
  /** Pictures just kept, by the receiver's number, while an FSK ID may still come for them (its PNG kept to save
   * again with the callsign). */
  private recent = new Map<number, { pic: SstvPic; png: Blob; at: number }>();
  /** Object URLs of pictures shown, by key. */
  private urls = new Map<string, string>();
  private txId: number | null = null;
  /** The S-meter's readings while the picture coming in has (its median kept with it). */
  private levels: number[] = [];
  /** The picture being sent, made at the mode's size here: kept with the gallery once it has gone. */
  private txPic: { pic: SstvPic; png: Blob } | null = null;

  constructor(
    readonly rx: number,
    spec: SstvSpec,
    private readonly dialNow: () => number,
    private readonly env: SstvEnv = { source: () => 'SSTV', levelDb: () => 0, call: () => '', lsb: () => false },
    private readonly now: () => number = () => Date.now(),
  ) {
    this.spec = spec;
    this.dial = dialNow();
    pool.open(this.key, 12000, (m) => this.take(m));
    this.applySpec();
    this.offPool = pool.onPoolState(() => this.poolChanged());
    this.poolChanged();
    void this.loadPics();
  }

  feed(data: Float32Array, channels: number, _utcMs: number, discontinuity: boolean): void {
    if (this.stopped) return;
    const d = this.dialNow();
    if (Math.abs(d - this.dial) > SAME_HZ) {
      this.dial = d;
      this.gen++;
    } else if (d !== this.dial) this.dial = d;
    if (discontinuity) this.dec.reset();
    pool.audio(this.key, this.gen, this.dec.process(mono(data, channels)));
  }

  take(m: pool.FromRx): void {
    if (this.stopped) return;
    if (m.type === 'msg') this.put({ message: m.text });
    else if (m.type === 'status') {
      const s = m.s;
      const mi = s[1]!;
      const rx: SstvRx = {
        receiving: s[0] === 1,
        mode: mi >= 0 ? (pool.modeList()[mi]?.id ?? null) : null,
        vis: s[2]!,
        offset: s[3]!,
        lines: s[4]!,
        total: s[5]!,
        syncs: s[6]!,
        ppm: s[7]!,
        snr: Number.isFinite(s[8]) ? s[8]! : null,
      };
      const o = this.st.rx;
      if (rx.receiving) {
        if (!o.receiving) this.levels = [];
        const d = this.env.dbm?.() ?? NaN;
        if (Number.isFinite(d) && this.levels.length < 20_000) this.levels.push(d);
      }
      const same = rx.receiving === o.receiving && rx.mode === o.mode && rx.lines === o.lines && rx.syncs === o.syncs && Math.abs(rx.offset - o.offset) < 1 && Math.abs((rx.snr ?? 0) - (o.snr ?? 0)) < 0.5;
      const live = m.live ? { w: s[10]!, h: s[11]!, data: m.live, gen: s[9]! } : this.st.live;
      if (!same || m.live) this.put({ rx, live });
    } else if (m.type === 'pic') void this.kept(m.pic, m.px);
    else if (m.type === 'call') void this.heardCall(m.call, m.seq);
  }

  // ---- the gallery ----

  private async loadPics(): Promise<void> {
    try {
      const list = await (await blobs()).list<Omit<SstvPic, 'key'>>(STORE);
      if (this.stopped) return;
      const pics = list.map((b) => ({ ...b.meta, key: b.key })).filter((p) => Number.isFinite(p.atMs));
      // (any kept meanwhile stay)
      const have = new Set(this.st.pics.map((p) => p.key));
      const all = [...this.st.pics, ...pics.filter((p) => !have.has(p.key))].sort((a, b) => b.atMs - a.atMs).slice(0, MAX_PICS);
      this.put({ pics: all, picsError: undefined });
    } catch (e) {
      this.put({ picsError: `the pictures kept couldn’t be read: ${(e as Error).message}` });
    }
  }

  private async save(pic: SstvPic, file: Blob): Promise<void> {
    const { key, ...meta } = pic;
    try {
      await (await blobs()).put(STORE, key, meta, file);
    } catch (e) {
      this.put({ picsError: `a picture couldn’t be kept: ${(e as Error).message}` });
    }
  }

  private add(pic: SstvPic, file: Blob): void {
    this.urls.set(pic.key, URL.createObjectURL(file));
    this.put({ pics: [pic, ...this.st.pics.filter((p) => p.key !== pic.key)].slice(0, MAX_PICS) });
    void this.save(pic, file);
  }

  private newKey(): string {
    return `${this.now()}-${Math.random().toString(36).slice(2, 8)}`;
  }

  private async kept(info: pool.PicInfo, px: Uint8Array): Promise<void> {
    const file = await png(rgba(px, info.w, info.h), info.w, info.h);
    if (this.stopped) return;
    const pic: SstvPic = { key: this.newKey(), atMs: this.now(), dialHz: this.dial, mode: info.mode, name: info.name, w: info.w, h: info.h, snr: info.snr, offset: info.offset, ppm: info.ppm, dbm: median(this.levels), partial: info.partial || undefined, meta: info.meta };
    // (an FSK ID within 20 s of the picture attaches to it; kept a little longer, to be sure)
    const t = this.now();
    for (const [k, r] of this.recent) if (t - r.at > 60_000) this.recent.delete(k);
    this.recent.set(info.seq, { pic, png: file, at: t });
    this.add(pic, file);
  }

  private async heardCall(call: string, seq: number | null): Promise<void> {
    const r = seq === null ? undefined : this.recent.get(seq);
    if (!r) return;
    r.pic = { ...r.pic, call };
    this.put({ pics: this.st.pics.map((p) => (p.key === r.pic.key ? r.pic : p)) });
    await this.save(r.pic, r.png);
  }

  /** A picture's URL to show it by (fetched from the server the first time). */
  async url(p: SstvPic): Promise<string | null> {
    const u = this.urls.get(p.key);
    if (u) return u;
    const b = await blobs()
      .then((B) => B.get(STORE, p.key))
      .catch(() => null);
    if (!b || this.stopped) return null;
    const url = URL.createObjectURL(new Blob([b], { type: 'image/png' }));
    this.urls.set(p.key, url);
    return url;
  }

  /** A kept picture deleted from the server. */
  async remove(p: SstvPic): Promise<void> {
    try {
      await (await blobs()).remove(STORE, p.key);
    } catch (e) {
      this.put({ picsError: `that picture couldn’t be deleted: ${(e as Error).message}` });
      return;
    }
    const u = this.urls.get(p.key);
    if (u) URL.revokeObjectURL(u);
    this.urls.delete(p.key);
    this.put({ pics: this.st.pics.filter((x) => x.key !== p.key) });
  }

  // ---- sending ----

  /** Our locator, for a template. */
  locator(): string {
    return this.env.locator?.() ?? '';
  }

  /** Our callsign, for a template. */
  call(): string {
    return this.env.call();
  }

  /** The receiver's dial now (Hz). */
  dialHz(): number {
    return this.dialNow();
  }

  /** Send a picture in the mode set (prepared here at the mode's size, our callsign after it). Null, or why not. */
  async send(file: Blob): Promise<string | null> {
    if (this.txId !== null) return 'a picture is already going';
    if (!datatx.ready()) return 'the transmitter isn’t ready (no radio, or not connected)';
    const mode = this.spec.opts.txMode;
    const info = pool.modeList().find((m) => m.id === mode);
    let bytes: Uint8Array;
    let shown: Blob | null = null;
    try {
      if (info) {
        shown = await preview(file, info.w, info.h);
        bytes = new Uint8Array(await shown.arrayBuffer());
      } else bytes = await forServer(file);
    } catch {
      return 'that file isn’t a picture this browser can open';
    }
    if (bytes.length > MAX_SEND_BYTES) return `the picture is too big (at most ${MAX_SEND_BYTES >> 20} MB)`;
    const call = this.env.call();
    const lsb = this.env.lsb();
    const id = datatx.start(
      {
        encoder: 'sstv',
        dialHz: this.dialNow(),
        receiverId: this.rx,
        audioHz: 0,
        text: '',
        levelDb: this.env.levelDb(),
        source: this.env.source(),
        options: { mode, ...(call ? { call } : {}), ...(lsb ? { lsb: '1' } : {}) },
        image: bytes,
      },
      (s) => this.txState(id!, s),
    );
    if (id === null) return 'not connected';
    this.txId = id;
    this.txPic = info && shown ? { pic: { key: this.newKey(), atMs: this.now(), dialHz: this.dialNow(), mode, name: info.name, w: info.w, h: info.h, sent: true, ...(call ? { call } : {}) }, png: shown } : null;
    this.put({ tx: 'starting', txError: undefined, txStartMs: undefined, txEndMs: undefined, txSent: undefined });
    return null;
  }

  /** Stop our picture now. */
  halt(): void {
    if (this.txId !== null) datatx.cancel(this.txId, true);
  }

  private txState(id: number, s: DataTxState): void {
    if (id !== this.txId || this.stopped) return;
    const finished = s.state === St.DONE || s.state === St.CANCELLED || s.state === St.REFUSED || s.state === St.FAILED;
    const ms = (ns: bigint) => (ns > 0n ? Number(ns / 1_000_000n) : undefined);
    if (finished) {
      this.txId = null;
      pool.mute(this.key, false);
      const err = s.state === St.REFUSED || s.state === St.FAILED ? s.reason || 'refused' : undefined;
      if (s.state === St.DONE && this.txPic) this.add(this.txPic.pic, this.txPic.png);
      this.txPic = null;
      this.put({ tx: 'idle', txError: err, txStartMs: undefined, txEndMs: undefined });
      return;
    }
    // (our own signal isn't received: the receiver muted from when it keys)
    if (s.state === St.ARMED || s.state === St.ON_AIR) pool.mute(this.key, true);
    this.put({ tx: s.state === St.ON_AIR ? 'on' : this.st.tx, txStartMs: ms(s.startUtcNs) ?? this.st.txStartMs, txEndMs: ms(s.endUtcNs) ?? this.st.txEndMs, txSent: s.sent || this.st.txSent });
  }

  // ---- the rest ----

  private applySpec(): void {
    const f = this.spec.opts.force;
    const i = f ? pool.modeList().findIndex((m) => m.id === f) : -1;
    pool.set(this.key, i, this.spec.opts.nr);
  }

  setSpec(spec: SstvSpec): void {
    const o = this.spec.opts;
    this.spec = spec;
    if (o.force !== spec.opts.force || o.nr !== spec.opts.nr) this.applySpec();
  }

  get opts(): SstvOpts {
    return this.spec.opts;
  }

  /** The picture coming in finished and kept now. */
  finish(): void {
    pool.stop(this.key);
  }

  stop(): void {
    this.halt();
    this.stopped = true;
    this.offPool();
    pool.close(this.key);
    for (const u of this.urls.values()) URL.revokeObjectURL(u);
    this.urls.clear();
    this.subs.clear();
  }

  subscribe = (fn: () => void): (() => void) => {
    this.subs.add(fn);
    return () => this.subs.delete(fn);
  };

  get = (): SstvState => this.st;

  private poolChanged(): void {
    const s = pool.poolState();
    if (s.state === 'error') this.put({ status: 'error', error: s.error });
    else if (s.state === 'ready' && this.st.status === 'loading') {
      // (a forced mode is by its index, known once the module is in)
      this.applySpec();
      this.put({ status: 'ready' });
    }
  }

  private put(p: Partial<SstvState>): void {
    this.st = { ...this.st, ...p };
    for (const f of this.subs) f();
  }
}
