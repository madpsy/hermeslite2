import { describe, expect, it } from 'vitest';
import { screenTitle } from '../engine/phone';

const sources = import.meta.glob(['../**/*.ts', '../**/*.tsx', '!../**/*.test.*', '!../wire/**'], { query: '?raw', import: 'default', eager: true }) as Record<string, string>;

describe('every window goes by engine/windows.ts', () => {
  it('nothing opens one of its own (a phone would block it; there it’s a screen in the page)', () => {
    expect(Object.keys(sources).length).toBeGreaterThan(200);
    for (const [file, text] of Object.entries(sources)) {
      if (file.endsWith('engine/windows.ts')) continue;
      const code = text.replace(/\/\*[\s\S]*?\*\//g, '').replace(/(^|[^:])\/\/.*$/gm, '$1');
      expect(code, file).not.toMatch(/\b(window|win|w|globalThis|defaultView!?|self)\??\.open\(/);
    }
  });
  it('each has a name on a phone’s screen', () => {
    const ids = Object.values(sources).flatMap((t) => [...t.matchAll(/export const \w*WIN = '(\w+)'/g)].map((m) => m[1]!));
    expect(ids.length).toBeGreaterThanOrEqual(6);
    for (const id of [...ids, 's3']) expect(screenTitle(id), id).not.toBe(id);
  });
});
