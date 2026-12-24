// Recordings: what the speaker plays (and, if asked, what the operator transmitted), compressed by the browser
// (Opus where it can), kept in the saved session on the server with when, where and how long.

import * as B from './blobs';

export interface Rec {
  id: number;
  startedMs: number;
  durationMs: number;
  mime: string;
  /** Where it was: "14.074 MHz USB" (the selected receiver at the start). */
  label: string;
  size: number;
  /** The QSOs logged from this page while it ran (or just after). */
  qsos?: RecQso[];
}

export interface RecQso {
  call: string;
  /** Its time in the logbook, and when it was logged. */
  qsoMs: number;
  atMs: number;
}

/** A QSO logged this long after a recording ended is still its. */
export const LATE_MS = 5 * 60_000;
/** Played from this long before the QSO was logged (or from its start in the logbook, if that's earlier). */
const LEAD_MS = 90_000;

/** The recording a logged QSO is in, and where in it to start (s); null, none. */
export function forQso(recs: readonly Rec[], q: { call: string; atMs: number }): { rec: Rec; fromS: number } | null {
  for (const r of recs) {
    const m = r.qsos?.find((x) => x.call === q.call && Math.abs(x.qsoMs - q.atMs) < 60_000);
    if (!m) continue;
    const from = Math.min(m.atMs - LEAD_MS, m.qsoMs) - r.startedMs;
    // (a QSO logged with an old time: the start)
    const latest = Math.max(0, r.durationMs - 10_000);
    return { rec: r, fromS: Math.max(0, Math.min(latest, from)) / 1000 };
  }
  return null;
}

/** The first container the browser records in: Opus in WebM or Ogg, else AAC in MP4 (Safari). */
export function pickMime(supported: (m: string) => boolean): string | null {
  for (const m of ['audio/webm;codecs=opus', 'audio/ogg;codecs=opus', 'audio/mp4;codecs=mp4a.40.2', 'audio/mp4', 'audio/webm']) if (supported(m)) return m;
  return null;
}

export function extension(mime: string): string {
  return mime.startsWith('audio/ogg') ? 'ogg' : mime.startsWith('audio/mp4') ? 'm4a' : 'webm';
}

/** A file name: hl2trx-20261210-0215Z-14.074MHz-USB.webm */
export function fileName(r: Pick<Rec, 'startedMs' | 'label' | 'mime'>): string {
  const d = new Date(r.startedMs);
  const p = (n: number) => String(n).padStart(2, '0');
  const when = `${d.getUTCFullYear()}${p(d.getUTCMonth() + 1)}${p(d.getUTCDate())}-${p(d.getUTCHours())}${p(d.getUTCMinutes())}Z`;
  const where = r.label.replace(/\s+MHz/, 'MHz').replace(/[^A-Za-z0-9.]+/g, '-').replace(/^-|-$/g, '');
  return `hl2trx-${when}${where ? `-${where}` : ''}.${extension(r.mime)}`;
}

/** 0:42, 12:03, 1:02:03 */
export function duration(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const ss = String(s % 60).padStart(2, '0');
  return h ? `${h}:${String(m).padStart(2, '0')}:${ss}` : `${m}:${ss}`;
}

export function size(bytes: number): string {
  return bytes >= 1e6 ? `${(bytes / 1e6).toFixed(1)} MB` : `${Math.max(1, Math.round(bytes / 1e3))} kB`;
}

/** The longest recording (it stops itself). */
export const MAX_MS = 4 * 3600_000;

/** Recording on its own (off unless chosen): a recording starts as the transmitter is first keyed, and any recording
 * stops when nothing has been keyed for the idle time (2 minutes unless chosen, 10 s to an hour), counted from the
 * end of the last over. */
export const IDLE_S = 120;
export const IDLE_MIN_S = 10;
export const IDLE_MAX_S = 3600;
export const idleS = (s: number): number => (Number.isFinite(s) ? Math.max(IDLE_MIN_S, Math.min(IDLE_MAX_S, Math.round(s))) : IDLE_S);

export interface AutoIo {
  auto: () => boolean;
  idleS: () => number;
  recording: () => boolean;
  /** Start one: null, or why not. */
  start: () => string | null;
  stop: () => void;
  /** Why a start was refused: said once for a run of the same refusal, not at every key-down. */
  refused: (why: string) => void;
  setTimer: (f: () => void, ms: number) => number;
  clearTimer: (id: number) => void;
}

/** The keyed transmitter's edges to recordings started and stopped. */
export function autoRecorder(io: AutoIo): { keyed: (on: boolean) => void; dispose: () => void } {
  let timer: number | null = null;
  let was = false;
  let lastRefused: string | null = null;
  const clear = () => {
    if (timer !== null) io.clearTimer(timer);
    timer = null;
  };
  return {
    keyed(on) {
      if (on === was) return;
      was = on;
      clear();
      if (on) {
        if (!io.auto() || io.recording()) return;
        const why = io.start();
        if (why && why !== lastRefused) io.refused(why);
        lastRefused = why;
      } else if (io.recording()) {
        timer = io.setTimer(() => {
          timer = null;
          if (io.recording() && !was) io.stop();
        }, idleS(io.idleS()) * 1000);
      }
    },
    dispose: clear,
  };
}

// Storage: the saved session's "recordings" on the server, keyed by id, the facts as each one's description (a list
// reads no audio). Recordings this browser kept before (IndexedDB) move there the first time.

async function bringOld(): Promise<void> {
  const d = await B.oldDatabase('hl2trx-rec');
  if (!d) return;
  try {
    if (!d.objectStoreNames.contains('recs')) return B.forgetOldDatabase(d);
    const get = <T,>(store: string, key?: IDBValidKey) =>
      new Promise<T>((res, rej) => {
        const os = d.transaction(store).objectStore(store);
        const q = key === undefined ? os.getAll() : os.get(key);
        q.onsuccess = () => res(q.result as T);
        q.onerror = () => rej(q.error);
      });
    for (const r of await get<Rec[]>('recs')) {
      const blob = await get<Blob | undefined>('audio', r.id);
      if (blob) await B.put('recordings', String(r.id), r, blob);
    }
    B.forgetOldDatabase(d);
  } catch {
    d.close();
  }
}

let brought: Promise<void> | null = null;

/** Kept as a new recording, or over the one of `was`. */
export async function save(r: Omit<Rec, 'id'>, blob: Blob, was?: number): Promise<number> {
  const id = was ?? Date.now();
  await B.put('recordings', String(id), { ...r, id } satisfies Rec, blob);
  return id;
}

export async function list(): Promise<Rec[]> {
  await (brought ??= bringOld());
  return (await B.list<Rec>('recordings'))
    .filter((b) => b.meta && typeof b.meta.startedMs === 'number')
    .map((b) => ({ ...b.meta, id: Number(b.key), size: b.bytes }))
    .sort((a, b) => b.startedMs - a.startedMs);
}

export async function audio(id: number): Promise<Blob | null> {
  const r = (await list()).find((x) => x.id === id);
  const data = await B.get('recordings', String(id));
  if (!data) return null;
  // (a browser's WebM carries no length, and can't then be sought, nor shows its length elsewhere: it's written in)
  const bytes = r && r.mime.startsWith('audio/webm') && r.durationMs > 0 ? withDuration(new Uint8Array(data), r.durationMs) : new Uint8Array(data);
  return new Blob([bytes as Uint8Array<ArrayBuffer>], { type: r?.mime ?? 'application/octet-stream' });
}

export async function remove(id: number): Promise<void> {
  await B.remove('recordings', String(id));
}

/** m:ss (h:mm:ss from an hour). */
export function clock(s: number): string {
  const t = Math.max(0, Math.floor(Number.isFinite(s) ? s : 0));
  const h = Math.floor(t / 3600);
  const m = Math.floor((t % 3600) / 60);
  const ss = String(t % 60).padStart(2, '0');
  return h ? `${h}:${String(m).padStart(2, '0')}:${ss}` : `${m}:${ss}`;
}

// ---------------------------------------------------------------------------------------------------------------
// A WebM's length. The browser's recorder writes WebM as it goes, so its Segment Info's Duration is 0 (Chrome's
// placeholder) or missing: players then show no length and can't seek. withDuration writes it: over the
// placeholder in place (the file's size and offsets unchanged), or, where there's none, into a rewritten Info.

const ID_EBML = 0x1a45dfa3;
const ID_SEGMENT = 0x18538067;
const ID_INFO = 0x1549a966;
const ID_TIMECODE_SCALE = 0x2ad7b1;
const ID_DURATION = 0x4489;
const ID_CLUSTER = 0x1f43b675;
const ID_SEEKHEAD = 0x114d9b74;

/** An EBML variable-length number at `at`: its length and value (an ID keeps its marker bit; a size doesn't, and
 * all ones is "unknown", -1). Null past the end or malformed. */
function vint(b: Uint8Array, at: number, id: boolean): { len: number; value: number } | null {
  const first = b[at];
  if (first === undefined || first === 0) return null;
  const len = Math.clz32(first) - 23;
  if (len > 8 || at + len > b.length) return null;
  let v = id ? first : first & (0xff >> len);
  let ones = v === 0xff >> len;
  for (let i = 1; i < len; i++) {
    v = v * 256 + b[at + i]!;
    ones &&= b[at + i] === 0xff;
  }
  return { len, value: !id && ones ? -1 : v };
}

/** The element at `at`: its ID, where its data starts, and its size (-1: unknown). */
function element(b: Uint8Array, at: number): { id: number; data: number; size: number } | null {
  const id = vint(b, at, true);
  if (!id) return null;
  const size = vint(b, at + id.len, false);
  if (!size) return null;
  return { id: id.value, data: at + id.len + size.len, size: size.value };
}

/** A WebM with its Duration (ms) written in, if it has none (or Chrome's 0): the same bytes if it has one, or isn't
 * a WebM it can safely change (the Segment's size known, a SeekHead's offsets to keep, no Info before a Cluster). */
export function withDuration(b: Uint8Array, ms: number): Uint8Array {
  const head = element(b, 0);
  if (!head || head.id !== ID_EBML || head.size < 0) return b;
  const seg = element(b, head.data + head.size);
  if (!seg || seg.id !== ID_SEGMENT) return b;
  let at = seg.data;
  let seekHead = false;
  while (at < b.length) {
    const e = element(b, at);
    if (!e || e.size < 0 || e.id === ID_CLUSTER) return b;
    const end = e.data + e.size;
    if (e.id !== ID_INFO) {
      seekHead ||= e.id === ID_SEEKHEAD;
      at = end;
      continue;
    }
    if (end > b.length) return b;
    // Its children: the timecode scale, and a Duration?
    let scale = 1_000_000;
    let placeholder: { data: number; size: number } | null = null;
    const kept: Uint8Array[] = [];
    for (let c = e.data; c < end; ) {
      const ch = element(b, c);
      if (!ch || ch.size < 0 || ch.data + ch.size > end) return b;
      if (ch.id === ID_TIMECODE_SCALE) {
        scale = 0;
        for (let i = 0; i < ch.size; i++) scale = scale * 256 + b[ch.data + i]!;
        scale ||= 1_000_000;
      }
      if (ch.id === ID_DURATION) {
        if (ch.size !== 4 && ch.size !== 8) return b;
        const v = new DataView(b.buffer, b.byteOffset + ch.data, ch.size);
        const d = ch.size === 8 ? v.getFloat64(0) : v.getFloat32(0);
        if (d > 0) return b;
        placeholder = { data: ch.data, size: ch.size };
      } else kept.push(b.subarray(c, ch.data + ch.size));
      c = ch.data + ch.size;
    }
    const units = (ms * 1_000_000) / scale;
    if (placeholder) {
      const out = b.slice();
      const v = new DataView(out.buffer, placeholder.data, placeholder.size);
      if (placeholder.size === 8) v.setFloat64(0, units);
      else v.setFloat32(0, units);
      return out;
    }
    // (none: the Info grows, which a known Segment size or a SeekHead's offsets would have to follow; the recorder's
    // have neither, or a placeholder)
    if (seg.size !== -1 || seekHead) return b;
    const dur = new Uint8Array(11);
    dur.set([0x44, 0x89, 0x88]);
    new DataView(dur.buffer).setFloat64(3, units);
    const size = kept.reduce((n, k) => n + k.length, 0) + dur.length;
    // (the Info's size as an 8-byte number: whatever it was, it fits)
    const info = new Uint8Array(4 + 8 + size);
    info.set([0x15, 0x49, 0xa9, 0x66, 0x01]);
    for (let i = 0, v = size; i < 7; i++, v = Math.floor(v / 256)) info[11 - i] = v & 0xff;
    let o = 12;
    for (const k of kept) {
      info.set(k, o);
      o += k.length;
    }
    info.set(dur, o);
    const out = new Uint8Array(at + info.length + (b.length - end));
    out.set(b.subarray(0, at));
    out.set(info, at);
    out.set(b.subarray(end), at + info.length);
    return out;
  }
  return b;
}

/** A WebM's Duration (ms), if it has one (for tests and checks). */
export function durationOf(b: Uint8Array): number | null {
  const head = element(b, 0);
  if (!head || head.id !== ID_EBML || head.size < 0) return null;
  const seg = element(b, head.data + head.size);
  if (!seg || seg.id !== ID_SEGMENT) return null;
  for (let at = seg.data; at < b.length; ) {
    const e = element(b, at);
    if (!e || e.size < 0 || e.id === ID_CLUSTER) return null;
    if (e.id === ID_INFO) {
      let scale = 1_000_000;
      let d: number | null = null;
      for (let c = e.data; c < e.data + e.size; ) {
        const ch = element(b, c);
        if (!ch || ch.size < 0) return null;
        const v = new DataView(b.buffer, b.byteOffset + ch.data, ch.size);
        if (ch.id === ID_TIMECODE_SCALE) {
          scale = 0;
          for (let i = 0; i < ch.size; i++) scale = scale * 256 + b[ch.data + i]!;
        }
        if (ch.id === ID_DURATION) d = ch.size === 8 ? v.getFloat64(0) : ch.size === 4 ? v.getFloat32(0) : null;
        c = ch.data + ch.size;
      }
      return d === null ? null : (d * scale) / 1_000_000;
    }
    at = e.data + e.size;
  }
  return null;
}
