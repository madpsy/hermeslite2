// CW's DEC button: the page's own CW decoder on that receiver, and its window.

import { beforeEach, describe, expect, it, vi } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
import type { ReactElement } from 'react';

const h = vi.hoisted(() => ({ did: [] as string[], said: [] as string[], opens: true, decoders: {} as Record<number, { kind: string }> }));
vi.mock('./decwin', () => ({
  attach: (rx: number, mode: string, dial?: number) => void h.did.push(`attach ${rx} ${mode}${dial ?? ''}`),
  show: (rx: number) => (h.did.push(`show ${rx}`), h.opens),
}));
vi.mock('../store', () => ({ notify: (t: string) => void h.said.push(t), useStore: (f: (s: unknown) => unknown) => f({ decoders: h.decoders }) }));

import { CwDecode } from './CwDecode';
const click = () => (CwDecode({ rx: 3 }) as ReactElement<{ onClick: () => void }>).props.onClick();

describe('DEC', () => {
  beforeEach(() => {
    h.did.length = h.said.length = 0;
    h.decoders = {};
    h.opens = true;
  });

  it('starts the CW decoder on its receiver, where it is', () => {
    expect(renderToStaticMarkup(<CwDecode rx={3} />)).toContain('aria-pressed="false"');
    click();
    expect(h.did).toEqual(['attach 3 cw']);
  });

  it('is lit while it runs, and then brings its window up', () => {
    h.decoders = { 3: { kind: 'cw' } };
    expect(renderToStaticMarkup(<CwDecode rx={3} />)).toContain('aria-pressed="true"');
    click();
    expect(h.did).toEqual(['show 3']);
    h.opens = false;
    click();
    expect(h.said[0]).toContain('allow pop-ups');
  });

  it('takes another decoder’s place, as from the Decode menu, and isn’t lit by one', () => {
    h.decoders = { 3: { kind: 'ft' }, 4: { kind: 'cw' } };
    expect(renderToStaticMarkup(<CwDecode rx={3} />)).toContain('aria-pressed="false"');
    click();
    expect(h.did).toEqual(['attach 3 cw']);
  });
});
