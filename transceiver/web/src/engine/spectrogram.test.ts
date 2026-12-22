import { describe, expect, it } from 'vitest';
import * as S from './spectrogram';

const T = 1_798_000_000;
const geo = (cols = 4, over: Partial<S.Geo> = {}): S.Geo => ({ firstBin: 100, bpc: 1, cols, binHz: S.BIN_HZ, stat: 0, dbMin: -155, dbStep: 0.5, ...over });
const st = (newest: number, oldest = newest): S.State => ({ kept: true, generation: 0, oldest, newest });
const img = (t0: number, spr: number, rows: number[][], newest: number, counts?: number[]): S.Img => ({
  seq: 0,
  live: false,
  state: st(newest),
  t0,
  spr,
  rows: rows.length,
  geo: geo(rows[0]!.length),
  data: Uint8Array.from(rows.flat()),
  counts: Uint8Array.from(counts ?? rows.map(() => 100)),
  flags: new Uint8Array(rows.length),
});

describe('decoding', () => {
  it('undoes the server coding: differences from the row above, the first row from its left', () => {
    // (the server's delta of [5 7 6 / 9 9 9])
    expect([...S.undelta(Uint8Array.from([5, 2, 255, 4, 2, 3]), 3)]).toEqual([5, 7, 6, 9, 9, 9]);
  });
  it('inflates raw deflate as the server sends it', async () => {
    const raw = Uint8Array.from({ length: 5000 }, (_, i) => (i * 7) % 13);
    const z = new Uint8Array(await new Response(new Blob([raw]).stream().pipeThrough(new CompressionStream('deflate-raw'))).arrayBuffer());
    expect(z.length).toBeLessThan(raw.length);
    expect([...(await S.inflate(z))]).toEqual([...raw]);
  });
  it('places columns and codes as the server does', () => {
    const g = geo(10, { bpc: 3 });
    const [lo, w] = S.colSpan(g, 2);
    expect(lo).toBeCloseTo((106 - 0.5) * S.BIN_HZ);
    expect(w).toBeCloseTo(3 * S.BIN_HZ);
    expect(Math.floor(S.colAt(g, lo + 1))).toBe(2);
    expect(S.dbmOf(g, 0)).toBeNull();
    expect(S.dbmOf(g, 255)).toBe(-28);
  });
});

describe('the span when following now', () => {
  it('is a minute at least, grows a minute at a time and stops at the hour', () => {
    expect(S.spanFor(null)).toBe(60);
    expect(S.spanFor({ oldest: T, newest: T })).toBe(60);
    expect(S.spanFor({ oldest: T, newest: T + 59 })).toBe(60);
    expect(S.spanFor({ oldest: T, newest: T + 60 })).toBe(120);
    expect(S.spanFor({ oldest: T, newest: T + 7200 })).toBe(3600);
  });
});

describe('the ring', () => {
  it('fills each second of a coarse row, and a finer row replaces it, never the other way', () => {
    const r = new S.Ring(geo(2));
    r.put(img(T, 4, [[10, 11], [20, 21]], T + 7));
    for (let s = T; s < T + 4; s++) expect([r.at(s, 0), r.at(s, 1)]).toEqual([10, 11]);
    expect(r.at(T + 5, 1)).toBe(21);
    expect(r.coarsest(T, T + 8)).toBe(4);
    r.put(img(T + 1, 1, [[30, 31]], T + 7));
    expect(r.at(T + 1, 0)).toBe(30);
    expect(r.at(T + 2, 0)).toBe(10);
    r.put(img(T, 8, [[50, 51]], T + 7));
    expect(r.at(T + 1, 0)).toBe(30);
    expect(r.at(T, 0), 'a coarser row never over a finer one').toBe(10);
    expect(r.at(T + 3, 0)).toBe(10);
  });
  it('empties the seconds skipped as it advances, so an hour-old row never shows again', () => {
    const r = new S.Ring(geo(1));
    r.put(img(T, 1, [[9]], T));
    const seen = r.writes;
    r.put(img(T + 3600 + 5, 1, [[7]], T + 3605));
    expect(r.at(T, 0)).toBe(0);
    expect(r.at(T + 3605, 0)).toBe(7);
    expect(r.at(T + 3602, 0)).toBe(0);
    const ch = r.changed(seen);
    expect(ch === 'all' || ch.includes(S.Ring.slot(T)), 'the skipped slots changed').toBe(true);
    expect(r.changed(r.writes), 'nothing since the last write').toEqual([]);
    // A jump past the hour: everything emptied.
    r.put(img(T + 99_999, 1, [[3]], T + 99_999));
    expect(r.at(T + 3605, 0)).toBe(0);
    expect(r.changed(seen)).toBe('all');
  });
  it('tells each viewer drawing a ring what changed since it last looked', () => {
    const r = new S.Ring(geo(1));
    r.put(img(T, 1, [[9]], T));
    const a = r.writes;
    const b = r.writes;
    r.put(img(T + 1, 1, [[8]], T + 1));
    expect(r.changed(a)).toEqual([S.Ring.slot(T + 1)]);
    // (one viewer looking doesn't take the change from the other)
    expect(r.changed(b)).toEqual([S.Ring.slot(T + 1)]);
    expect(r.changed(0), 'a viewer new to the ring: everything').toBe('all');
    // Live rows follow on from the last second an image covered, not the newest the server held when it answered.
    r.put(img(T + 2, 1, [[7]], T + 5));
    expect(r.newest).toBe(T + 5);
    expect(r.covered).toBe(T + 2);
  });
  it('keeps gaps as no data and knows its newest row', () => {
    const r = new S.Ring(geo(1));
    r.put(img(T, 1, [[9], [0], [0]], T + 2, [100, 0, 0]));
    expect(r.at(T + 1, 0)).toBe(0);
    expect(r.lastHeld()).toBe(T);
    expect(r.coarsest(T, T + 3)).toBe(1);
  });
});

describe('the view', () => {
  const b = { tMax: T + 3600 };
  const home: S.View = { t0: T, t1: T + 3600, f0: 0, f1: S.TOP_HZ };
  it('zooms about the pointer, each axis on its own', () => {
    const v = S.zoom(home, 'f', 0.5, 0.5, b);
    expect([v.f0, v.f1]).toEqual([S.TOP_HZ / 4, (3 * S.TOP_HZ) / 4]);
    expect([v.t0, v.t1]).toEqual([home.t0, home.t1]);
    const t = S.zoom(home, 't', 0.25, 1, b);
    expect([t.t0, t.t1]).toEqual([T + 2700, T + 3600]);
    expect(S.following(t, b)).toBe(true);
    expect(S.following(S.zoom(home, 't', 0.25, 0, b), b)).toBe(false);
  });
  it('goes no narrower than 100 kHz and 30 s, and stays inside the band and the hour', () => {
    let v = home;
    for (let i = 0; i < 40; i++) v = S.zoom(v, 'f', 0.5, 0.1, b);
    expect(v.f1 - v.f0).toBeCloseTo(S.MIN_SPAN_HZ);
    for (let i = 0; i < 40; i++) v = S.zoom(v, 't', 0.5, 0.5, b);
    expect(v.t1 - v.t0).toBe(S.MIN_SPAN_S);
    v = S.pan(v, -1e9, -1e9, b);
    expect([v.f0, v.t0]).toEqual([0, T]);
    v = S.pan(v, 1e9, 1e9, b);
    expect([v.f1, v.t1]).toEqual([S.TOP_HZ, T + 3600]);
    expect(S.zoom(home, 'f', 4, 0.5, b)).toEqual(home);
  });
});

describe('levels and readout', () => {
  it('sets the colours from the noise to the strongest, 30 dB at least', () => {
    const g = geo();
    // Noise at code 71 (−120 dBm), three cells at code 171 (−70 dBm), one with no data.
    const codes = new Uint8Array(1000).fill(71);
    codes[0] = 0;
    codes[999] = 171; // −70 dBm
    for (let i = 1; i < 3; i++) codes[i] = 171;
    expect(S.autoLevels(codes, g)).toEqual([-123, -67]);
    expect(S.autoLevels(new Uint8Array(10).fill(71), g)).toEqual([-123, -93]);
    expect(S.autoLevels(new Uint8Array(4), g)).toBeNull();
  });
  it('reads a carrier between two bins to a small part of a bin', () => {
    const g = geo(8);
    // A window's main lobe sampled with the carrier a quarter bin above bin 3's centre: levels in dB as a parabola.
    const level = (c: number) => -80 - 6 * (c - 3.25) ** 2;
    const code = (d: number) => Math.round((d - g.dbMin) / g.dbStep) + 1;
    const hz = S.peakHz(g, (c) => code(level(c)), 3);
    expect(Math.abs(hz - (g.firstBin + 3.25) * S.BIN_HZ)).toBeLessThan(0.05 * S.BIN_HZ);
    expect(S.peakHz({ ...g, bpc: 4 }, () => 100, 1)).toBeCloseTo((g.firstBin + 4 + 1.5) * S.BIN_HZ);
  });
});
