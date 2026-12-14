import { describe, expect, it } from 'vitest';
import { compose, times, TITLE, type Cell } from './swrimage';

const cell = (title: string, h = 210): Cell => ({ title, verdict: 'The whole band is usable at 3:1', marks: '<path d="M0 0"/>', w: 600, h, lines: [['Lowest', '1.20:1 at 7.1000 MHz'], ['Usable', '7.0000–7.2000 MHz']] });
const C = { bg: '#111', line: '#222', text: '#eee', dim: '#999' };

describe('the charts as a picture', () => {
  it('one fills it; more go two to a row, all inside it', () => {
    const one = compose([cell('40 m')], ['Shack · Doublet', 'when'], [], C);
    const three = compose([cell('40 m'), cell('20 m'), cell('10 m')], ['Shack · Doublet', 'when'], [], C);
    expect(one.w).toBeLessThan(three.w);
    const rects = [...three.svg.matchAll(/<rect x="([\d.]+)" y="([\d.]+)" width="(\d+)" height="(\d+)" rx="3"/g)].map((m) => m.slice(1).map(Number) as [number, number, number, number]);
    expect(rects).toHaveLength(3);
    for (const [x, y, w, h] of rects) expect(x + w <= three.w && y + h <= three.h).toBe(true);
    expect(rects[0]![1]).toBe(rects[1]![1]);
    expect(rects[2]![1]).toBeGreaterThan(rects[0]![1] + rects[0]![3]);
    for (const s of [TITLE, 'Shack · Doublet', '40 m', '20 m', '10 m', '1.20:1 at 7.1000 MHz']) expect(three.svg).toContain(s);
  });
  it('the time, local and UTC, each with its date', () => {
    const at = Date.UTC(2026, 6, 1, 23, 20);
    expect(times(at, 'Europe/London')).toBe('2 Jul 2026 00:20 local (BST) · 1 Jul 2026 23:20 UTC');
    expect(times(Date.UTC(2026, 11, 12, 17, 5), 'Europe/London')).toBe('12 Dec 2026 17:05 local (GMT) · 12 Dec 2026 17:05 UTC');
  });
  it('a name can’t break it', () => {
    expect(compose([cell('40 m')], ['Loft <dipole> & "balun"'], [['CW', '#4f8fd6']], C).svg).toContain('Loft &lt;dipole&gt; &amp; &quot;balun&quot;');
  });
});
