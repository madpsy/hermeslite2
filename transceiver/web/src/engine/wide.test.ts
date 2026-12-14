import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as W from './wide';

const line = (f: (hz: number) => number): W.WideLine => {
  const hzPerPt = 38.4e6 / 2048;
  return { db: Float32Array.from({ length: 2048 }, (_, k) => f((k + 0.5) * hzPerPt)), firstHz: hzPerPt / 2, hzPerPt };
};

describe('the whole band in columns', () => {
  it('a flat floor is flat, at the bottom and the top', () => {
    const c = W.columns(line(() => -120), 300, 1.5e6, 40e6);
    expect(c.avg[0]).toBeCloseTo(-120, 3);
    expect(c.avg[280]).toBeCloseTo(-120, 3);
    expect(c.peak[280]).toBeCloseTo(-120, 3);
    // (the data ends at 38.4 MHz, the scale at 40)
    expect(c.avg[299]).toBeNaN();
    expect(c.peak[299]).toBeNaN();
    expect([...c.avg].slice(0, 290).every(Number.isFinite)).toBe(true);
  });

  it('a narrow signal keeps its level in the peak, and hardly moves the mean', () => {
    const l = line(() => -120);
    const k = Math.round(28.5e6 / l.hzPerPt);
    l.db[k] = -100;
    const c = W.columns(l, 300, 1.5e6, 40e6);
    const i = c.peak.findIndex((p) => p > -110);
    expect(c.peak[i]).toBeCloseTo(-100, 3);
    expect(c.avg[i]!).toBeLessThan(-107);
    expect([...c.peak].filter((p) => p > -110)).toHaveLength(1);
  });

  it('noise: the mean has no slope, as the peak does', () => {
    let s = 1;
    const rnd = () => (s = (s * 48271) % 2147483647) / 2147483647;
    const l = line(() => -120 + 6 * (rnd() - 0.5));
    const c = W.columns(l, 100, 1.5e6, 38e6);
    const mean = (a: Float32Array, from: number, to: number) => a.slice(from, to).reduce((x, y) => x + y, 0) / (to - from);
    expect(Math.abs(mean(c.avg, 80, 100) - mean(c.avg, 0, 20))).toBeLessThan(1);
    expect(mean(c.peak, 80, 100) - mean(c.peak, 0, 20)).toBeGreaterThan(1);
  });

  it('levels: at least 50 dB, round what there is, eased', () => {
    const flat = W.columns(line(() => -120), 300, 1.5e6, 40e6);
    const r = W.rangeFor(flat, null);
    expect(r.lo).toBeCloseTo(-124, 3);
    expect(r.hi).toBeCloseTo(-74, 3);
    const loud = W.columns(line((hz) => (hz > 7e6 && hz < 7.4e6 ? -30 : -120)), 300, 1.5e6, 40e6);
    expect(W.rangeFor(loud, null).hi).toBeCloseTo(-26, 3);
    const e = W.rangeFor(loud, r, 0.25);
    expect(e.hi).toBeGreaterThan(r.hi);
    expect(e.hi).toBeLessThan(-60);
  });
});

const of = (lo: number, span: number, n = 1000): W.WideLine => ({ db: new Float32Array(n).fill(-110), firstHz: lo + span / n / 2, hzPerPt: span / n });

describe('where the lines come from', () => {
  const ALL = of(0, 38.4e6);
  const ZOOMED = of(7e6, 200e3);
  const sent: { case: string; value: { viewId?: number; params?: { source?: number } } }[] = [];
  const cases = () => sent.map((m) => m.case);
  let got: (W.WideLine | null)[] = [];
  let off = () => {};
  const show = () => (off = W.subscribe((l) => got.push(l)));
  beforeEach(() => {
    vi.useFakeTimers();
    W.attach(((m: never) => sent.push(m)) as never);
    W.onBound(false);
    W.onBound(true);
    sent.length = 0;
    got = [];
  });
  afterEach(() => {
    off();
    vi.useRealTimers();
  });

  it('a pane with the whole band: its lines, and nothing asked of the server', () => {
    show();
    for (let i = 0; i < 10; i++) {
      W.onLine(1, ZOOMED);
      W.onLine(2, ALL);
      vi.advanceTimersByTime(1000);
    }
    expect(got).toHaveLength(10);
    expect(got.every((l) => l === ALL)).toBe(true);
    expect(sent).toEqual([]);
  });

  it('zoomed in: a view of our own at once, from the snapshots, the picture kept until its first line', () => {
    show();
    W.onLine(2, ALL);
    W.onLine(2, ZOOMED);
    W.onLine(2, ZOOMED);
    expect(cases()).toEqual(['viewCreate']);
    expect(sent[0]!.value.params!.source).toBe(2);
    expect(got).toEqual([ALL]);
    W.onView(9);
    expect(W.isOwn(9)).toBe(true);
    const mine = of(0, 38.4e6, 1024);
    W.onLine(9, mine);
    W.onLine(2, ZOOMED);
    expect(got).toEqual([ALL, mine]);
    // zoomed out again: the pane's, and ours let go of after a while
    W.onLine(2, ALL);
    W.onLine(9, mine);
    expect(got).toEqual([ALL, mine, ALL]);
    expect(sent).toHaveLength(1);
    vi.advanceTimersByTime(W.KEEP_MS);
    expect(sent[1]).toEqual({ case: 'viewDelete', value: { viewId: 9 } });
  });

  it('zoomed out and in again within a moment: the same view carries on', () => {
    show();
    W.onLine(2, ALL);
    W.onLine(2, ZOOMED);
    W.onView(9);
    W.onLine(2, ALL);
    vi.advanceTimersByTime(W.KEEP_MS - 100);
    W.onLine(2, ZOOMED);
    vi.advanceTimersByTime(10 * W.KEEP_MS);
    expect(cases()).toEqual(['viewCreate']);
    W.onLine(9, ALL);
    expect(got.at(-1)).toBe(ALL);
  });

  it('no pane with it at all: asked for after a wait, not before', () => {
    show();
    W.onLine(1, ZOOMED);
    vi.advanceTimersByTime(W.WAIT_MS - 1);
    expect(sent).toEqual([]);
    vi.advanceTimersByTime(1);
    expect(cases()).toEqual(['viewCreate']);
  });

  it('the overview closed: ours', () => {
    show();
    W.onLine(2, ALL);
    W.gone(1);
    expect(sent).toEqual([]);
    W.gone(2);
    expect(cases()).toEqual(['viewCreate']);
  });

  it('the graph gone: our view too, also one that had yet to come', () => {
    show();
    W.onLine(2, ALL);
    W.onLine(2, ZOOMED);
    W.onView(9);
    off();
    expect(cases()).toEqual(['viewCreate', 'viewDelete']);
    W.onLine(2, ALL);
    vi.advanceTimersByTime(10_000);
    expect(sent).toHaveLength(2);

    show();
    vi.advanceTimersByTime(W.WAIT_MS);
    off();
    W.onView(10);
    expect(cases()).toEqual(['viewCreate', 'viewDelete', 'viewCreate', 'viewDelete']);
    expect(sent[3]!.value.viewId).toBe(10);
  });

  it('the pane back before our view came: still let go of', () => {
    show();
    W.onLine(2, ALL);
    W.onLine(2, ZOOMED);
    W.onLine(2, ALL);
    W.onView(9);
    vi.advanceTimersByTime(W.KEEP_MS);
    expect(cases()).toEqual(['viewCreate', 'viewDelete']);
  });

  it('another radio: cleared, and asked for again; none without a radio', () => {
    show();
    W.onLine(2, ALL);
    W.onLine(2, ZOOMED);
    W.onView(9);
    W.onBound(false);
    expect(got.at(-1)).toBeNull();
    expect(W.isOwn(9)).toBe(false);
    vi.advanceTimersByTime(10_000);
    expect(sent).toHaveLength(1);
    W.onBound(true);
    vi.advanceTimersByTime(W.WAIT_MS);
    expect(cases()).toEqual(['viewCreate', 'viewCreate']);
  });
});

describe('one band', () => {
  const sent: { case: string; value: { viewId?: number; params?: { centerHz: number; spanHz: number; widthPx: number; source: number } } }[] = [];
  const B40 = { lo: 7.0e6, hi: 7.2e6 };
  const lineOf = (b: W.Band | null): W.WideLine => {
    const w = W.wantFor(b);
    return of(w.centerHz - w.spanHz / 2, w.spanHz, w.widthPx);
  };
  let got: (W.WideLine | null)[] = [];
  let off = () => {};
  beforeEach(() => {
    vi.useFakeTimers();
    W.attach(((m: never) => sent.push(m)) as never);
    W.setBand(null);
    W.onBound(false);
    W.onBound(true);
    sent.length = 0;
    got = [];
  });
  afterEach(() => {
    off();
    W.setBand(null);
    vi.useRealTimers();
  });

  it("the snapshot's own bins, one to a point, past both edges", () => {
    const bin = 38.4e6 / 8192;
    for (const b of [B40, { lo: 10.1e6, hi: 10.15e6 }, { lo: 28e6, hi: 29.7e6 }, { lo: 5.2585e6, hi: 5.4065e6 }]) {
      const w = W.wantFor(b);
      expect(w.spanHz / w.widthPx).toBeCloseTo(bin, 6);
      expect(w.widthPx).toBeGreaterThanOrEqual(16);
      const first = w.centerHz - w.spanHz / 2 + bin / 2;
      expect(Math.abs(first / bin - Math.round(first / bin))).toBeLessThan(1e-6);
      expect(first).toBeLessThan(b.lo - bin);
      expect(first + (w.widthPx - 1) * bin).toBeGreaterThan(b.hi + bin);
    }
    expect(W.wantFor(B40).widthPx).toBeLessThan(60);
  });

  it('asked for at once, whatever the panes show, and only its own lines used', () => {
    W.setBand(B40);
    off = W.subscribe((l) => got.push(l));
    expect(sent.map((m) => m.case)).toEqual(['viewCreate']);
    expect(sent[0]!.value.params).toMatchObject({ ...W.wantFor(B40), source: 2 });
    W.onView(9);
    W.onLine(2, of(0, 38.4e6));
    expect(got).toEqual([]);
    W.onLine(9, lineOf(B40));
    expect(got).toHaveLength(1);
  });

  it('another band: the same view moved, and a line of the old one not taken for it', () => {
    W.setBand(B40);
    off = W.subscribe((l) => got.push(l));
    W.onView(9);
    sent.length = 0;
    const b20 = { lo: 14e6, hi: 14.35e6 };
    W.setBand(b20);
    W.setBand({ ...b20 });
    expect(sent).toEqual([{ case: 'viewUpdate', value: { viewId: 9, params: W.wantFor(b20) } }]);
    W.onLine(9, lineOf(B40));
    expect(got).toEqual([]);
    W.onLine(9, lineOf(b20));
    expect(got).toHaveLength(1);
  });

  it('changed while it was on its way: put right as it comes', () => {
    W.setBand(B40);
    off = W.subscribe(() => {});
    const b20 = { lo: 14e6, hi: 14.35e6 };
    W.setBand(b20);
    W.onView(9);
    expect(sent.map((m) => m.case)).toEqual(['viewCreate', 'viewUpdate']);
    expect(sent[1]!.value.params).toEqual(W.wantFor(b20));
  });

  it("back to the whole: ours until a pane's whole line, then let go of", () => {
    W.setBand(B40);
    off = W.subscribe((l) => got.push(l));
    W.onView(9);
    W.setBand(null);
    W.onLine(9, lineOf(null));
    expect(got).toHaveLength(1);
    W.onLine(2, of(0, 38.4e6));
    expect(got).toHaveLength(2);
    vi.advanceTimersByTime(W.KEEP_MS);
    expect(sent.at(-1)).toEqual({ case: 'viewDelete', value: { viewId: 9 } });
  });

  it('marks three to six round frequencies', () => {
    expect(W.ticks(7e6, 7.2e6)).toEqual({ hz: [7.0e6, 7.05e6, 7.1e6, 7.15e6, 7.2e6], digits: 2 });
    for (const [lo, hi] of [[1.81e6, 2e6], [3.5e6, 3.8e6], [3.5e6, 4e6], [5.2585e6, 5.4065e6], [10.1e6, 10.15e6], [14e6, 14.35e6], [18.068e6, 18.168e6], [21e6, 21.45e6], [24.89e6, 24.99e6], [28e6, 29.7e6]] as const) {
      const t = W.ticks(lo, hi);
      expect(t.hz.length).toBeGreaterThanOrEqual(3);
      expect(t.hz.length).toBeLessThanOrEqual(6);
      expect(t.hz[0]).toBeGreaterThanOrEqual(lo - 1);
      expect(t.hz.at(-1)).toBeLessThanOrEqual(hi + 1);
      expect(new Set(t.hz.map((h) => (h / 1e6).toFixed(t.digits))).size).toBe(t.hz.length);
    }
  });
});

describe('columns of a part of the band, and eased', () => {
  it('a part of the band is drawn where it is', () => {
    const c = W.columns(of(10e6, 10e6), 300, 1.5e6, 40e6);
    const i = (hz: number) => Math.floor((Math.log(hz / 1.5e6) / Math.log(40 / 1.5)) * 300);
    expect(c.avg[i(9e6)]).toBeNaN();
    expect(c.avg[i(15e6)]).toBeCloseTo(-110, 3);
    expect(c.avg[i(22e6)]).toBeNaN();
  });

  it('eased: a signal up at once and down slowly, and columns new to the data as they are', () => {
    const col = (a: number, p: number): W.Columns => ({ avg: Float32Array.of(a), peak: Float32Array.of(p) });
    expect(W.ease(null, col(-120, -110), 0.05).peak[0]).toBe(-110);
    const up = W.ease(col(-120, -110), col(-100, -60), 0.05);
    expect(up.peak[0]).toBe(-60);
    expect(up.avg[0]).toBeCloseTo(-116.37, 1);
    expect(W.ease(col(-120, -60), col(-120, -110), 0.05).peak[0]).toBeCloseTo(-64.76, 1);
    expect(W.ease(col(NaN, NaN), col(-120, -110), 0.05).avg[0]).toBe(-120);
    expect(W.ease(col(-120, -110), col(NaN, NaN), 0.05).avg[0]).toBeNaN();
  });
});
