import { rampOf } from '../ui/LogCharts';
import { afterEach, describe, expect, it } from 'vitest';
// @ts-expect-error (no Node types here; the tests run in it)
import { readFileSync } from 'node:fs';
import * as T from './theme';

const css: string = readFileSync(new URL('../ui/style.css', import.meta.url), 'utf8');

type Rgb = [number, number, number];
const rgb = (h: string): Rgb => {
  expect(h).toMatch(/^#[0-9a-f]{6}$/);
  const n = parseInt(h.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
};
const lin = (c: Rgb) => c.map((v) => (v / 255 <= 0.03928 ? v / 255 / 12.92 : ((v / 255 + 0.055) / 1.055) ** 2.4)) as Rgb;
const lum = (h: string) => {
  const [r, g, b] = lin(rgb(h));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
/** WCAG's contrast ratio. */
const contrast = (a: string, b: string) => (Math.max(lum(a), lum(b)) + 0.05) / (Math.min(lum(a), lum(b)) + 0.05);
/** How different two colours look (distance in OKLab: about 0.02 is just noticeable). */
const apart = (a: string, b: string) => {
  const lab = (h: string) => {
    const [r, g, bl] = lin(rgb(h));
    const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * bl);
    const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * bl);
    const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * bl);
    return [0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s, 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s, 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s];
  };
  const [x, y] = [lab(a), lab(b)];
  return Math.hypot(...x.map((v, i) => v - y[i]!));
};

afterEach(() => T.show('default', []));

describe('themes', () => {
  it("the default's values are style.css's", () => {
    const root = css.slice(css.indexOf(':root {'), css.indexOf('}', css.indexOf(':root {')));
    const there = Object.fromEntries([...root.matchAll(/(--[\w-]+):\s*([^;]+);/g)].map((m) => [m[1]!, m[2]!])) as Record<string, string>;
    for (const [k, v] of Object.entries(T.DEFAULT_VARS)) expect(there[k], k).toBe(v);
    // (and every colour there is one a theme can change)
    for (const [k, v] of Object.entries(there)) if (/^(#|rgb)/.test(v) && k !== '--wf-nodata') expect(T.DEFAULT_VARS, k).toHaveProperty(k);
  });

  it.each(T.THEME_IDS)('%s: its text can be read', (id) => {
    const v = T.varsOf(id);
    for (const bg of ['--bg-0', '--bg-1', '--bg-2'] as const) {
      expect(contrast(v['--text-1'], v[bg]), `text-1 on ${bg}`).toBeGreaterThanOrEqual(7);
      expect(contrast(v['--text-2'], v[bg]), `text-2 on ${bg}`).toBeGreaterThanOrEqual(4.5);
      expect(contrast(v['--text-3'], v[bg]), `text-3 on ${bg}`).toBeGreaterThanOrEqual(3.5);
      for (const k of ['--accent', '--tx', '--warn', '--ok'] as const) expect(contrast(v[k], v[bg]), `${k} on ${bg}`).toBeGreaterThanOrEqual(4.5);
    }
    // (what's written on a fill of one)
    expect(contrast(v['--ok-ink'], v['--ok']), 'on OK').toBeGreaterThanOrEqual(4.5);
    expect(contrast(v['--fault-text'], v['--warn']), 'on a warning').toBeGreaterThanOrEqual(4.5);
    expect(contrast(v['--bg-0'], v['--accent']), 'on the accent').toBeGreaterThanOrEqual(4.5);
  });

  it.each(T.THEME_IDS)('%s: selected, transmit, warning and OK are told apart, and from the text', (id) => {
    const v = T.varsOf(id);
    const said = ['--accent', '--tx', '--warn', '--ok'] as const;
    said.forEach((a, i) => said.slice(i + 1).forEach((b) => expect(apart(v[a], v[b]), `${a} and ${b}`).toBeGreaterThanOrEqual(0.1)));
    // (another receiver's marks are drawn in the quieter text's colour)
    for (const a of said) expect(apart(v[a], v['--text-2']), `${a} and text-2`).toBeGreaterThanOrEqual(0.09);
    // (the DDCs of TCI's and HPSDR's programs, and the panes', beside a receiver's)
    for (const a of ['--tci', '--hpsdr', '--pane'] as const) expect(apart(v[a], v['--accent']), `${a} and the accent`).toBeGreaterThanOrEqual(0.08);
  });

  it.each(T.THEME_IDS)('%s: every rule that sets a text colour and a fill can be read', (id) => {
    const light = !!T.themeOf(id).light;
    const own = new Map<string, string>();
    const bad: string[] = [];
    let n = 0;
    const rules = [...css.replace(/\/\*[\s\S]*?\*\//g, '').matchAll(/([^{}]+)\{([^{}]*)\}/g)].map((m) => ({
      sel: m[1]!.trim(),
      text: /(?:^|[;\s])color:\s*([^;]+)/.exec(m[2]!)?.[1]?.trim(),
      fill: /(?:^|[;\s])background(?:-color)?:\s*([^;]+)/.exec(m[2]!)?.[1]?.trim(),
    }));
    // (the light theme's own text colours, for the rules they put right)
    if (light) for (const r of rules) for (const one of r.sel.split(',')) if (one.includes(':root[data-light] ') && r.text) own.set(one.replace(':root[data-light] ', '').trim(), r.text);
    for (const r of rules) {
      if (!r.text || !r.fill) continue;
      const v: Record<string, string> = light && T.DARK_PARTS.some((d) => r.sel.includes(d)) ? T.DEFAULT_VARS : T.varsOf(id);
      const hex = (c: string) => {
        const h = c.replace(/var\((--[\w-]+)(?:,[^)]*)?\)/, (_, k: string) => v[k] ?? '?').trim();
        const long = /^#[0-9a-f]{3}$/i.test(h) ? `#${[...h.slice(1)].map((x) => x + x).join('')}` : h;
        return /^#[0-9a-f]{6}$/i.test(long) ? long.toLowerCase() : null;
      };
      const [text, fill] = [hex(own.get(r.sel) ?? r.text), hex(r.fill)];
      if (!text || !fill) continue;
      n++;
      if (contrast(text, fill) < 3) bad.push(`${r.sel}: ${text} on ${fill}, ${contrast(text, fill).toFixed(1)}`);
    }
    expect(n).toBeGreaterThan(100);
    expect(bad).toEqual([]);
  });

  it('the light theme changes every colour, and leaves the spectrum dark', () => {
    const paper = T.themeOf('paper');
    for (const k of Object.keys(T.DEFAULT_VARS)) expect(paper.vars, k).toHaveProperty(k);
    const sheet = T.sheetOf('paper');
    expect(sheet).toContain(':root:root { --bg-0: #e4e9f0;');
    expect(sheet).toMatch(/:root \.pan, .*\{ --bg-0: #0b0d0f;.*color-scheme: dark/);
    expect(T.sheetOf('amber')).not.toContain('.pan');
    expect(T.sheetOf('default')).toBe('');
    T.show('paper', []);
    expect(T.darkVar('--bg-0')).toBe('#0b0d0f');
    T.show('amber', []);
    expect(T.darkVar('--accent')).toBe('#ffb000');
  });

  it('goes into every page given, and a page loaded later', () => {
    const page = () => {
      const els: { id: string; textContent: string }[] = [];
      const meta = { content: '', setAttribute: (_: string, v: string) => void (meta.content = v) };
      return { els, meta, head: { append: (e: { id: string; textContent: string }) => void els.push(e) }, getElementById: (id: string) => els.find((e) => e.id === id) ?? null, createElement: () => ({ id: '', textContent: '' }), querySelector: () => meta };
    };
    const [a, b, late] = [page(), page(), page()];
    T.show('night', [a, b] as unknown as Document[]);
    for (const p of [a, b]) expect(p.els.map((e) => e.textContent)).toEqual([T.sheetOf('night')]);
    T.dress(late as unknown as Document);
    expect(late.els[0]!.textContent).toBe(T.sheetOf('night'));
    expect(late.meta.content).toBe('#100909');
    T.show('default', [a] as unknown as Document[]);
    expect(a.els.map((e) => e.textContent)).toEqual(['']);
  });
});

describe('the log charts’ blue ramp', () => {
  const lum = (c: string) => [1, 3, 5].reduce((a, i, n) => a + [0.2126, 0.7152, 0.0722][n]! * (parseInt(c.slice(i, i + 2), 16) / 255) ** 2.2, 0);
  it('goes away from the page: many is lightest on a dark one, darkest on a light one', () => {
    const at = (light: boolean) => [1, 10, 40, 70, 100].map((v) => lum(rampOf(v, 100, light)!));
    expect(at(false)).toEqual([...at(false)].sort((a, b) => a - b));
    expect(at(true)).toEqual([...at(true)].sort((a, b) => b - a));
    expect(rampOf(0, 100, true)).toBeNull();
  });
});
