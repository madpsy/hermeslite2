import { describe, expect, it } from 'vitest';
import { PANELS } from './dock';
import { cleanPanel, GROUPS, groupOf, PAD, STATUS, titleOf } from './phone';

describe('a phone’s groups', () => {
  const all = GROUPS.flatMap((g) => g.panels);
  it('hold every panel there is, each once, and nothing else', () => {
    expect([...all].sort()).toEqual([...PANELS.map((p) => p.id), STATUS].sort());
  });
  it('find a panel’s group and its name', () => {
    expect(groupOf('drive')?.id).toBe('transmit');
    expect(groupOf(PAD)).toBeUndefined();
    for (const p of all) expect(titleOf(p)).not.toBe(p);
  });
  it('keep only a panel that exists', () => {
    expect(cleanPanel('pad')).toBe('pad');
    expect(cleanPanel('digital')).toBe('digital');
    expect(cleanPanel('rxdsp')).toBe('rxdsp');
    for (const v of ['gone', '', 3, null, { not: 'one' }]) expect(cleanPanel(v)).toBeUndefined();
  });
});
