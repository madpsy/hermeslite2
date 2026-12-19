import { describe, expect, it } from 'vitest';
import { FLOOR_DB, FtWfLines, PLAIN, floorBandOf, paint, TOP_HZ, type Line } from './ftwf';
import { passband } from '../ui/cwpass';
import { Mode } from '../wire/gen/control_pb';
import { palette } from './palette';

function tone(hz: number, n: number, start = 0): Float32Array {
  const x = new Float32Array(n);
  for (let i = 0; i < n; i++) x[i] = 0.1 * Math.sin((2 * Math.PI * hz * (start + i)) / 12000) + 0.001 * (Math.random() - 0.5);
  return x;
}

describe('the FT waterfall', () => {
  it('puts a tone at its frequency, bright over the floor', () => {
    const w = new FtWfLines(15000);
    const lines: Line[] = [];
    w.push(tone(1500, 2048 * 4), 0, (l) => lines.push(l));
    expect(lines.length).toBe(7); // (the first after 2048 samples, then every 1024)
    const px = paint(lines[6]!, 640, palette('inferno'));
    const lum = (x: number) => px[x * 4]! + px[x * 4 + 1]! + px[x * 4 + 2]!;
    // (a strong tone fills a few pixels at full brightness: their middle)
    let top = 0;
    for (let x = 0; x < 640; x++) top = Math.max(top, lum(x));
    const at = [...Array(640).keys()].filter((x) => lum(x) === top);
    const best = (at[0]! + at[at.length - 1]!) / 2;
    expect(Math.abs(((best + 0.5) / 640) * TOP_HZ - 1500)).toBeLessThan(8);
    expect(lum(best)).toBeGreaterThan(lum(100) + 200);
  });

  it('shows a narrower range in finer bins (WSPR: 1350–1650 Hz, 8192 points)', () => {
    const w = new FtWfLines(120000, 4096, { n: 8192, loHz: 1350, hiHz: 1650 });
    const lines: Line[] = [];
    w.push(tone(1537, 8192 * 2), 0, (l) => lines.push(l));
    const px = paint(lines.at(-1)!, 600, palette('inferno'));
    const lum = (x: number) => px[x * 4]! + px[x * 4 + 1]! + px[x * 4 + 2]!;
    let top = 0;
    for (let x = 0; x < 600; x++) top = Math.max(top, lum(x));
    const at = [...Array(600).keys()].filter((x) => lum(x) === top);
    const best = (at[0]! + at[at.length - 1]!) / 2;
    // (half a Hz a pixel: within 2 Hz)
    expect(Math.abs(1350 + ((best + 0.5) / 600) * 300 - 1537)).toBeLessThan(2);
  });

  it('marks the first line of each period', () => {
    const w = new FtWfLines(15000);
    const marks: boolean[] = [];
    // 3 s of audio blocks starting 1 s before a period boundary (UTC 14 s)
    for (let k = 0; k < 30; k++) w.push(tone(1000, 1200, k * 1200), 14000 + k * 100, (l) => marks.push(l.boundary));
    expect(marks.filter(Boolean).length).toBe(1);
    // the boundary falls 1 s in: the first line ending after 12,000 samples (2048 + 10 × 1024 = 12,288: the 11th)
    expect(marks.indexOf(true)).toBe(10);
  });

  it('a narrow filter: the floor from its passband, not the silence beside it', () => {
    // (noise only in 350-850 Hz, as a 500 Hz CW filter at a 600 Hz pitch leaves it; nothing else)
    const n = 12000 * 4;
    const x = new Float32Array(n);
    let seed = 1;
    const rnd = () => ((seed = (seed * 1103515245 + 12345) >>> 0) / 2 ** 32) * 2 - 1;
    for (let f = 350; f <= 850; f += 5) {
      const ph = rnd() * Math.PI;
      for (let i = 0; i < n; i++) x[i]! += 0.002 * Math.sin((2 * Math.PI * f * i) / 12000 + ph);
    }
    const floorOf = (band: [number, number] | null) => {
      const w = new FtWfLines(60_000, 600, { n: 4096, loHz: 200, hiHz: 1400 });
      w.setFloorBand(band);
      let floor = NaN;
      w.push(x, 0, (l) => (floor = l.floor));
      return floor;
    };
    const all = floorOf(null);
    const pass = floorOf([350, 850]);
    expect(pass - all).toBeGreaterThan(20);
  });

  it("RTTY's view (300-2700 Hz) under a 1.71 kHz filter: the floor from the passband, its noise not painted bright", () => {
    const n = 12000;
    const x = new Float32Array(n);
    let seed = 7;
    const rnd = () => ((seed = (seed * 1103515245 + 12345) >>> 0) / 2 ** 32) * 2 - 1;
    // (the filter's noise, 150-1860 Hz; silence above, as the screenshot's 7.046 MHz receiver)
    for (let f = 150; f <= 1860; f += 5) {
      const ph = rnd() * Math.PI;
      for (let i = 0; i < n; i++) x[i]! += 0.002 * Math.sin((2 * Math.PI * f * i) / 12000 + ph);
    }
    const pass = passband({ mode: Mode.USB, lowHz: 150, highHz: 1860 }, 0);
    expect(floorBandOf(pass, 300, 2700)).toEqual([150, 1860]);
    expect(floorBandOf(passband({ mode: Mode.USB, lowHz: 100, highHz: 3000 }, 0), 300, 2700)).toBeNull();
    const lineOf = (band: [number, number] | null) => {
      const w = new FtWfLines(60_000, 480, { n: 2048, loHz: 300, hiHz: 2700 }, PLAIN);
      w.setFloorBand(band);
      let line: Line | null = null;
      w.push(x, 0, (l) => (line = l));
      return line!;
    };
    // (the passband's middle, 600-1500 Hz, as painted: its median level over the floor, in the line's range)
    const level = (l: Line) => {
      const bin = (hz: number) => Math.round(((hz - 300) / 2400) * l.db.length);
      const v = [...l.db.slice(bin(600), bin(1500))].sort((a, b) => a - b);
      return Math.max(0, Math.min(1, (v[v.length >> 1]! - l.floor - FLOOR_DB) / l.range));
    };
    expect(level(lineOf(null))).toBeGreaterThan(0.8);
    expect(level(lineOf(floorBandOf(pass, 300, 2700)))).toBeLessThan(0.3);
  });

  it('paints the noise near black', () => {
    const w = new FtWfLines(15000);
    const lines: Line[] = [];
    const x = new Float32Array(12000 * 3);
    for (let i = 0; i < x.length; i++) x[i] = 0.01 * (Math.random() + Math.random() + Math.random() - 1.5);
    w.push(x, 0, (l) => lines.push(l));
    const lut = palette('inferno');
    const px = paint(lines.at(-1)!, 640, lut);
    // (most of it in the darkest fifth of the colours)
    const lum = (i: number) => px[i * 4]! + px[i * 4 + 1]! + px[i * 4 + 2]!;
    const dark = lut[51 * 4]! + lut[51 * 4 + 1]! + lut[51 * 4 + 2]!;
    let n = 0;
    for (let k = 0; k < 640; k++) if (lum(k) <= dark) n++;
    expect(n / 640).toBeGreaterThan(0.6);
  });

  it("keeps FT8's tones apart (6.25 Hz)", () => {
    const w = new FtWfLines(15000);
    const lines: Line[] = [];
    const n = 12000;
    const x = new Float32Array(n);
    for (let i = 0; i < n; i++) x[i] = 0.05 * Math.sin((2 * Math.PI * 1500 * i) / 12000) + 0.05 * Math.sin((2 * Math.PI * 1512.5 * i) / 12000);
    w.push(x, 0, (l) => lines.push(l));
    const l = lines.at(-1)!;
    const bin = 12000 / 2048;
    const at = (hz: number) => l.db[Math.round(hz / bin)]!;
    // (two tones two steps apart: a dip between them, where a Blackman–Harris window merges them)
    expect(Math.min(at(1500), at(1512.5)) - at(1506.25)).toBeGreaterThan(3);
  });

  it('keeps the band\'s floor through silence (a receiver muted while transmitting)', () => {
    const noise = (n: number) => Float32Array.from({ length: n }, () => 0.01 * (Math.random() - 0.5));
    const w = new FtWfLines(15000);
    const lines: Line[] = [];
    w.push(noise(12000 * 2), 0, (l) => lines.push(l));
    const before = lines.at(-1)!.floor;
    w.push(new Float32Array(12000 * 2), 2000, (l) => lines.push(l));
    // (the silence's lines black, the floor where the band's noise put it: only the lines across the change, part
    // noise and part silence, move it a little)
    expect(Math.abs(lines.at(-1)!.floor - before)).toBeLessThan(6);
    const px = paint(lines.at(-1)!, 320, palette('inferno'));
    expect(Math.max(...Array.from({ length: 320 }, (_, x) => px[x * 4]! + px[x * 4 + 1]! + px[x * 4 + 2]!))).toBeLessThan(30);
  });

  it("draws the station's own transmitted audio against the band's floor: its tone bright, the rest dark", () => {
    const noise = (n: number) => Float32Array.from({ length: n }, () => 0.01 * (Math.random() - 0.5));
    const w = new FtWfLines(15000);
    const lines: Line[] = [];
    w.push(noise(12000 * 2), 0, (l) => lines.push(l));
    const floor = lines.at(-1)!.floor;
    // (a clean tone, much louder than the band: drawn at the top of the colours, its window's skirts not lit)
    const x = new Float32Array(12000 * 2);
    for (let i = 0; i < x.length; i++) x[i] = 0.7 * Math.sin((2 * Math.PI * 1114 * i) / 12000);
    w.push(x, 2000, (l) => lines.push(l), true);
    const l = lines.at(-1)!;
    expect(l.floor).toBe(floor);
    const px = paint(l, 640, palette('inferno'));
    const lum = (k: number) => px[k * 4]! + px[k * 4 + 1]! + px[k * 4 + 2]!;
    const at = Math.round((1114 / TOP_HZ) * 640);
    expect(lum(at)).toBeGreaterThan(500);
    // (40 Hz either side and beyond: dark)
    for (const k of [0, 100, at - 8, at + 8, 400, 639]) expect(lum(k)).toBeLessThan(60);
  });
});
