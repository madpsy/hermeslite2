import { describe, expect, it, vi } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
vi.mock('../store', () => ({ useStore: Object.assign(() => null, { getState: () => ({ tx: null }) }) }));
import { TurnLamp, cueFor } from './CwTurn';
import { DEFAULT_MEMORIES } from '../engine/cwmem';

describe('the turn lamp', () => {
  it('marks the message that fits, firmly or perhaps, and none when it would go out in the wrong place', () => {
    expect(cueFor({ s: 'yours', who: 'K1ABC', want: 'exch' }, DEFAULT_MEMORIES)).toEqual({ i: 1, how: 'now' });
    expect(cueFor({ s: 'unsure', want: 'again' }, DEFAULT_MEMORIES)).toEqual({ i: 6, how: 'maybe' });
    expect(cueFor({ s: 'up', want: 'call' }, DEFAULT_MEMORIES)).toBeNull();
    expect(cueFor({ s: 'hold', who: 'N1XX' }, DEFAULT_MEMORIES)).toBeNull();
    expect(cueFor({ s: 'yours', who: '', want: 'type' }, DEFAULT_MEMORIES)).toBeNull();
    expect(cueFor({ s: 'yours', who: '', want: 'call' }, [])).toBeNull();
  });
  it('is text with its meaning, spoken for a turn and not for every over, and never something to press', () => {
    const yours = renderToStaticMarkup(<TurnLamp turn={{ s: 'yours', who: 'K1ABC', want: 'exch' }} lampKey="2" />);
    expect(yours).toContain('Your turn · 2');
    expect(yours).toContain('aria-live="polite"');
    expect(renderToStaticMarkup(<TurnLamp turn={{ s: 'sending', who: 'K1ABC' }} lampKey="" />)).toContain('aria-live="off"');
    expect(renderToStaticMarkup(<TurnLamp turn={{ s: 'waiting', left: 0.5 }} lampKey="" />)).toContain('--left:0.5');
    expect(yours).not.toMatch(/<button|<a /);
  });
});
