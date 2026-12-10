// WSJT-X's WSPR transmit scheduler (WSPR/WsprTxScheduler.cpp, K9AN's), line for line: for each two-hour block, a
// table of its sixty two-minute periods (6 twenty-minute rows of 10), which ones transmit. At 25% or less, K1JT's
// algorithm (random gaps of about 100/pct − 1 receive periods); over 25%, every column (band, when hopping) visited
// a set number of times, runs of transmissions limited, then the rest filled into the largest gaps. The table is made
// again for a new block or a new percentage. A period's state is read 30 s ahead, as WSJT-X does (it asks just
// before the period starts).
//
// Derived from WSJT-X, copyright Joe Taylor, K1JT, Steven Franke, K9AN, and the WSJT-X developers, under the GNU GPL
// v3; and so is this.

/** A random integer ≥ 0 (C's rand()). */
export type Rand = () => number;

const cRand: Rand = () => Math.floor(Math.random() * 2147483647);

export class WsprScheduler {
  /** tx[row][column]: row = the 20-minute part of the 2-hour block, column = the 2-minute period in it. */
  private tx: number[][] = Array.from({ length: 6 }, () => new Array<number>(10).fill(0));
  private tableSlot = -1;
  private tablePct = 0;

  constructor(private readonly rand: Rand = cRand) {}

  private bandSum(): number[] {
    const b = new Array<number>(10).fill(0);
    for (let j = 0; j < 10; j++) for (let i = 0; i < 6; i++) b[j]! += this.tx[i]![j]!;
    return b;
  }

  private addToBand(band: number): boolean {
    for (let i = 0; i < 10; i++) {
      const slot = this.rand() % 6;
      if (this.tx[slot]![band] !== 1) {
        this.tx[slot]![band] = 1;
        return true;
      }
    }
    return false;
  }

  /** The table as one row of 60 (C's `*tx`). */
  private flat(): number[] {
    return this.tx.flat();
  }

  private setFlat(f: number[]): void {
    for (let i = 0; i < 60; i++) this.tx[Math.floor(i / 10)]![i % 10] = f[i]!;
  }

  /** One more transmission, without making two in a row: in the middle of the largest gap (13, 11, ... 3). */
  private addOne(): boolean {
    const t = this.flat();
    for (let ngap = 13; ngap >= 3; ngap -= 2) {
      for (let i = 0; i < 60 - ngap; i++) {
        let any = false;
        for (let j = 0; j < ngap; j++) if (t[i + j] === 1) any = true;
        if (!any) {
          t[i + Math.floor(ngap / 2)] = 1;
          this.setFlat(t);
          return true;
        }
      }
    }
    if (t[58] === 0 && t[59] === 0) {
      t[59] = 1;
      this.setFlat(t);
      return true;
    }
    return false;
  }

  /** No run longer than `ntxlim`, and never the first period (so no two in a row across tables): the count left. */
  private trim(ntxlim: number): number {
    const t = this.flat();
    if (t[0] === 1) t[0] = 0;
    let nrun = 0;
    for (let i = 0; i < 60; i++) {
      if (t[i] === 1) {
        nrun++;
        if (nrun > ntxlim) {
          t[i] = 0;
          nrun = 0;
        }
      } else nrun = 0;
    }
    this.setFlat(t);
    return t.reduce((a, b) => a + b, 0);
  }

  /** create_tx_schedule. */
  create(pctx: number): void {
    const needed = Math.trunc(60 * (pctx / 100) + 0.5);
    for (const row of this.tx) row.fill(0);
    if (pctx === 0) return;
    if (pctx <= 25) {
      // K1JT's algorithm
      const rxavg = 100 / pctx - 1;
      let i = 0;
      for (;;) {
        const x = (this.rand() % 100) / 100;
        const nrx = Math.trunc(rxavg + 3 * x - 1);
        i = i + nrx + 1;
        if (i < 60) this.tx[Math.floor(i / 10)]![i % 10] = 1;
        else break;
      }
      return;
    }
    let ntxlim: number;
    let ntxbandmin: number;
    if (pctx < 33) [ntxlim, ntxbandmin] = [1, 1];
    else if (pctx < 50) [ntxlim, ntxbandmin] = [1, 2];
    else if (pctx < 60) [ntxlim, ntxbandmin] = [2, 3];
    else [ntxlim, ntxbandmin] = [3, 4];
    for (let i = 0; i < ntxbandmin; i++) for (let j = 0; j < 10; j++) this.addToBand(j);
    let sum = this.trim(ntxlim);
    let j = 0;
    let done = false;
    while (j < 100 && !done) {
      const bsum = this.bandSum();
      done = true;
      for (let i = 0; i < 10; i++) {
        if (bsum[i]! < ntxbandmin) {
          done = false;
          for (let k = 0; k < ntxbandmin - bsum[i]!; k++) this.addToBand(i);
        }
      }
      sum = this.trim(ntxlim);
      j++;
    }
    for (let k = 0; k < needed - sum; k++) this.addOne();
  }

  /** next_tx_state: whether the period starting about now (read at `nowMs` + 30 s) is a transmission. */
  next(pctx: number, nowMs: number): boolean {
    const t = new Date(nowMs + 30000);
    const hour = t.getUTCHours();
    const minute = t.getUTCMinutes();
    const slot2h = Math.floor(hour / 2);
    const slot20 = (hour - slot2h * 2) * 3 + Math.floor(minute / 20);
    const slot2m = Math.floor((minute % 20) / 2);
    if (slot2h !== this.tableSlot || this.tablePct !== pctx) {
      this.create(pctx);
      this.tableSlot = slot2h;
      this.tablePct = pctx;
    }
    return this.tx[slot20]![slot2m] === 1;
  }

  /** WSPRBandHopping::next_is_tx: always at 100%, else the table. */
  nextIsTx(pctx: number, nowMs: number): boolean {
    return pctx === 100 ? true : this.next(pctx, nowMs);
  }

  /** The current table (for tests): 60 periods. */
  table(): number[] {
    return this.flat();
  }
}
