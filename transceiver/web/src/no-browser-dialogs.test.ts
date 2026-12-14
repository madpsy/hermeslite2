// The browser's own dialogs (alert, confirm, prompt) stop the whole page while they're open: its meters, its audio,
// its links to the server. A question is asked with ui/Confirm.tsx, in the page; a message is shown in it. This reads
// every source file and fails on any of them.
import { describe, expect, it } from 'vitest';

const FILES: Record<string, string> = Object.fromEntries(
  Object.entries(import.meta.glob<string>(['./**/*.ts', './**/*.tsx', '!./**/*.test.ts', '!./**/*.test.tsx', '!./wire/gen/**'], { query: '?raw', import: 'default', eager: true })).map(([k, v]) => [
    k.slice(2),
    v,
  ]),
);

/** The source without its comments, and its quoted strings blanked unless one names a dialog (`self['alert']`) or
 *  `keepStrings`; template literals kept whole, as code can be inside them. */
function code(src: string, keepStrings = false): string {
  let out = '';
  for (let i = 0; i < src.length; ) {
    const c = src[i]!;
    if (c === '/' && src[i + 1] === '/') {
      while (i < src.length && src[i] !== '\n') i++;
    } else if (c === '/' && src[i + 1] === '*') {
      const end = src.indexOf('*/', i + 2);
      i = end < 0 ? src.length : end + 2;
    } else if (c === '"' || c === "'" || c === '`') {
      let j = i + 1;
      while (j < src.length && src[j] !== c) j += src[j] === '\\' ? 2 : 1;
      const body = src.slice(i + 1, j);
      out += keepStrings || c === '`' || /^(alert|confirm|prompt)$/.test(body) ? src.slice(i, j + 1) : c + ' '.repeat(body.length) + c;
      i = j + 1;
    } else {
      out += c;
      i++;
    }
  }
  return out;
}

/** A call of one of the browser's dialogs: `alert(`, `window.confirm(`, `globalThis.prompt (`, `self['alert'](`... (not
 *  a method of something else, such as `x.confirm(`). */
const DIALOG = /(?:^|[^\w$.])(?:(?:window|globalThis|self|top|parent)\s*(?:\.\s*|\[\s*['"`]))?(alert|confirm|prompt)(?:['"`]\s*\])?\s*\(/;

/** The browser's own "Leave site?" question, the one way to warn before the page goes: allowed only where listed. */
const BEFOREUNLOAD: Record<string, string> = {
  'ui/recctl.ts': 'a recording running would be lost: the page can only warn as it goes, through the browser',
};

describe('no browser dialogs', () => {
  it('reads the sources', () => {
    expect(Object.keys(FILES).length).toBeGreaterThan(100);
    expect(FILES['ui/Confirm.tsx']).toBeDefined();
    expect(Object.keys(FILES).some((f) => f.endsWith('.test.ts'))).toBe(false);
  });

  it('tells a dialog call from everything else', () => {
    for (const s of ['alert("x")', 'window.confirm(`a`)', 'globalThis.prompt ("y")', "self['alert']('z')", 'if (!confirm(q)) return;', '  window . alert(1)'])
      expect(DIALOG.test(code(s)), s).toBe(true);
    for (const s of ['x.confirm()', 'onConfirm()', 'askConfirm(1)', '// alert(1)', '/* window.confirm() */', 'const t = "confirm(";', 'alerts(1)', 'Confirm(']) expect(DIALOG.test(code(s)), s).toBe(false);
  });

  it('nothing opens alert, confirm or prompt', () => {
    const found = Object.entries(FILES).flatMap(([f, src]) =>
      code(src)
        .split('\n')
        .filter((l) => DIALOG.test(l))
        .map((l) => `${f}: ${l.trim()}`),
    );
    expect(found, 'use ui/Confirm.tsx (a modal in the page) instead').toEqual([]);
  });

  it('the leave-the-page question only where it must be', () => {
    const found = Object.entries(FILES)
      .filter(([, src]) => /['"`]beforeunload['"`]|onbeforeunload/.test(code(src, true)))
      .map(([f]) => f);
    expect(found.sort()).toEqual(Object.keys(BEFOREUNLOAD).sort());
  });
});
