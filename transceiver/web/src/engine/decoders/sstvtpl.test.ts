import { describe, expect, it } from 'vitest';
import { cleanTemplate, defaults, expand, hit, moveLayer, newObj, picturesOf, reportLine, rsv, type Vars } from './sstvtpl';

const V: Vars = { my: 'MM3NDH', grid: 'IO75', their: 'HA5XYZ', rst: '595', hz: 14_230_000, nowMs: Date.UTC(2026, 11, 13, 9, 5), snr: 12.4, offset: 39.2, ppm: -117 };

describe('SSTV templates', () => {
  it('fill in the variables, as SSTV Next does', () => {
    expect(expand('%C de %M', V)).toBe('HA5XYZ de MM3NDH');
    expect(expand('UR %R   TNX 73!', V)).toBe('UR 595   TNX 73!');
    expect(expand('%D  %T UTC', V)).toBe('2026-12-13  09:05 UTC');
    expect(expand('%F MHz %g', V)).toBe('14.230 MHz IO75');
    expect(expand('%S %O %K', V)).toBe('12 dB +39 Hz −117 ppm');
    expect(expand('%Q', V)).toBe('SNR 12dB  QRG +39Hz  CLK −117ppm');
    expect(expand('100%% %x %', V)).toBe('100% %x %');
    // (nothing known: empty, the rest kept)
    const none = { ...V, their: '', hz: 0, snr: null, offset: null, ppm: null };
    expect(expand('[%C][%F][%S][%Q]', none)).toBe('[][][][]');
    expect(reportLine(45, null, 3)).toBe('SNR 30dB  CLK +3ppm');
  });

  it('give an RSV report from the signal to noise', () => {
    expect(rsv(30)).toBe('595');
    expect(rsv(20)).toBe('585');
    expect(rsv(12)).toBe('574');
    expect(rsv(10)).toBe('563');
    expect(rsv(3)).toBe('452');
    expect(rsv(0)).toBe('341');
    expect(rsv(-5)).toBe('231');
    // (the S from the S-meter while it came in: S9 is −73 dBm below 30 MHz; S1 at the least, S9 at the most)
    expect(rsv(15, -79, 14.23e6)).toBe('584');
    expect(rsv(15, -50, 14.23e6)).toBe('594');
    expect(rsv(2, -130, 14.23e6)).toBe('312');
    expect(rsv(null, -85, 14.23e6)).toBe('575');
    expect(rsv(null)).toBe('595');
  });

  it('find the top-most object under a point', () => {
    const objs = [newObj('rect'), newObj('ellipse'), { ...newObj('line'), x: 0, y: 0.9, w: 1, h: 0 }];
    expect(hit(objs, 0.5, 0.45, 0.75)).toBe(1); // (the ellipse is on top of the rectangle)
    expect(hit(objs, 0.31, 0.31, 0.75)).toBe(1);
    expect(hit(objs, 0.5, 0.905, 0.75)).toBe(2);
    expect(hit(objs, 0.05, 0.05, 0.75)).toBe(-1);
    expect(moveLayer(objs, 1, -1).map((o) => o.kind)).toEqual(['ellipse', 'rect', 'line']);
    expect(moveLayer(objs, 2, 1)).toBe(objs);
  });

  it('read a template back from the server soundly', () => {
    for (const t of defaults()) expect(cleanTemplate(JSON.parse(JSON.stringify(t)))).toEqual(t);
    expect(defaults().map((t) => t.name)).toEqual(['Call', 'CQ', 'QSO reply', 'Report']);
    const t = cleanTemplate({ name: '  Mine ', bg: { kind: 'stored', key: 'k1' }, objs: [{ kind: 'text', x: 9, alpha: -3, fill: 'red', font: 'comic', text: 'x'.repeat(300) }, { kind: 'blob' }, { kind: 'image', src: 'http://x' }] });
    expect(t.name).toBe('Mine');
    expect(t.bg).toEqual({ kind: 'stored', key: 'k1' });
    expect(t.objs.length).toBe(2);
    expect([t.objs[0]!.x, t.objs[0]!.alpha, t.objs[0]!.fill, t.objs[0]!.font, t.objs[0]!.text.length]).toEqual([2, 0, '#ffe628', 'sans', 160]);
    expect(t.objs[1]!.src).toBe('their');
    expect(cleanTemplate(null, 'X')).toEqual({ name: 'X', bg: { kind: 'picture' }, objs: [] });
    expect(picturesOf(t)).toEqual(['bg:k1', 'their']);
  });
});
