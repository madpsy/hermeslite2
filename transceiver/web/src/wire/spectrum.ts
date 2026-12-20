// Spectrum lines (0x10): the client half of the threshold delta coding (plans/transceiver-wire.md section 4).
// A view's decoder holds one byte per pixel and the scale; FULL frames replace it, deltas update the pixels sent.

export const FLAG_FULL = 1 << 0;
export const FLAG_GEOM = 1 << 1;
export const FLAG_MASK_SPARSE = 1 << 2;
export const FLAG_VALUES_RESID = 1 << 3;
export const FLAG_CLIPPED = 1 << 6;

export enum Source {
  Snapshot = 0,
  Ddc = 1,
  DdcNarrow = 2,
  SnapshotFallback = 3,
  TxMonitor = 4,
  Loopback = 5,
  /** An UberSDR instance's spectrum. */
  Ubersdr = 6,
  /** A KiwiSDR (Offload) box's: its band snapshots, or a slice of its own when zoomed. */
  Kiwi = 7,
  /** An SDR on the server's USB: its window, from its own samples. */
  UsbSdr = 8,
}

export interface LineHeader {
  viewId: number;
  seq: number;
  flags: number;
  source: Source;
  width: number;
  refCdb: number;
  stepCdb: number;
  minDiff: number;
  frames: number;
  window: number | null;
  tick: number;
  lnaDb: number;
  firstPxHz: number | null;
  hzPerPx: number | null;
}

export function parseHeader(dv: DataView): LineHeader | null {
  if (dv.byteLength < 28 || dv.getUint8(0) !== 0x10) return null;
  const hlen = dv.getUint8(1);
  if (hlen < 28 || hlen > dv.byteLength) return null;
  const flags = dv.getUint8(6);
  const geom = (flags & FLAG_GEOM) !== 0 && hlen >= 44;
  const w = dv.getUint8(15);
  return {
    viewId: dv.getUint16(2, true),
    seq: dv.getUint16(4, true),
    flags,
    source: dv.getUint8(7) as Source,
    width: dv.getUint16(8, true),
    refCdb: dv.getInt16(10, true),
    stepCdb: dv.getUint8(12),
    minDiff: dv.getUint8(13),
    frames: dv.getUint8(14),
    window: w === 255 ? null : w,
    tick: dv.getUint32(16, true) + dv.getUint16(20, true) * 2 ** 32,
    lnaDb: dv.getInt8(24),
    firstPxHz: geom ? dv.getFloat64(28, true) : null,
    hzPerPx: geom ? dv.getFloat64(36, true) : null,
  };
}

export type ApplyResult = 'ok' | 'desync' | 'bad';

export class LineDecoder {
  held = new Uint8Array(0);
  refCdb = 0;
  stepCdb = 50;
  seq = 0;
  synced = false;
  firstPxHz = 0;
  hzPerPx = 1;
  private idx = new Uint32Array(0);

  /** Apply a frame; afterwards `held` with `refCdb`/`stepCdb` is the line. */
  apply(buf: ArrayBuffer, h: LineHeader): ApplyResult {
    const hlen = new Uint8Array(buf, 1, 1)[0]!;
    const p = new Uint8Array(buf, hlen);
    const n = h.width;
    if (h.flags & FLAG_FULL) {
      if (p.length !== n) return 'bad';
      if (this.held.length !== n) this.held = new Uint8Array(n);
      this.held.set(p);
      this.refCdb = h.refCdb;
      this.stepCdb = h.stepCdb;
      this.seq = h.seq;
      this.synced = true;
      if (h.firstPxHz !== null && h.hzPerPx !== null) {
        this.firstPxHz = h.firstPxHz;
        this.hzPerPx = h.hzPerPx;
      }
      return 'ok';
    }
    if (
      !this.synced ||
      h.seq !== ((this.seq + 1) & 0xffff) ||
      n !== this.held.length ||
      h.refCdb !== this.refCdb ||
      h.stepCdb !== this.stepCdb
    ) {
      this.synced = false;
      return 'desync';
    }
    if (this.idx.length < n) this.idx = new Uint32Array(n);
    let m = 0;
    let pos = 0;
    if (h.flags & FLAG_MASK_SPARSE) {
      if (p.length < 2) return 'bad';
      const count = p[0]! | (p[1]! << 8);
      pos = 2;
      let last = -1;
      for (let j = 0; j < count; j++) {
        let v = 0;
        let sh = 0;
        for (;;) {
          if (pos >= p.length) return 'bad';
          const b = p[pos++]!;
          v |= (b & 0x7f) << sh;
          sh += 7;
          if (!(b & 0x80)) break;
        }
        last += 1 + v;
        if (last >= n) return 'bad';
        this.idx[m++] = last;
      }
    } else {
      const mb = (n + 7) >> 3;
      if (p.length < mb) return 'bad';
      for (let i = 0; i < n; i++) if ((p[i >> 3]! >> (i & 7)) & 1) this.idx[m++] = i;
      pos = mb;
    }
    const held = this.held;
    if (h.flags & FLAG_VALUES_RESID) {
      let e = pos + ((m + 1) >> 1);
      const md = h.minDiff;
      for (let j = 0; j < m; j++) {
        const b = p[pos + (j >> 1)];
        if (b === undefined) return 'bad';
        const nib = j & 1 ? b >> 4 : b & 15;
        const u = nib & 7;
        const i = this.idx[j]!;
        if (u === 7) {
          if (e >= p.length) return 'bad';
          held[i] = p[e++]!;
        } else {
          const c = held[i]! + (nib & 8 ? -1 : 1) * (md + u);
          if (c < 0 || c > 255) return 'bad';
          held[i] = c;
        }
      }
      pos = e;
    } else {
      if (pos + m > p.length) return 'bad';
      for (let j = 0; j < m; j++) held[this.idx[j]!] = p[pos++]!;
    }
    if (pos !== p.length) return 'bad';
    this.seq = h.seq;
    return 'ok';
  }

  /** The line in dB. */
  toDb(out: Float32Array): void {
    const r = this.refCdb / 100;
    const s = this.stepCdb / 100;
    const held = this.held;
    for (let i = 0; i < held.length; i++) out[i] = r + held[i]! * s;
  }
}
