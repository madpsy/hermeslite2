import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { PANELS } from '../engine/dock';
import { PanelIcon } from './panelicons';

describe('the panels’ icons', () => {
  it('every panel has one, and no two are alike (on a rail there’s no title to tell them by)', () => {
    const seen = new Map<string, string>();
    for (const p of PANELS) {
      const svg = renderToStaticMarkup(<PanelIcon id={p.id} />);
      expect(svg, p.id).toMatch(/<(path|circle|rect)/);
      expect(seen.get(svg), p.id).toBe(undefined);
      seen.set(svg, p.id);
    }
  });
});
