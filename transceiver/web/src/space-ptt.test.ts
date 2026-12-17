// The space bar is push to talk, held down while transmitting. A control a click leaves focused (a meter stepping
// through its readings, the TX meters' style) that also acts on Space would act again on every repeat of the held key:
// such controls act on Enter only, and not on its repeats. This reads every page source for the one-line pattern.
import { describe, expect, it } from 'vitest';

const FILES: Record<string, string> = Object.fromEntries(
  Object.entries(import.meta.glob<string>(['./**/*.tsx', '!./**/*.test.tsx'], { query: '?raw', import: 'default', eager: true })).map(([k, v]) => [k.slice(2), v]),
);

describe('space is push to talk', () => {
  it('no control acts on Space as on Enter', () => {
    const bad = Object.entries(FILES).filter(([, src]) => /onKeyDown=\{\(e\) => \(e\.key === 'Enter' \|\| e\.key === ' '\)/.test(src)).map(([k]) => k);
    expect(bad).toEqual([]);
  });
  it('the VFO bar and the TX meters step on Enter, not its repeats', () => {
    for (const f of ['ui/Receiver.tsx', 'ui/TxMeters.tsx']) expect(FILES[f]).toContain("e.key === 'Enter' && !e.repeat");
  });
});
