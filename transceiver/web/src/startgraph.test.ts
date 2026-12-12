// The page's settings are its session's: main.tsx puts the session's state in place as `localStorage` once one is
// chosen, then loads the app (store.ts reads many settings as it loads). Whatever the sessions list loads before
// that (main.tsx's static imports, and theirs) must not load the store, or the store reads the browser's own storage
// and every one of those settings comes back as its default.

import { describe, expect, it } from 'vitest';

/** Every source file of the page, by its path under src/ ("ui/Start.tsx"). */
const FILES = new Map(
  Object.entries(import.meta.glob<string>(['./**/*.ts', './**/*.tsx'], { query: '?raw', import: 'default', eager: true })).map(([k, v]) => [k.slice(2), v]),
);

/** A module's static imports of the page's own modules (not `import type`, not `import()`). */
function importsOf(text: string): string[] {
  const out: string[] = [];
  const re = /^\s*(?:import|export)\s+(?!type\b)(?:[^'";]*?\s+from\s+)?['"](\.[^'"]+)['"]/gm;
  for (const m of text.matchAll(re)) out.push(m[1]!);
  return out;
}

/** A path ("a/b/../c") made plain. */
function normal(path: string): string {
  const out: string[] = [];
  for (const p of path.split('/')) {
    if (p === '..') out.pop();
    else if (p !== '.' && p !== '') out.push(p);
  }
  return out.join('/');
}

function resolveFrom(from: string, spec: string): string | null {
  const base = normal(`${from.split('/').slice(0, -1).join('/')}/${spec}`);
  for (const f of [base, `${base}.ts`, `${base}.tsx`, `${base}/index.ts`, `${base}/index.tsx`]) if (FILES.has(f)) return f;
  return null;
}

/** Every module main.tsx loads before a session is chosen, each with the chain that brings it in. */
function startGraph(): Map<string, string[]> {
  const seen = new Map<string, string[]>([['main.tsx', ['main.tsx']]]);
  const todo = ['main.tsx'];
  while (todo.length) {
    const f = todo.pop()!;
    for (const spec of importsOf(FILES.get(f) ?? '')) {
      const g = resolveFrom(f, spec);
      if (!g || seen.has(g)) continue;
      seen.set(g, [...seen.get(f)!, g]);
      todo.push(g);
    }
  }
  return seen;
}

describe('the sessions list', () => {
  it('loads neither the store nor the app before a session is in place', () => {
    const g = startGraph();
    for (const m of ['store.ts', 'ui/App.tsx']) {
      const chain = g.get(m);
      expect(chain, chain ? `${m} is loaded with the sessions list: ${chain.join(' → ')}` : '').toBeUndefined();
    }
  });

  it('is found as the page loads it (the walk sees the sessions list itself)', () => {
    const g = startGraph();
    expect(g.has('ui/Start.tsx')).toBe(true);
    expect(g.has('ui/SessionFields.tsx')).toBe(true);
    expect(g.has('ui/App.tsx')).toBe(false);
  });
});
